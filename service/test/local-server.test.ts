// `npm run dev`: the node:http adapter in scripts/serve-local.mjs, exercised over real HTTP.

import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { parseDevVars } from '../scripts/serve-local.mjs';
import { KEYS, verifyKeyWithNode } from './helpers.ts';

const PORT = 4113; // 4110 is left free for a developer's own `npm run dev`
const BASE = `http://localhost:${PORT}`;
const serviceDir = fileURLToPath(new URL('..', import.meta.url));

let server: ChildProcess;
let output = '';
let dir: string;

beforeAll(async () => {
  dir = mkdtempSync(join(tmpdir(), 'dollyscope-dev-vars-'));
  const devVars = join(dir, '.dev.vars');
  writeFileSync(devVars, `# test\nMOCK_PAYMENTS=1\nLICENSE_PRIVATE_KEY="${KEYS.privateB64}"\nPRICE_LAUNCH_CENTS=4900 # comment\n`);
  // A clean environment, so a developer's exported Stripe variables cannot leak in.
  server = spawn(process.execPath, ['scripts/serve-local.mjs'], {
    cwd: serviceDir,
    env: { PATH: process.env.PATH, HOME: process.env.HOME, PORT: String(PORT), DEV_VARS: devVars },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  server.stdout!.on('data', (d) => (output += d));
  server.stderr!.on('data', (d) => (output += d));
  const deadline = Date.now() + 15_000;
  for (;;) {
    try {
      if ((await fetch(`${BASE}/api/health`)).ok) break;
    } catch {
      // not up yet
    }
    if (server.exitCode !== null || Date.now() > deadline) throw new Error(`serve-local did not start:\n${output}`);
    await new Promise((r) => setTimeout(r, 100));
  }
});

afterAll(async () => {
  if (server && server.exitCode === null) {
    server.kill('SIGTERM');
    await once(server, 'exit');
  }
  rmSync(dir, { recursive: true, force: true });
});

describe('local dev server (scripts/serve-local.mjs)', () => {
  it('prints a useful banner', () => {
    expect(output).toContain(`listening on http://localhost:${PORT}`);
    expect(output).toContain('MOCK PAYMENTS');
    expect(output).toContain(`public key: ${KEYS.publicB64}`);
  });

  it('serves the whole mock purchase over HTTP with CORS for the site dev server', async () => {
    const origin = 'http://localhost:4100';
    const pre = await fetch(`${BASE}/api/checkout`, { method: 'OPTIONS', headers: { Origin: origin, 'Access-Control-Request-Method': 'POST' } });
    expect(pre.status).toBe(204);
    expect(pre.headers.get('access-control-allow-origin')).toBe(origin);

    const post = (path: string, body: unknown) =>
      fetch(`${BASE}${path}`, { method: 'POST', headers: { 'Content-Type': 'application/json', Origin: origin }, body: JSON.stringify(body) });
    const co = (await (await post('/api/checkout', { email: 'ada@example.com', name: 'Ada' })).json()) as {
      paymentIntentId: string;
      clientSecret: string;
      amount: number;
    };
    expect(co.amount).toBe(4900); // from the env file
    const url = `${BASE}/api/license?payment_intent=${co.paymentIntentId}&client_secret=${co.clientSecret}`;
    expect((await fetch(url, { headers: { Origin: origin } })).status).toBe(202);
    expect((await post('/api/dev/simulate-payment', { paymentIntentId: co.paymentIntentId, clientSecret: co.clientSecret })).status).toBe(200);
    const res = await fetch(url, { headers: { Origin: origin } });
    expect(res.status).toBe(200);
    expect(res.headers.get('access-control-allow-origin')).toBe(origin);
    const lic = (await res.json()) as { key: string; deepLink: string };
    verifyKeyWithNode(lic.key, KEYS.publicKey);
    expect(output).toContain('Subject: [Test] Your Dollyscope license key');

    const rec = await post('/api/recover', { email: 'ada@example.com' });
    expect(rec.status).toBe(202);
    expect(await rec.json()).toEqual({ ok: true });
  });

  it('parses .dev.vars like dotenv', () => {
    expect(parseDevVars('# c\nA=1\nexport B = two # note\nC="x\\ny"\nD=\'lit # eral\'\nbad line\n')).toEqual({ A: '1', B: 'two', C: 'x\ny', D: 'lit # eral' });
  });
});
