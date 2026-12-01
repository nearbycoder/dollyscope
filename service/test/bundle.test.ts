// The worker must run on Workers (workerd) and other fetch-style hosts: no Node built-ins.

import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import vm from 'node:vm';
import { describe, expect, it } from 'vitest';

import { buildWorker, findNodeDependencies } from '../scripts/build.mjs';
import { FakeKv } from './fake-kv.ts';
import { KEYS, STRIPE_MOCK_URL, verifyKeyWithNode } from './helpers.ts';

const serviceDir = fileURLToPath(new URL('..', import.meta.url));

describe('worker bundle', () => {
  it('bundles for workerd (esbuild, platform neutral) with no Node built-ins', async () => {
    const result = await buildWorker({ write: false });
    expect(result.errors).toEqual([]);
    expect(findNodeDependencies(result)).toEqual([]);
    const [file] = result.outputFiles ?? [];
    expect(file!.text).toMatch(/export\s*\{\s*index_default as default\s*\}/);
    expect(file!.contents.length).toBeLessThan(200 * 1024);
  });

  it('a Node built-in import would fail the build', async () => {
    const { build } = await import('esbuild');
    await expect(
      build({ stdin: { contents: "import { readFileSync } from 'node:fs'; export default readFileSync;" }, bundle: true, platform: 'neutral', write: false, logLevel: 'silent' }),
    ).rejects.toThrow(/node:fs/);
  });

  it('runs the full mock purchase in a sandbox that has only Web APIs (no process/Buffer/require)', async () => {
    const result = await buildWorker({ format: 'iife', write: false });
    const logs: string[] = [];
    const sandbox: Record<string, unknown> = {
      console: { log: (...a: unknown[]) => logs.push(a.join(' ')), warn: (...a: unknown[]) => logs.push(a.join(' ')), error: (...a: unknown[]) => logs.push(a.join(' ')) },
      crypto: globalThis.crypto,
      fetch: globalThis.fetch,
      Request,
      Response,
      Headers,
      URL,
      URLSearchParams,
      TextEncoder,
      TextDecoder,
      AbortSignal,
      AbortController,
      atob,
      btoa,
      setTimeout,
      clearTimeout,
      structuredClone,
    };
    vm.createContext(sandbox);
    expect(vm.runInContext('[typeof process, typeof Buffer, typeof require, typeof global]', sandbox)).toEqual(['undefined', 'undefined', 'undefined', 'undefined']);
    vm.runInContext(result.outputFiles![0]!.text, sandbox);
    const worker = (sandbox.__dollyscopeWorker as { default: { fetch(req: Request, env: unknown, ctx: unknown): Promise<Response> } }).default;

    const kv = new FakeKv();
    kv.now = Date.now();
    const waits: Promise<unknown>[] = [];
    const ctx = { waitUntil: (p: Promise<unknown>) => void waits.push(p) };
    const env = { MOCK_PAYMENTS: '1', LICENSE_PRIVATE_KEY: KEYS.privateB64, LICENSES: kv };
    const call = (path: string, body?: unknown) =>
      worker.fetch(
        new Request(`https://dollyscope-license.example.workers.dev${path}`, body ? { method: 'POST', body: JSON.stringify(body), headers: { 'Content-Type': 'application/json', Origin: 'http://localhost:4100' } } : {}),
        env,
        ctx,
      );

    expect(await (await call('/api/health')).json()).toEqual({ ok: true });
    const co = (await (await call('/api/checkout', { email: 'ada@example.com', name: 'Ada' })).json()) as { paymentIntentId: string; clientSecret: string };
    expect(kv.puts.find((p) => p.key === `checkout:${co.paymentIntentId}`)?.options).toEqual({ expirationTtl: 30 * 24 * 3600 });
    const sim = await call('/api/dev/simulate-payment', { paymentIntentId: co.paymentIntentId, clientSecret: co.clientSecret });
    expect(sim.status).toBe(200);
    const lic = (await (await call(`/api/license?payment_intent=${co.paymentIntentId}&client_secret=${co.clientSecret}`)).json()) as { status: string; key: string };
    expect(lic.status).toBe('issued');
    expect(verifyKeyWithNode(lic.key, KEYS.publicKey).payload).toMatchObject({ e: 'ada@example.com', n: 'Ada', k: 'test' });
    expect([...kv.data.keys()].some((k) => k === `license:${co.paymentIntentId}`)).toBe(true);
    expect([...kv.data.keys()].some((k) => k.startsWith('email:') && k.endsWith(co.paymentIntentId))).toBe(true);
    expect((await call('/api/recover', { email: 'ada@example.com' })).status).toBe(202);
    await Promise.all(waits);
    expect(logs.join('\n')).toContain(lic.key); // console email provider (license + recovery)

    // And the Stripe client works in the sandbox too (against stripe-mock).
    const stripeEnv = {
      STRIPE_SECRET_KEY: 'sk_test_123',
      STRIPE_PUBLISHABLE_KEY: 'pk_test_123',
      STRIPE_WEBHOOK_SECRET: 'whsec_x',
      STRIPE_API_BASE: STRIPE_MOCK_URL,
      LICENSE_PRIVATE_KEY: KEYS.privateB64,
      LICENSES: kv,
    };
    const res = await worker.fetch(
      new Request('https://x.example/api/checkout', { method: 'POST', body: JSON.stringify({ email: 'ada@example.com' }) }),
      stripeEnv,
      ctx,
    );
    expect(res.status).toBe(200);
    expect(((await res.json()) as { amount: number }).amount).toBe(5900);
  });

  // Cloudflare's actual runtime (installed with wrangler), serving only 127.0.0.1:4114.
  const workerd = join(serviceDir, 'node_modules', '.bin', 'workerd');
  it.skipIf(!existsSync(workerd))('runs in workerd itself: WebCrypto Ed25519 signing, HMAC webhook, waitUntil', { timeout: 60_000 }, async () => {
    const dir = mkdtempSync(join(tmpdir(), 'dollyscope-workerd-'));
    const result = await buildWorker({ write: false });
    writeFileSync(join(dir, 'worker.js'), result.outputFiles![0]!.text);
    writeFileSync(
      join(dir, 'config.capnp'),
      `using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [ (name = "main", worker = .main) ],
  sockets = [ (name = "http", address = "127.0.0.1:4114", http = (), service = "main") ],
);
const main :Workerd.Worker = (
  modules = [ (name = "worker", esModule = embed "worker.js") ],
  compatibilityDate = "2026-11-01",
  bindings = [ (name = "MOCK_PAYMENTS", text = "1"), (name = "LICENSE_PRIVATE_KEY", text = "${KEYS.privateB64}") ],
);
`,
    );
    const child = spawn(workerd, ['serve', join(dir, 'config.capnp')], { stdio: ['ignore', 'pipe', 'pipe'] });
    let log = '';
    child.stdout!.on('data', (d) => (log += d));
    child.stderr!.on('data', (d) => (log += d));
    try {
      const base = 'http://127.0.0.1:4114';
      const deadline = Date.now() + 20_000;
      for (;;) {
        try {
          if ((await fetch(`${base}/api/health`)).ok) break;
        } catch {
          // starting
        }
        if (child.exitCode !== null || Date.now() > deadline) throw new Error(`workerd did not start:\n${log}`);
        await new Promise((r) => setTimeout(r, 100));
      }
      const post = (path: string, body: unknown) => fetch(`${base}${path}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
      const co = (await (await post('/api/checkout', { email: 'ada@example.com', name: 'Ada Lovelace' })).json()) as { paymentIntentId: string; clientSecret: string };
      expect((await post('/api/dev/simulate-payment', co)).status).toBe(200);
      const lic = (await (await fetch(`${base}/api/license?payment_intent=${co.paymentIntentId}&client_secret=${co.clientSecret}`)).json()) as { key: string };
      expect(verifyKeyWithNode(lic.key, KEYS.publicKey).payload).toMatchObject({ e: 'ada@example.com', n: 'Ada Lovelace', k: 'test' });
      expect((await post('/api/recover', { email: 'ada@example.com' })).status).toBe(202);
      await new Promise((r) => setTimeout(r, 300));
      expect(log).toContain('"event":"recover_email_sent"');
    } finally {
      child.kill('SIGTERM');
      if (child.exitCode === null) await once(child, 'exit');
      rmSync(dir, { recursive: true, force: true });
    }
  });

  const wrangler = join(serviceDir, 'node_modules', '.bin', 'wrangler');
  it.skipIf(!existsSync(wrangler))('`wrangler deploy --dry-run` bundles it without logging in', { timeout: 120_000 }, async () => {
    const outdir = mkdtempSync(join(tmpdir(), 'dollyscope-wrangler-'));
    try {
      const env: NodeJS.ProcessEnv = { PATH: process.env.PATH, HOME: process.env.HOME, WRANGLER_SEND_METRICS: 'false', CI: '1' };
      const { stdout } = await promisify(execFile)(wrangler, ['deploy', '--dry-run', '--outdir', outdir], { cwd: serviceDir, env, timeout: 110_000 });
      expect(stdout).toMatch(/--dry-run: exiting now/);
      expect(stdout).toMatch(/env\.LICENSES/);
      const out = readFileSync(join(outdir, 'index.js'), 'utf8');
      expect(out).not.toMatch(/\bfrom\s*["']node:|(?<![\w$.])require\s*\(/);
    } finally {
      rmSync(outdir, { recursive: true, force: true });
    }
  });
});
