import { createHash } from 'node:crypto';
import { describe, expect, it } from 'vitest';

import { keys, type LicenseRecord, type VoidMarker } from '../src/store.ts';
import {
  checkout,
  json,
  KEYS,
  makeHarness,
  paymentIntent,
  postWebhook,
  stripeEvent,
  verifyKeyWithNode,
  type Harness,
} from './helpers.ts';

const sha256 = (s: string) => createHash('sha256').update(s).digest('hex');

/** Real checkout against stripe-mock, then the succeeded event Stripe would send for it. */
async function paidCheckout(h: Harness, body = { email: 'Ada@Example.com', name: 'Ada Lovelace' }) {
  const co = await checkout(h, body);
  const pi = paymentIntent({
    id: co.paymentIntentId,
    client_secret: co.clientSecret,
    metadata: { product: 'dollyscope', email: body.email.trim().toLowerCase(), ...(body.name ? { name: body.name } : {}) },
  });
  return { co, pi, event: stripeEvent('payment_intent.succeeded', pi) };
}

describe('payment_intent.succeeded → license', () => {
  it('issues a signed key, stores it, emails it, and redelivery returns the same key', async () => {
    const h = makeHarness();
    const { co, pi, event } = await paidCheckout(h);

    const res = await postWebhook(h, event);
    expect(res.status).toBe(200);
    const first = await json<{ received: boolean; licenseId: string; created: boolean; emailed: boolean }>(res);
    expect(first).toMatchObject({ received: true, created: true, emailed: true });

    const record = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(record).toMatchObject({
      licenseId: first.licenseId,
      paymentIntentId: co.paymentIntentId,
      email: 'ada@example.com',
      name: 'Ada Lovelace',
      kind: 'test',
      issuedAt: pi.created,
      status: 'active',
      clientSecretHash: sha256(co.clientSecret),
      source: 'webhook',
      amount: 5900,
      currency: 'usd',
    });
    expect(record.emailSentAt).toBe(h.clock.now);

    const decoded = verifyKeyWithNode(record.key, KEYS.publicKey);
    expect(decoded.payload).toEqual({
      v: 1,
      p: 'dollyscope',
      id: record.licenseId,
      e: 'ada@example.com',
      n: 'Ada Lovelace',
      m: 1,
      t: pi.created,
      k: 'test',
    });

    expect(h.email.sent).toHaveLength(1);
    const mail = h.email.sent[0]!;
    expect(mail.to).toBe('ada@example.com');
    expect(mail.text).toContain(record.key);
    expect(mail.text).toContain(`dollyscope://activate?key=${encodeURIComponent(record.key)}`);
    expect(mail.text).toContain('https://nearbycoder.github.io/dollyscope-site/download/');
    expect(mail.text).toMatch(/14 days/);
    expect(mail.html).toContain(record.key);

    // Stripe redelivers the same event (new signature timestamp), then a new event for the same PI.
    h.clock.now += 60_000;
    const again = await postWebhook(h, event);
    expect(again.status).toBe(200);
    expect(await again.json()).toMatchObject({ received: true, licenseId: record.licenseId, created: false, emailed: false });
    const other = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
    expect(await other.json()).toMatchObject({ licenseId: record.licenseId, created: false });
    expect((await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!.key).toBe(record.key);
    expect(h.email.sent).toHaveLength(1);

    // The success page sees the same key.
    const lic = await h.request('GET', `/api/license?payment_intent=${co.paymentIntentId}&client_secret=${encodeURIComponent(co.clientSecret)}`);
    expect(await lic.json()).toEqual({
      status: 'issued',
      key: record.key,
      deepLink: `dollyscope://activate?key=${encodeURIComponent(record.key)}`,
      email: 'ada@example.com',
    });
  });

  it('issues the identical key from independent stores (no coordination needed between edge locations)', async () => {
    const pi = paymentIntent();
    const event = stripeEvent('payment_intent.succeeded', pi);
    const a = makeHarness();
    const b = makeHarness();
    await postWebhook(a, event);
    b.clock.now += 3_600_000;
    await postWebhook(b, event);
    const ka = (await a.store.get<LicenseRecord>(keys.license(pi.id as string)))!.key;
    const kb = (await b.store.get<LicenseRecord>(keys.license(pi.id as string)))!.key;
    expect(ka).toBe(kb);
  });

  it('works without a pending record (metadata is enough) and issues "standard" keys with live keys', async () => {
    const h = makeHarness({ env: { STRIPE_SECRET_KEY: 'sk_live_123', STRIPE_PUBLISHABLE_KEY: 'pk_live_123' } });
    const pi = paymentIntent({ metadata: { product: 'dollyscope', email: 'grace@example.org' }, livemode: true });
    const res = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi, { livemode: true }));
    expect(res.status).toBe(200);
    const record = (await h.store.get<LicenseRecord>(keys.license(pi.id as string)))!;
    const { payload } = verifyKeyWithNode(record.key, KEYS.publicKey);
    expect(payload).toMatchObject({ e: 'grace@example.org', n: '', k: 'standard' });
    expect(record.livemode).toBe(true);
  });

  it('retries the email on redelivery when the provider failed (500 makes Stripe retry)', async () => {
    const h = makeHarness();
    const { co, event } = await paidCheckout(h);
    h.email.failNext = 1;
    const res = await postWebhook(h, event);
    expect(res.status).toBe(500);
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('email_failed');
    const stored = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(stored.emailSentAt).toBeUndefined();
    expect(stored.lastEmailError).toMatch(/outage/);
    expect(stored.emailAttempts).toBe(1);

    const retry = await postWebhook(h, event);
    expect(retry.status).toBe(200);
    expect(await retry.json()).toMatchObject({ created: false, emailed: true });
    const after = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(after.key).toBe(stored.key);
    expect(after.lastEmailError).toBeUndefined();
    expect(after.emailAttempts).toBe(2);
    expect(h.email.sent).toHaveLength(1);
  });

  it('ignores PaymentIntents for other products', async () => {
    const h = makeHarness();
    const pi = paymentIntent({ metadata: { email: 'a@example.com' } });
    const res = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ received: true, ignored: true });
    expect(h.store.size).toBe(0);
  });

  it('answers 422 when a Dollyscope payment has no usable email (Stripe keeps retrying)', async () => {
    const h = makeHarness();
    const pi = paymentIntent({ metadata: { product: 'dollyscope' }, receipt_email: null });
    const res = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
    expect(res.status).toBe(422);
    expect(h.store.size).toBe(0);
  });

  it('acknowledges unknown events with 200 and does nothing', async () => {
    const h = makeHarness();
    for (const type of ['customer.created', 'payment_intent.created', 'charge.succeeded']) {
      const res = await postWebhook(h, stripeEvent(type, { id: 'obj_1', object: 'thing' }));
      expect(res.status).toBe(200);
      expect(await res.json()).toEqual({ received: true, ignored: true });
    }
    expect(h.store.size).toBe(0);
  });
});

describe('refunds and cancellations', () => {
  it('charge.refunded marks the license refunded; partial refunds only record the amount', async () => {
    const h = makeHarness();
    const { co, event } = await paidCheckout(h);
    await postWebhook(h, event);

    const partial = { id: 'ch_1', object: 'charge', payment_intent: co.paymentIntentId, refunded: false, amount_refunded: 1000 };
    expect(await (await postWebhook(h, stripeEvent('charge.refunded', partial))).json()).toEqual({ received: true, updated: 'license' });
    let record = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(record).toMatchObject({ status: 'active', amountRefunded: 1000 });

    const full = { ...partial, refunded: true, amount_refunded: 5900 };
    const refundEvent = stripeEvent('charge.refunded', full, { created: 1796050000 });
    expect((await postWebhook(h, refundEvent)).status).toBe(200);
    record = (await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!;
    expect(record).toMatchObject({ status: 'refunded', amountRefunded: 5900, refundedAt: 1796050000 });
    // The key itself is unchanged (offline keys cannot be revoked).
    verifyKeyWithNode(record.key, KEYS.publicKey);
  });

  it('a refund that arrives before the succeeded event still lands on the license (no email sent)', async () => {
    const h = makeHarness();
    const { co, event } = await paidCheckout(h);
    const refund = stripeEvent('charge.refunded', { id: 'ch_1', object: 'charge', payment_intent: co.paymentIntentId, refunded: true, amount_refunded: 5900 });
    expect(await (await postWebhook(h, refund)).json()).toEqual({ received: true, updated: 'marker' });
    expect(await h.store.get<VoidMarker>(keys.voided(co.paymentIntentId))).toMatchObject({ status: 'refunded' });

    const res = await postWebhook(h, event);
    expect(await res.json()).toMatchObject({ created: true, emailed: false });
    expect((await h.store.get<LicenseRecord>(keys.license(co.paymentIntentId)))!.status).toBe('refunded');
    expect(h.email.sent).toHaveLength(0);
  });

  it('payment_intent.canceled is recorded for our checkouts and ignored for others', async () => {
    const h = makeHarness();
    const co = await checkout(h);
    const canceled = paymentIntent({ id: co.paymentIntentId, status: 'canceled', canceled_at: 1796041000, metadata: {} });
    expect(await (await postWebhook(h, stripeEvent('payment_intent.canceled', canceled))).json()).toEqual({ received: true, updated: 'marker' });
    expect(await h.store.get<VoidMarker>(keys.voided(co.paymentIntentId))).toMatchObject({ status: 'canceled', at: 1796041000 });

    const foreign = paymentIntent({ id: 'pi_someone_else', status: 'canceled', metadata: {} });
    expect(await (await postWebhook(h, stripeEvent('payment_intent.canceled', foreign))).json()).toEqual({ received: true, updated: 'none' });
  });
});
