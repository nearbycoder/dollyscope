import { describe, expect, it } from 'vitest';

import { keys, type LicenseRecord } from '../src/store.ts';
import { json, KEYS, makeHarness, SITE_ORIGIN, verifyKeyWithNode } from './helpers.ts';

const MOCK_ENV = {
  MOCK_PAYMENTS: '1',
  STRIPE_SECRET_KEY: '',
  STRIPE_PUBLISHABLE_KEY: '',
  STRIPE_WEBHOOK_SECRET: '',
};

describe('mock mode (MOCK_PAYMENTS=1)', () => {
  it('runs checkout → simulated signed webhook → license end to end without Stripe', async () => {
    const h = makeHarness({ env: MOCK_ENV });

    const config = await json(await h.request('GET', '/api/config'));
    expect(config).toEqual({
      publishableKey: '',
      currency: 'usd',
      launchPriceCents: 5900,
      regularPriceCents: 8900,
      launchPricing: true,
      testMode: true,
      mockPayments: true,
    });

    const co = await json<{ clientSecret: string; paymentIntentId: string; amount: number }>(
      await h.request('POST', '/api/checkout', { body: { email: 'Ada@Example.com', name: 'Ada Lovelace' }, origin: 'http://localhost:4100' }),
    );
    expect(co.paymentIntentId).toMatch(/^pi_mock_[A-Za-z0-9]{24}$/);
    expect(co.clientSecret).toMatch(new RegExp(`^${co.paymentIntentId}_secret_[A-Za-z0-9]{24}$`));
    expect(co.amount).toBe(5900);

    const licenseUrl = `/api/license?payment_intent=${co.paymentIntentId}&client_secret=${co.clientSecret}`;
    const before = await h.request('GET', licenseUrl);
    expect(before.status).toBe(202);
    expect(await before.json()).toEqual({ status: 'pending' });

    const wrong = await h.request('POST', '/api/dev/simulate-payment', { body: { paymentIntentId: co.paymentIntentId, clientSecret: 'nope' } });
    expect(wrong.status).toBe(403);

    const sim = await h.request('POST', '/api/dev/simulate-payment', {
      body: { paymentIntentId: co.paymentIntentId, clientSecret: co.clientSecret },
      origin: 'http://localhost:4100',
    });
    expect(sim.status).toBe(200);
    expect(sim.headers.get('Access-Control-Allow-Origin')).toBe('http://localhost:4100');
    expect(await sim.json()).toEqual({ ok: true, paymentIntentId: co.paymentIntentId, eventId: expect.stringMatching(/^evt_mock_/), webhookStatus: 200 });

    const after = await h.request('GET', licenseUrl);
    expect(after.status).toBe(200);
    const body = await json<{ status: string; key: string; deepLink: string; email: string }>(after);
    expect(body.status).toBe('issued');
    expect(body.email).toBe('ada@example.com');
    const { payload } = verifyKeyWithNode(body.key, KEYS.publicKey);
    expect(payload).toMatchObject({ v: 1, p: 'dollyscope', e: 'ada@example.com', n: 'Ada Lovelace', m: 1, k: 'test', t: Math.floor(h.clock.now / 1000) });

    // Went through the real webhook path (signature verified), emailed once.
    expect((await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!.source).toBe('webhook');
    expect(h.email.sent).toHaveLength(1);
    expect(h.email.sent[0]!.subject).toBe('[Test] Your Dollyscope license key');
    expect(h.fetchCalls).toHaveLength(0); // never talked to Stripe

    // Simulating again is harmless: same license.
    await h.request('POST', '/api/dev/simulate-payment', { body: { paymentIntentId: co.paymentIntentId, clientSecret: co.clientSecret } });
    expect(h.email.sent).toHaveLength(1);
  });

  it('signs the simulated event with STRIPE_WEBHOOK_SECRET when one is set', async () => {
    const h = makeHarness({ env: { ...MOCK_ENV, STRIPE_WEBHOOK_SECRET: 'whsec_local_custom' } });
    const co = await json<{ clientSecret: string; paymentIntentId: string }>(await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } }));
    const sim = await h.request('POST', '/api/dev/simulate-payment', { body: { paymentIntentId: co.paymentIntentId, clientSecret: co.clientSecret } });
    expect(sim.status).toBe(200);
  });

  it('simulate-payment validates its input', async () => {
    const h = makeHarness({ env: MOCK_ENV });
    expect((await h.request('POST', '/api/dev/simulate-payment', { body: {} })).status).toBe(400);
    expect((await h.request('POST', '/api/dev/simulate-payment', { body: { paymentIntentId: 'pi_mock_x', clientSecret: 'y' } })).status).toBe(404);
  });

  it('does not exist outside mock mode (404 for any method)', async () => {
    const h = makeHarness();
    for (const method of ['POST', 'GET', 'OPTIONS']) {
      const res = await h.request(method, '/api/dev/simulate-payment', {
        ...(method === 'POST' ? { body: { paymentIntentId: 'pi_x', clientSecret: 'y' } } : {}),
        origin: SITE_ORIGIN,
      });
      expect(res.status, method).toBe(404);
    }
    expect((await json(await h.request('GET', '/api/config'))).mockPayments).toBe(false);
  });

  it('refuses to run next to a live Stripe key (would mint free keys with the production signer)', async () => {
    const h = makeHarness({ env: { MOCK_PAYMENTS: '1', STRIPE_SECRET_KEY: 'sk_live_123', STRIPE_PUBLISHABLE_KEY: 'pk_live_123' } });
    expect(await json(await h.request('GET', '/api/config'))).toMatchObject({ mockPayments: false, testMode: false });
    expect((await h.request('POST', '/api/dev/simulate-payment', { body: { paymentIntentId: 'pi_x', clientSecret: 'y' } })).status).toBe(404);
    const res = await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
    expect(res.status).toBe(503);
    expect(((await res.json()) as { error: { message: string } }).error.message).toMatch(/MOCK_PAYMENTS=1 cannot be combined/);
    expect(h.fetchCalls).toHaveLength(0);
  });

  it('works on a Worker with no KV binding in mock mode (per-isolate memory store)', async () => {
    const { createApp } = await import('../src/app.ts');
    const { silentLogger } = await import('../src/log.ts');
    const app = createApp({ log: silentLogger, email: { name: 'null', send: async () => {} } });
    const env = { ...MOCK_ENV, LICENSE_PRIVATE_KEY: KEYS.privateB64 };
    const call = (path: string, body?: unknown) =>
      app.fetch(new Request(`http://localhost${path}`, body ? { method: 'POST', body: JSON.stringify(body) } : {}), env);
    const co = (await (await call('/api/checkout', { email: 'a@example.com' })).json()) as { paymentIntentId: string; clientSecret: string };
    expect((await call('/api/dev/simulate-payment', co)).status).toBe(200);
    const lic = await call(`/api/license?payment_intent=${co.paymentIntentId}&client_secret=${co.clientSecret}`);
    expect(lic.status).toBe(200);
  });
});
