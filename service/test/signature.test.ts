import { createHmac } from 'node:crypto';
import { describe, expect, it } from 'vitest';

import { utf8 } from '../src/encoding.ts';
import { parseSignatureHeader, signStripePayload, verifyStripeSignature } from '../src/stripe-signature.ts';
import { makeHarness, paymentIntent, postWebhook, stripeEvent, stripeSignature, WEBHOOK_SECRET } from './helpers.ts';

const payload = JSON.stringify({ id: 'evt_1', type: 'payment_intent.succeeded', data: { object: {} } }, null, 2);
const NOW = 1796040000;

function hex(secret: string, t: number, body: string) {
  return createHmac('sha256', secret).update(`${t}.${body}`).digest('hex');
}

async function check(header: string | null, options: { now?: number; body?: string; secret?: string } = {}) {
  return verifyStripeSignature({
    payload: utf8(options.body ?? payload),
    header,
    secret: options.secret ?? WEBHOOK_SECRET,
    nowSeconds: options.now ?? NOW,
  });
}

describe('Stripe-Signature verification', () => {
  it('accepts a signature computed the way Stripe documents it (node:crypto HMAC)', async () => {
    expect(await check(`t=${NOW},v1=${hex(WEBHOOK_SECRET, NOW, payload)}`)).toEqual({ ok: true, timestamp: NOW });
  });

  it('signs exactly like Stripe (cross-checked against node:crypto)', async () => {
    expect(await signStripePayload(WEBHOOK_SECRET, payload, NOW)).toBe(`t=${NOW},v1=${hex(WEBHOOK_SECRET, NOW, payload)}`);
  });

  it('rejects a signature made with another secret', async () => {
    const res = await check(`t=${NOW},v1=${hex('whsec_someone_else', NOW, payload)}`);
    expect(res).toMatchObject({ ok: false, reason: 'no_matching_signature' });
  });

  it('rejects a modified body', async () => {
    const res = await check(`t=${NOW},v1=${hex(WEBHOOK_SECRET, NOW, payload)}`, { body: payload.replace('evt_1', 'evt_2') });
    expect(res).toMatchObject({ ok: false, reason: 'no_matching_signature' });
  });

  it('rejects a signature over a different timestamp (no replay with a fresh t)', async () => {
    const res = await check(`t=${NOW},v1=${hex(WEBHOOK_SECRET, NOW - 1, payload)}`);
    expect(res).toMatchObject({ ok: false, reason: 'no_matching_signature' });
  });

  it('rejects stale timestamps (> 300 s old) and far-future ones, accepts the edges', async () => {
    const header = (t: number) => `t=${t},v1=${hex(WEBHOOK_SECRET, t, payload)}`;
    expect(await check(header(NOW - 301))).toMatchObject({ ok: false, reason: 'timestamp_out_of_tolerance' });
    expect(await check(header(NOW + 301))).toMatchObject({ ok: false, reason: 'timestamp_out_of_tolerance' });
    expect(await check(header(NOW - 300))).toMatchObject({ ok: true });
    expect(await check(header(NOW + 300))).toMatchObject({ ok: true });
  });

  it('accepts any matching v1 among several (secret rotation), ignoring v0 and unknown schemes', async () => {
    const good = hex(WEBHOOK_SECRET, NOW, payload);
    const other = hex('whsec_old_secret', NOW, payload);
    expect(await check(`t=${NOW},v1=${other},v1=${good}`)).toMatchObject({ ok: true });
    expect(await check(`t=${NOW},v1=${good},v1=${other}`)).toMatchObject({ ok: true });
    expect(await check(`t=${NOW},v0=${good},v1=${other}`)).toMatchObject({ ok: false, reason: 'no_matching_signature' });
    expect(await check(`v1=${other}, t=${NOW}, v1=${good}, x=1`)).toMatchObject({ ok: true });
    // A v0 alone is not a v1.
    expect(await check(`t=${NOW},v0=${good}`)).toMatchObject({ ok: false, reason: 'malformed_header' });
  });

  it('rejects malformed headers', async () => {
    const good = hex(WEBHOOK_SECRET, NOW, payload);
    expect(await check(null)).toMatchObject({ ok: false, reason: 'missing_header' });
    expect(await check('')).toMatchObject({ ok: false, reason: 'missing_header' });
    for (const header of [
      'garbage',
      `v1=${good}`, // no timestamp
      `t=${NOW}`, // no signature
      `t=abc,v1=${good}`,
      `t=-5,v1=${good}`,
      `t=1.5,v1=${good}`,
      `t=${NOW},t=${NOW},v1=${good}`, // ambiguous timestamp
      `t=,v1=${good}`,
    ]) {
      expect(await check(header), header).toMatchObject({ ok: false, reason: 'malformed_header' });
    }
    // Non-hex or wrong-length v1 values simply do not match.
    expect(await check(`t=${NOW},v1=zz${good.slice(2)}`)).toMatchObject({ ok: false, reason: 'no_matching_signature' });
    expect(await check(`t=${NOW},v1=${good.slice(0, 62)}`)).toMatchObject({ ok: false, reason: 'no_matching_signature' });
    expect(await check(`t=${NOW},v1=`)).toMatchObject({ ok: false, reason: 'no_matching_signature' });
  });

  it('parses the header into t and every v1', () => {
    expect(parseSignatureHeader('t=12,v1=aa,v0=bb,v1=cc')).toEqual({ timestamp: 12, signatures: ['aa', 'cc'] });
  });
});

describe('POST /api/webhook signature handling', () => {
  const event = stripeEvent('payment_intent.succeeded', paymentIntent());

  it('answers 400 invalid_signature for a bad signature and issues nothing', async () => {
    const h = makeHarness();
    const res = await postWebhook(h, event, { secret: 'whsec_wrong' });
    expect(res.status).toBe(400);
    expect(await res.json()).toEqual({ error: { code: 'invalid_signature', message: expect.any(String) } });
    expect(h.store.size).toBe(0);
    expect(h.email.sent).toHaveLength(0);
  });

  it('answers 400 for a missing header and for a stale timestamp', async () => {
    const h = makeHarness();
    const body = JSON.stringify(event);
    const missing = await h.request('POST', '/api/webhook', { body });
    expect(missing.status).toBe(400);
    const stale = await postWebhook(h, event, { timestamp: Math.floor(h.clock.now / 1000) - 301 });
    expect(stale.status).toBe(400);
    expect(((await stale.json()) as { error: { code: string } }).error.code).toBe('invalid_signature');
  });

  it('verifies against the raw bytes, so re-serialized JSON fails', async () => {
    const h = makeHarness();
    const raw = JSON.stringify(event, null, 2);
    const t = Math.floor(h.clock.now / 1000);
    const header = stripeSignature(raw, WEBHOOK_SECRET, t);
    const res = await h.request('POST', '/api/webhook', { body: JSON.stringify(event), headers: { 'Stripe-Signature': header } });
    expect(res.status).toBe(400);
    const ok = await h.request('POST', '/api/webhook', { body: raw, headers: { 'Stripe-Signature': header } });
    expect(ok.status).toBe(200);
  });

  it('refuses oversized bodies before reading them (413)', async () => {
    const h = makeHarness();
    const res = await h.request('POST', '/api/webhook', { body: '{}', headers: { 'Content-Length': String(2 * 1024 * 1024) } });
    expect(res.status).toBe(413);
  });

  it('rejects a validly signed body that is not JSON with 400 invalid_payload', async () => {
    const h = makeHarness();
    const res = await postWebhook(h, 'not json');
    expect(res.status).toBe(400);
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('invalid_payload');
  });
});
