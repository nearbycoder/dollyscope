import { createHash } from 'node:crypto';
import { describe, expect, it } from 'vitest';

import { keys, type PendingCheckout } from '../src/store.ts';
import { json, makeHarness, SITE_ORIGIN, STRIPE_MOCK_URL } from './helpers.ts';

const sha256 = (s: string) => createHash('sha256').update(s).digest('hex');

describe('POST /api/checkout (against stripe-mock)', () => {
  it('creates a PaymentIntent with the launch price and stores a pending record', async () => {
    const h = makeHarness();
    const res = await h.request('POST', '/api/checkout', {
      body: { email: '  Ada@Example.COM ', name: '  Ada   Lovelace ' },
      origin: SITE_ORIGIN,
    });
    expect(res.status).toBe(200);
    expect(res.headers.get('Access-Control-Allow-Origin')).toBe(SITE_ORIGIN);
    expect(res.headers.get('Cache-Control')).toBe('no-store');
    const body = await json<{ clientSecret: string; paymentIntentId: string; amount: number }>(res);
    expect(Object.keys(body).sort()).toEqual(['amount', 'clientSecret', 'paymentIntentId']);
    expect(body.amount).toBe(5900);
    expect(body.paymentIntentId).toMatch(/^pi_/);
    expect(body.clientSecret).toMatch(/_secret_/);

    // The request stripe-mock validated against Stripe's OpenAPI spec.
    expect(h.fetchCalls).toHaveLength(1);
    const call = h.fetchCalls[0]!;
    expect(call.url).toBe(`${STRIPE_MOCK_URL}/v1/payment_intents`);
    expect(call.method).toBe('POST');
    expect(call.headers.get('Authorization')).toBe('Bearer sk_test_123');
    expect(call.headers.get('Content-Type')).toBe('application/x-www-form-urlencoded');
    expect(call.headers.get('Idempotency-Key')).toMatch(/^dollyscope-checkout-[A-Za-z0-9]{32}$/);
    const form = Object.fromEntries(new URLSearchParams(call.body));
    expect(form).toEqual({
      amount: '5900',
      currency: 'usd',
      'automatic_payment_methods[enabled]': 'true',
      receipt_email: 'ada@example.com',
      description: 'Dollyscope license (launch price)',
      'metadata[product]': 'dollyscope',
      'metadata[email]': 'ada@example.com',
      'metadata[name]': 'Ada Lovelace',
    });

    const pending = await h.store.get<PendingCheckout>(keys.checkout(body.paymentIntentId));
    expect(pending).toEqual({
      piId: body.paymentIntentId,
      email: 'ada@example.com',
      name: 'Ada Lovelace',
      clientSecretHash: sha256(body.clientSecret),
      amount: 5900,
      currency: 'usd',
      createdAt: Math.floor(h.clock.now / 1000),
    });
  });

  it('charges the regular price when LAUNCH_PRICING=false, and honours price overrides', async () => {
    const regular = makeHarness({ env: { LAUNCH_PRICING: 'false' } });
    expect((await json(await regular.request('POST', '/api/checkout', { body: { email: 'a@example.com' } }))).amount).toBe(8900);
    const form = new URLSearchParams(regular.fetchCalls[0]!.body);
    expect(form.get('amount')).toBe('8900');
    expect(form.get('description')).toBe('Dollyscope license');
    expect(form.has('metadata[name]')).toBe(false);

    const custom = makeHarness({ env: { PRICE_LAUNCH_CENTS: '4900' } });
    expect((await json(await custom.request('POST', '/api/checkout', { body: { email: 'a@example.com' } }))).amount).toBe(4900);
  });

  it('uses a fresh Idempotency-Key per checkout', async () => {
    const h = makeHarness();
    await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
    await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
    const [a, b] = h.fetchCalls.map((c) => c.headers.get('Idempotency-Key'));
    expect(a).not.toBe(b);
  });

  it('validates input', async () => {
    const h = makeHarness();
    const cases: [unknown, number, string][] = [
      [{}, 400, 'invalid_email'],
      [{ email: 'not-an-email' }, 400, 'invalid_email'],
      [{ email: 'a@b' }, 400, 'invalid_email'],
      [{ email: 'a b@example.com' }, 400, 'invalid_email'],
      [{ email: 42 }, 400, 'invalid_email'],
      [{ email: 'a@example.com', name: 7 }, 400, 'invalid_name'],
      [{ email: 'a@example.com', name: 'x'.repeat(101) }, 400, 'invalid_name'],
      ['{not json', 400, 'invalid_json'],
      ['[1,2]', 400, 'invalid_json'],
      [{ email: 'a@example.com', pad: 'x'.repeat(20_000) }, 413, 'payload_too_large'],
    ];
    for (const [body, status, code] of cases) {
      const res = await h.request('POST', '/api/checkout', { body });
      expect(res.status, JSON.stringify(body).slice(0, 60)).toBe(status);
      expect(await res.json()).toEqual({ error: { code, message: expect.any(String) } });
    }
    expect(h.fetchCalls).toHaveLength(0);
  });

  it('accepts a missing or null name and Unicode names', async () => {
    const h = makeHarness();
    expect((await h.request('POST', '/api/checkout', { body: { email: 'a@example.com', name: null } })).status).toBe(200);
    const res = await h.request('POST', '/api/checkout', { body: { email: 'zoë@exämple.de', name: 'Zoë Ångström 李' } });
    expect(res.status).toBe(200);
    const { paymentIntentId } = await json<{ paymentIntentId: string }>(res);
    expect((await h.store.get<PendingCheckout>(keys.checkout(paymentIntentId)))?.name).toBe('Zoë Ångström 李');
  });

  it('maps a Stripe error to 502 payment_provider_error and stores nothing', async () => {
    const h = makeHarness({
      fetch: async () =>
        new Response(JSON.stringify({ error: { type: 'api_error', message: 'boom' } }), {
          status: 500,
          headers: { 'Content-Type': 'application/json' },
        }),
    });
    const res = await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
    expect(res.status).toBe(502);
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('payment_provider_error');
    expect(h.fetchCalls).toHaveLength(2); // one retry, same Idempotency-Key
    expect(h.fetchCalls[0]!.headers.get('Idempotency-Key')).toBe(h.fetchCalls[1]!.headers.get('Idempotency-Key'));
    expect(h.store.size).toBe(0);
  });

  it('maps a receipt_email rejection from Stripe to 400 invalid_email', async () => {
    const h = makeHarness({
      fetch: async () =>
        new Response(JSON.stringify({ error: { type: 'invalid_request_error', code: 'email_invalid', param: 'receipt_email', message: 'Invalid email' } }), {
          status: 400,
        }),
    });
    const res = await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
    expect(res.status).toBe(400);
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('invalid_email');
  });

  it('refuses to take payments while misconfigured (503 not_configured)', async () => {
    for (const env of [
      { LICENSE_PRIVATE_KEY: '' },
      { LICENSE_PRIVATE_KEY: 'bm90IGEga2V5' },
      { STRIPE_WEBHOOK_SECRET: '' },
      { STRIPE_SECRET_KEY: '' },
      { STRIPE_PUBLISHABLE_KEY: 'pk_live_123' }, // mode mismatch with sk_test_
      { EMAIL_PROVIDER: 'resend' }, // without RESEND_API_KEY / EMAIL_FROM
      { PRICE_LAUNCH_CENTS: '59.00' },
    ]) {
      const h = makeHarness({ env });
      const res = await h.request('POST', '/api/checkout', { body: { email: 'a@example.com' } });
      expect(res.status, JSON.stringify(env)).toBe(503);
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe('not_configured');
      expect(h.fetchCalls).toHaveLength(0);
    }
  });
});
