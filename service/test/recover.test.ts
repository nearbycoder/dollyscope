import { describe, expect, it } from 'vitest';

import { keys, type LicenseRecord } from '../src/store.ts';
import { makeHarness, paymentIntent, postWebhook, SITE_ORIGIN, stripeEvent, type Harness } from './helpers.ts';

async function issue(h: Harness, id: string, email: string, created: number) {
  const pi = paymentIntent({ id, created, client_secret: `${id}_secret_x`, metadata: { product: 'dollyscope', email, name: 'Ada' } });
  const res = await postWebhook(h, stripeEvent('payment_intent.succeeded', pi));
  expect(res.status).toBe(200);
  return (await h.store.get<LicenseRecord>(keys.license(id)))!;
}

function recover(h: Harness, body: unknown, ip = '203.0.113.7') {
  return h.request('POST', '/api/recover', { body, origin: SITE_ORIGIN, headers: { 'CF-Connecting-IP': ip } });
}

async function expect202(res: Response) {
  expect(res.status).toBe(202);
  expect(await res.json()).toEqual({ ok: true });
}

describe('POST /api/recover', () => {
  it('emails every active license for the address, in purchase order', async () => {
    const h = makeHarness();
    const first = await issue(h, 'pi_recover_a', 'ada@example.com', 1796040000);
    const second = await issue(h, 'pi_recover_b', 'ada@example.com', 1796140000);
    await issue(h, 'pi_recover_c', 'someone@example.com', 1796040000);
    h.email.sent.length = 0;

    await expect202(await recover(h, { email: '  ADA@example.com ' }));
    expect(h.email.sent).toHaveLength(0); // nothing happens before the response…
    await h.flush(); // …the work runs in ctx.waitUntil
    expect(h.email.sent).toHaveLength(1);
    const mail = h.email.sent[0]!;
    expect(mail.to).toBe('ada@example.com');
    expect(mail.subject).toMatch(/license keys/);
    expect(mail.text.indexOf(first.key)).toBeGreaterThan(-1);
    expect(mail.text.indexOf(second.key)).toBeGreaterThan(mail.text.indexOf(first.key));
    expect(mail.text).toContain(`dollyscope://activate?key=${encodeURIComponent(second.key)}`);
    expect(mail.html).toContain(first.key);
  });

  it('leaves refunded licenses out', async () => {
    const h = makeHarness();
    const kept = await issue(h, 'pi_keep', 'ada@example.com', 1796040000);
    const refunded = await issue(h, 'pi_refund', 'ada@example.com', 1796040000);
    await postWebhook(h, stripeEvent('charge.refunded', { id: 'ch_1', object: 'charge', payment_intent: 'pi_refund', refunded: true, amount_refunded: 5900 }));
    h.email.sent.length = 0;
    await expect202(await recover(h, { email: 'ada@example.com' }));
    await h.flush();
    expect(h.email.sent).toHaveLength(1);
    expect(h.email.sent[0]!.text).toContain(kept.key);
    expect(h.email.sent[0]!.text).not.toContain(refunded.key);
  });

  it('always answers 202 {ok:true}, whatever the input, and sends nothing when there is nothing to send', async () => {
    const h = makeHarness();
    for (const body of [{ email: 'nobody@example.com' }, { email: 'not-an-email' }, {}, '{bad json', '[]', { email: 5 }]) {
      await expect202(await recover(h, body));
    }
    await h.flush();
    expect(h.email.sent).toHaveLength(0);
  });

  it('rate limits to 5 per email per hour (silently, still 202)', async () => {
    const h = makeHarness();
    await issue(h, 'pi_rl', 'ada@example.com', 1796040000);
    h.email.sent.length = 0;
    for (let i = 0; i < 7; i++) {
      // Different IPs, so only the per-email limit applies.
      await expect202(await recover(h, { email: 'ada@example.com' }, `198.51.100.${i}`));
      await h.flush();
    }
    expect(h.email.sent).toHaveLength(5);

    h.clock.now += 3600 * 1000; // next window
    await expect202(await recover(h, { email: 'ada@example.com' }, '198.51.100.99'));
    await h.flush();
    expect(h.email.sent).toHaveLength(6);
  });

  it('rate limits to 20 per IP per hour across emails', async () => {
    const h = makeHarness();
    for (let i = 0; i < 25; i++) await issue(h, `pi_ip_${i}`, `user${i}@example.com`, 1796040000);
    h.email.sent.length = 0;
    for (let i = 0; i < 25; i++) {
      await expect202(await recover(h, { email: `user${i}@example.com` }, '192.0.2.1'));
      await h.flush();
    }
    expect(h.email.sent).toHaveLength(20);
    // Another IP is unaffected.
    await expect202(await recover(h, { email: 'user24@example.com' }, '192.0.2.2'));
    await h.flush();
    expect(h.email.sent).toHaveLength(21);
  });
});
