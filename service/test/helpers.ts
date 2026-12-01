// Shared test harness. Signing and verification helpers here use node:crypto, an
// implementation independent of the worker's WebCrypto code, so tests cross-check it.

import { createHmac, createPublicKey, generateKeyPairSync, verify as nodeVerify, type KeyObject } from 'node:crypto';

import { createApp, type App } from '../src/app.ts';
import type { EmailMessage, EmailProvider } from '../src/email.ts';
import { silentLogger } from '../src/log.ts';
import { MemoryStore } from '../src/store.ts';
import type { Env, ExecutionContextLike, FetchLike } from '../src/types.ts';

export const STRIPE_MOCK_URL = 'http://127.0.0.1:4112';
export const SITE_ORIGIN = 'https://nearbycoder.github.io';
export const WEBHOOK_SECRET = 'whsec_test_0123456789abcdefDollyscope';
/** 2026-11-30T12:00:00Z */
export const START_MS = Date.UTC(2026, 10, 30, 12, 0, 0);

export interface TestKeypair {
  privateB64: string;
  publicB64: string;
  publicKey: KeyObject;
}

export function makeKeypair(): TestKeypair {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  return {
    privateB64: privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64'),
    publicB64: Buffer.from(publicKey.export({ format: 'jwk' }).x!, 'base64url').toString('base64'),
    publicKey,
  };
}

export const KEYS = makeKeypair();

export function publicKeyFromRaw(rawB64: string): KeyObject {
  return createPublicKey({
    key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(rawB64, 'base64').toString('base64url') },
    format: 'jwk',
  });
}

export class RecordingEmailProvider implements EmailProvider {
  readonly name = 'recording';
  readonly sent: EmailMessage[] = [];
  /** Number of upcoming sends that throw (simulated provider outage). */
  failNext = 0;
  async send(message: EmailMessage): Promise<void> {
    if (this.failNext > 0) {
      this.failNext--;
      throw new Error('simulated email outage');
    }
    this.sent.push(message);
  }
}

export interface FetchCall {
  url: string;
  method: string;
  headers: Headers;
  body: string;
}

export interface Harness {
  app: App;
  env: Env;
  store: MemoryStore;
  email: RecordingEmailProvider;
  clock: { now: number };
  /** Outbound requests the worker made (Stripe, Resend). */
  fetchCalls: FetchCall[];
  request(
    method: string,
    path: string,
    options?: { body?: unknown; headers?: Record<string, string>; origin?: string },
  ): Promise<Response>;
  /** Waits for ctx.waitUntil work (emails sent after responding). */
  flush(): Promise<void>;
}

export function makeHarness(options: { env?: Partial<Env>; fetch?: FetchLike; keys?: TestKeypair } = {}): Harness {
  const clock = { now: START_MS };
  const store = new MemoryStore(() => clock.now);
  const email = new RecordingEmailProvider();
  const fetchCalls: FetchCall[] = [];
  const inner: FetchLike = options.fetch ?? ((input, init) => fetch(input, init));
  const recordingFetch: FetchLike = async (input, init) => {
    const req = new Request(input, init);
    fetchCalls.push({ url: req.url, method: req.method, headers: req.headers, body: await req.clone().text() });
    return inner(input, init);
  };
  const tasks: Promise<unknown>[] = [];
  const ctx: ExecutionContextLike = { waitUntil: (p) => void tasks.push(p) };
  const env: Env = {
    STRIPE_SECRET_KEY: 'sk_test_123',
    STRIPE_PUBLISHABLE_KEY: 'pk_test_123',
    STRIPE_WEBHOOK_SECRET: WEBHOOK_SECRET,
    STRIPE_API_BASE: STRIPE_MOCK_URL,
    LICENSE_PRIVATE_KEY: (options.keys ?? KEYS).privateB64,
    ...options.env,
  };
  const app = createApp({ store, email, fetch: recordingFetch, now: () => clock.now, log: silentLogger });
  return {
    app,
    env,
    store,
    email,
    clock,
    fetchCalls,
    request(method, path, { body, headers = {}, origin } = {}) {
      const init: RequestInit = { method, headers: { ...headers } };
      if (body !== undefined) {
        init.body = typeof body === 'string' ? body : JSON.stringify(body);
        (init.headers as Record<string, string>)['Content-Type'] ??= 'application/json';
      }
      if (origin) (init.headers as Record<string, string>).Origin = origin;
      return app.fetch(new Request(`https://license.example.test${path}`, init), env, ctx);
    },
    async flush() {
      while (tasks.length) await Promise.allSettled(tasks.splice(0));
    },
  };
}

/** Stripe-Signature for `payload`, computed with node:crypto exactly as Stripe documents it. */
export function stripeSignature(payload: string, secret: string, timestamp: number): string {
  const v1 = createHmac('sha256', secret).update(`${timestamp}.${payload}`, 'utf8').digest('hex');
  return `t=${timestamp},v1=${v1}`;
}

export function postWebhook(
  h: Harness,
  event: unknown,
  options: { secret?: string; timestamp?: number; header?: string } = {},
): Promise<Response> {
  const payload = typeof event === 'string' ? event : JSON.stringify(event, null, 2);
  const timestamp = options.timestamp ?? Math.floor(h.clock.now / 1000);
  const header = options.header ?? stripeSignature(payload, options.secret ?? WEBHOOK_SECRET, timestamp);
  return h.request('POST', '/api/webhook', { body: payload, headers: { 'Stripe-Signature': header } });
}

let eventCounter = 0;

export function paymentIntent(overrides: Record<string, unknown> = {}): Record<string, unknown> {
  return {
    id: 'pi_3TestPaymentIntent0001',
    object: 'payment_intent',
    amount: 5900,
    amount_received: 5900,
    currency: 'usd',
    status: 'succeeded',
    client_secret: 'pi_3TestPaymentIntent0001_secret_abcDEF123',
    created: 1796040000,
    livemode: false,
    latest_charge: 'ch_3TestCharge0001',
    metadata: { product: 'dollyscope', email: 'ada@example.com', name: 'Ada Lovelace' },
    receipt_email: 'ada@example.com',
    ...overrides,
  };
}

export function stripeEvent(type: string, object: Record<string, unknown>, overrides: Record<string, unknown> = {}) {
  eventCounter += 1;
  return {
    id: `evt_test_${String(eventCounter).padStart(6, '0')}`,
    object: 'event',
    api_version: '2025-09-30.clover',
    created: 1796040100,
    data: { object },
    livemode: false,
    pending_webhooks: 1,
    request: { id: null, idempotency_key: null },
    type,
    ...overrides,
  };
}

export interface DecodedKey {
  signed: string;
  payloadJson: string;
  payload: Record<string, unknown>;
  signature: Buffer;
}

/** Splits and verifies a DS1 key with node:crypto. Throws when anything is off. */
export function verifyKeyWithNode(key: string, publicKey: KeyObject): DecodedKey {
  const parts = key.split('.');
  if (parts.length !== 3 || parts[0] !== 'DS1') throw new Error(`not a DS1 key: ${key}`);
  const [, payloadPart, sigPart] = parts as [string, string, string];
  for (const part of [payloadPart, sigPart]) {
    if (!/^[A-Za-z0-9_-]+$/.test(part)) throw new Error('not unpadded base64url');
  }
  const signature = Buffer.from(sigPart, 'base64url');
  if (signature.length !== 64 || signature.toString('base64url') !== sigPart) throw new Error('bad signature encoding');
  const signed = `DS1.${payloadPart}`;
  if (!nodeVerify(null, Buffer.from(signed, 'ascii'), publicKey, signature)) throw new Error('signature does not verify');
  const payloadJson = Buffer.from(payloadPart, 'base64url').toString('utf8');
  return { signed, payloadJson, payload: JSON.parse(payloadJson) as Record<string, unknown>, signature };
}

export async function json<T = Record<string, unknown>>(res: Response): Promise<T> {
  return (await res.json()) as T;
}

export async function checkout(h: Harness, body: unknown = { email: 'Ada@Example.com', name: 'Ada Lovelace' }) {
  const res = await h.request('POST', '/api/checkout', { body, origin: SITE_ORIGIN });
  if (res.status !== 200) throw new Error(`checkout failed: ${res.status} ${await res.text()}`);
  return json<{ clientSecret: string; paymentIntentId: string; amount: number }>(res);
}
