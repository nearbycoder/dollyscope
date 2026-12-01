import { describe, expect, it } from 'vitest';

import { keys, type LicenseRecord, type PendingCheckout } from '../src/store.ts';
import type { FetchLike } from '../src/types.ts';
import {
  checkout,
  json,
  KEYS,
  makeHarness,
  paymentIntent,
  postWebhook,
  SITE_ORIGIN,
  stripeEvent,
  verifyKeyWithNode,
} from './helpers.ts';

const licenseUrl = (pi: string, secret: string) =>
  `/api/license?payment_intent=${encodeURIComponent(pi)}&client_secret=${encodeURIComponent(secret)}`;

/**
 * Stands in for Stripe: the checkout POST goes to stripe-mock, while GET returns the
 * PaymentIntent with whatever status the test sets.
 */
function stripeWithStatus(state: { status: string; created?: number; clientSecret?: string; email?: string; name?: string }): FetchLike {
  return async (input, init) => {
    const req = new Request(input, init);
    if (req.method !== 'GET') return fetch(input, init);
    const id = decodeURIComponent(new URL(req.url).pathname.split('/').pop()!);
    const pi = paymentIntent({
      id,
      status: state.status,
      created: state.created ?? 1796040000,
      client_secret: state.clientSecret ?? `${id}_secret_unknown`,
      metadata: { product: 'dollyscope', email: state.email ?? 'ada@example.com', name: state.name ?? 'Ada Lovelace' },
    });
    return new Response(JSON.stringify(pi), { status: 200, headers: { 'Content-Type': 'application/json' } });
  };
}

describe('GET /api/license', () => {
  it('returns 202 with the PaymentIntent status while the payment is not done (stripe-mock)', async () => {
    const h = makeHarness();
    const co = await checkout(h);
    const res = await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret), { origin: SITE_ORIGIN });
    expect(res.status).toBe(202);
    expect(res.headers.get('Retry-After')).toBe('2');
    expect(res.headers.get('Access-Control-Allow-Origin')).toBe(SITE_ORIGIN);
    // stripe-mock's fixture PaymentIntent is in requires_payment_method.
    expect(await res.json()).toEqual({ status: 'requires_payment_method' });
    expect(h.fetchCalls.at(-1)!.url).toMatch(new RegExp(`/v1/payment_intents/${co.paymentIntentId}$`));
  });

  it('returns 202 {status:"processing"} for delayed payment methods', async () => {
    const h = makeHarness({ fetch: stripeWithStatus({ status: 'processing' }) });
    const co = await checkout(h);
    const res = await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret));
    expect(res.status).toBe(202);
    expect(await res.json()).toEqual({ status: 'processing' });
  });

  it('returns 202 {status:"pending"} when Stripe cannot be reached', async () => {
    let up = true;
    const h = makeHarness({
      fetch: async (input, init) => {
        if (!up) throw new TypeError('fetch failed');
        return fetch(input, init);
      },
    });
    const co = await checkout(h);
    up = false;
    const res = await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret));
    expect(res.status).toBe(202);
    expect(await res.json()).toEqual({ status: 'pending' });
  });

  it('authorizes by the stored SHA-256 of the client secret: wrong secret → 403', async () => {
    const h = makeHarness();
    const co = await checkout(h);
    const calls = h.fetchCalls.length;
    for (const secret of ['wrong', `${co.clientSecret}x`, co.clientSecret.slice(0, -1)]) {
      const res = await h.request('GET', licenseUrl(co.paymentIntentId, secret));
      expect(res.status).toBe(403);
      expect(await res.json()).toEqual({ error: { code: 'forbidden', message: expect.any(String) } });
    }
    expect(h.fetchCalls.length).toBe(calls); // no Stripe call to reject
  });

  it('serves an issued license from the store without calling Stripe; wrong secret still 403', async () => {
    const h = makeHarness();
    const co = await checkout(h);
    const pi = paymentIntent({ id: co.paymentIntentId, client_secret: co.clientSecret });
    await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
    const calls = h.fetchCalls.length;

    const res = await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret));
    expect(res.status).toBe(200);
    const body = await json<{ status: string; key: string; deepLink: string; email: string }>(res);
    expect(Object.keys(body).sort()).toEqual(['deepLink', 'email', 'key', 'status']);
    expect(body.status).toBe('issued');
    expect(body.deepLink).toBe(`dollyscope://activate?key=${encodeURIComponent(body.key)}`);
    verifyKeyWithNode(body.key, KEYS.publicKey);
    expect(h.fetchCalls.length).toBe(calls);

    expect((await h.request('GET', licenseUrl(co.paymentIntentId, 'nope'))).status).toBe(403);
  });

  it('fallback: issues the license itself when Stripe says succeeded but the webhook has not arrived', async () => {
    const state = { status: 'requires_payment_method', created: 1796040123 };
    const h = makeHarness({ fetch: stripeWithStatus(state) });
    const co = await checkout(h);
    expect((await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret))).status).toBe(202);

    state.status = 'succeeded';
    const res = await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret));
    expect(res.status).toBe(200);
    const body = await json<{ status: string; key: string; email: string }>(res);
    expect(body.status).toBe('issued');
    const { payload } = verifyKeyWithNode(body.key, KEYS.publicKey);
    expect(payload).toMatchObject({ e: 'ada@example.com', n: 'Ada Lovelace', t: 1796040123, k: 'test' });

    const record = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(record.source).toBe('license_fallback');
    await h.flush();
    expect(h.email.sent).toHaveLength(1); // sent after responding (ctx.waitUntil)
    expect((await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!.emailSentAt).toBeDefined();

    // The webhook arrives later: same key, no second email.
    const pi = paymentIntent({ id: co.paymentIntentId, client_secret: co.clientSecret, created: 1796040123 });
    const hook = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
    expect(await hook.json()).toMatchObject({ created: false, emailed: false, licenseId: record.licenseId });
    expect(h.email.sent).toHaveLength(1);
    const again = await json<{ key: string }>(await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret)));
    expect(again.key).toBe(body.key);
  });

  it('fallback and webhook mint byte-identical keys even when neither sees the other', async () => {
    const created = 1796040456;
    const viaFallback = makeHarness({ fetch: stripeWithStatus({ status: 'succeeded', created }) });
    const co = await checkout(viaFallback);
    const fromFallback = await json<{ key: string }>(await viaFallback.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret)));

    const viaWebhook = makeHarness();
    const pi = paymentIntent({ id: co.paymentIntentId, client_secret: co.clientSecret, created });
    await postWebhook(viaWebhook, stripeEvent('payment_intent.succeeded', pi));
    const fromWebhook = (await viaWebhook.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(fromWebhook.key).toBe(fromFallback.key);
  });

  it('still authorizes after the checkout record expired (hash kept on the license)', async () => {
    const h = makeHarness();
    const co = await checkout(h);
    await postWebhook(h, stripeEvent('payment_intent.succeeded', paymentIntent({ id: co.paymentIntentId, client_secret: co.clientSecret })));
    h.clock.now += 31 * 24 * 3600 * 1000;
    expect(await h.store.get<PendingCheckout>(keys.checkout(co.paymentIntentId))).toBeNull();
    expect((await h.request('GET', licenseUrl(co.paymentIntentId, co.clientSecret))).status).toBe(200);
    expect((await h.request('GET', licenseUrl(co.paymentIntentId, 'nope'))).status).toBe(403);
  });

  it('400 for missing/invalid parameters, 404 for an unknown payment', async () => {
    const h = makeHarness();
    for (const q of ['', '?payment_intent=pi_123', '?client_secret=x', '?payment_intent=evil&client_secret=x', '?payment_intent=pi_1%2Fx&client_secret=x']) {
      const res = await h.request('GET', `/api/license${q}`);
      expect(res.status, q).toBe(400);
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe('invalid_request');
    }
    const res = await h.request('GET', licenseUrl('pi_doesnotexist', 'pi_doesnotexist_secret_x'));
    expect(res.status).toBe(404);
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('not_found');
  });
});
