#!/usr/bin/env node
// Local dev server: plain node:http in front of the same fetch handler the Worker runs,
// with an in-memory store (resets on restart). No wrangler login or Stripe account needed.
//
//   npm run dev                      # http://localhost:4110, env from service/.dev.vars
//   PORT=4111 npm run dev            # another port (keep to 4100-4199)
//   DEV_VARS=path/to/file npm run dev
//
// Settings come from .dev.vars (the same file `wrangler dev` reads); variables already set
// in the process environment win. Without LICENSE_PRIVATE_KEY the dev key from
// .dev-keys/license-test.private.b64 is used (create it with
// `node scripts/license-keygen.mjs --dev` at the repo root).

import { createPrivateKey, createPublicKey } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import http from 'node:http';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { createApp } from '../src/app.ts';
import { loadConfig } from '../src/config.ts';
import { MemoryStore } from '../src/store.ts';

const serviceDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = resolve(serviceDir, '..');

const ENV_KEYS = [
  'STRIPE_SECRET_KEY',
  'STRIPE_PUBLISHABLE_KEY',
  'STRIPE_WEBHOOK_SECRET',
  'STRIPE_API_BASE',
  'LICENSE_PRIVATE_KEY',
  'LAUNCH_PRICING',
  'PRICE_LAUNCH_CENTS',
  'PRICE_REGULAR_CENTS',
  'SITE_ORIGIN',
  'EMAIL_PROVIDER',
  'RESEND_API_KEY',
  'EMAIL_FROM',
  'MOCK_PAYMENTS',
];

/** dotenv-style: KEY=value, optional `export`, # comments, '…' literal, "…" with \n escapes. */
export function parseDevVars(text) {
  const out = {};
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    const m = /^(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$/.exec(line);
    if (!m) continue;
    let value = m[2];
    if (value.startsWith('"') && value.endsWith('"') && value.length >= 2) {
      value = value.slice(1, -1).replace(/\\n/g, '\n').replace(/\\"/g, '"').replace(/\\\\/g, '\\');
    } else if (value.startsWith("'") && value.endsWith("'") && value.length >= 2) {
      value = value.slice(1, -1);
    } else {
      value = value.replace(/\s+#.*$/, '').trim();
    }
    out[m[1]] = value;
  }
  return out;
}

function loadEnv() {
  const file = process.env.DEV_VARS ? resolve(process.cwd(), process.env.DEV_VARS) : join(serviceDir, '.dev.vars');
  const fromFile = existsSync(file) ? parseDevVars(readFileSync(file, 'utf8')) : {};
  const env = { ...fromFile };
  for (const key of ENV_KEYS) if (process.env[key] !== undefined) env[key] = process.env[key];
  let keySource = env.LICENSE_PRIVATE_KEY ? 'env' : null;
  if (!env.LICENSE_PRIVATE_KEY) {
    const devKey = join(repoRoot, '.dev-keys', 'license-test.private.b64');
    if (existsSync(devKey)) {
      env.LICENSE_PRIVATE_KEY = readFileSync(devKey, 'utf8').trim();
      keySource = relative(process.cwd(), devKey) || devKey;
    }
  }
  return { env, file: existsSync(file) ? file : null, keySource };
}

function describePublicKey(privateB64) {
  try {
    const der = Buffer.from(privateB64.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, '').replace(/\s+/g, ''), 'base64');
    const pub = createPublicKey(createPrivateKey({ key: der, format: 'der', type: 'pkcs8' }));
    const raw = Buffer.from(pub.export({ format: 'jwk' }).x, 'base64url').toString('base64');
    const testPubFile = join(repoRoot, 'keys', 'license-test.pub');
    const testPub = existsSync(testPubFile) ? readFileSync(testPubFile, 'utf8').trim() : null;
    return `${raw}${testPub === raw ? ' (matches keys/license-test.pub)' : ''}`;
  } catch (err) {
    return `INVALID (${err.message})`;
  }
}

function toRequest(req, body, port) {
  const headers = new Headers();
  for (const [name, value] of Object.entries(req.headers)) {
    if (value === undefined || name === 'cf-connecting-ip') continue;
    for (const v of Array.isArray(value) ? value : [value]) headers.append(name, v);
  }
  // What Cloudflare would provide; the recovery rate limit keys on it.
  headers.set('cf-connecting-ip', req.socket.remoteAddress ?? 'unknown');
  const url = new URL(req.url ?? '/', `http://${req.headers.host ?? `localhost:${port}`}`);
  const hasBody = req.method !== 'GET' && req.method !== 'HEAD' && body.length > 0;
  return new Request(url, { method: req.method, headers, body: hasBody ? body : undefined });
}

async function main() {
  const port = Number(process.env.PORT ?? 4110);
  const { env, file, keySource } = loadEnv();
  const config = loadConfig(env);
  const app = createApp({ store: new MemoryStore() });
  const pending = new Set();
  const ctx = {
    waitUntil(promise) {
      const p = Promise.resolve(promise).catch((err) => console.error('waitUntil task failed:', err)).finally(() => pending.delete(p));
      pending.add(p);
    },
  };

  const handler = async (req, res) => {
    try {
      const chunks = [];
      for await (const chunk of req) chunks.push(chunk);
      const response = await app.fetch(toRequest(req, Buffer.concat(chunks), port), env, ctx);
      const headers = {};
      response.headers.forEach((value, name) => {
        headers[name] = value;
      });
      res.writeHead(response.status, headers);
      res.end(Buffer.from(await response.arrayBuffer()));
    } catch (err) {
      console.error('serve-local: request failed', err);
      if (!res.headersSent) res.writeHead(500, { 'content-type': 'application/json; charset=utf-8' });
      res.end(JSON.stringify({ error: { code: 'internal_error', message: 'Local adapter error.' } }));
    }
  };

  // Both loopback stacks, so http://localhost:4110 works whichever one the client picks.
  const servers = [];
  for (const host of ['127.0.0.1', '::1']) {
    const server = http.createServer(handler);
    try {
      await new Promise((ok, fail) => {
        server.once('error', fail);
        server.listen(port, host, ok);
      });
      servers.push(server);
    } catch (err) {
      if (host === '127.0.0.1') throw err;
      // No IPv6 loopback on this machine: fine.
    }
  }

  const mode = config.mockPayments
    ? 'MOCK PAYMENTS (no Stripe; finish a checkout with POST /api/dev/simulate-payment)'
    : `Stripe ${config.testMode ? 'TEST' : 'LIVE'} mode via ${config.stripeApiBase}`;
  console.log(`Dollyscope license service (local) listening on http://localhost:${port}`);
  console.log(`  env file:   ${file ? relative(process.cwd(), file) || file : '(none; using process env / defaults)'}`);
  console.log(`  payments:   ${mode}`);
  console.log(`  price:      ${config.priceCents} cents (${config.launchPricing ? 'launch' : 'regular'})`);
  console.log('  store:      in-memory (cleared on restart)');
  console.log(`  email:      ${config.emailProvider}${config.emailProvider === 'console' ? ' (printed here, not sent)' : ''}`);
  console.log(`  signing key: ${keySource ?? 'MISSING'}`);
  if (env.LICENSE_PRIVATE_KEY) console.log(`  public key: ${describePublicKey(env.LICENSE_PRIVATE_KEY)}`);
  console.log(`  CORS:       ${[...config.allowedOrigins].join(', ')}`);
  if (config.problems.length) {
    console.log('  PROBLEMS (checkout is refused until fixed):');
    for (const p of config.problems) console.log(`    - ${p}`);
  }
  console.log(`Try: curl -s http://localhost:${port}/api/health`);

  const shutdown = async () => {
    for (const s of servers) s.close();
    await Promise.allSettled([...pending]);
    process.exit(0);
  };
  process.on('SIGINT', shutdown);
  process.on('SIGTERM', shutdown);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((err) => {
    console.error(`serve-local: ${err.message}`);
    process.exit(1);
  });
}
