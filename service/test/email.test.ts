import { describe, expect, it } from 'vitest';

import { createApp } from '../src/app.ts';
import { ConsoleEmailProvider, licenseEmail, recoveryEmail, ResendEmailProvider } from '../src/email.ts';
import { silentLogger } from '../src/log.ts';
import { MemoryStore } from '../src/store.ts';
import type { FetchLike } from '../src/types.ts';
import { KEYS, paymentIntent, stripeEvent, stripeSignature, WEBHOOK_SECRET } from './helpers.ts';

const KEY = 'DS1.eyJ2IjoxfQ.c2lnbmF0dXJl';

describe('email templates', () => {
  it('license email has the key, deep link, download link and refund policy in text and HTML', () => {
    const m = licenseEmail({ email: 'ada@example.com', name: 'Ada', key: KEY, licenseId: 'lic_0123456789abcdef0123', testMode: false });
    expect(m.subject).toBe('Your Dollyscope license key');
    for (const body of [m.text, m.html]) {
      expect(body).toContain(KEY);
      expect(body).toContain(`dollyscope://activate?key=${encodeURIComponent(KEY)}`);
      expect(body).toContain('https://nearbycoder.github.io/dollyscope-site/download/');
      expect(body).toContain('within 14 days of purchase for a full refund');
      expect(body).toContain('lic_0123456789abcdef0123');
    }
    expect(m.text).toMatch(/^Hi Ada,/);
    expect(m.text).not.toMatch(/TEST MODE/);
    expect(m.html).toMatch(/^<!doctype html>/);
  });

  it('escapes customer-controlled values in HTML and flags test mode', () => {
    const m = licenseEmail({ email: 'a@example.com', name: '<img src=x onerror=alert(1)> & "Bob"', key: KEY, licenseId: 'lic_x', testMode: true });
    expect(m.html).not.toContain('<img src=x');
    expect(m.html).toContain('&lt;img src=x onerror=alert(1)&gt; &amp; &quot;Bob&quot;');
    expect(m.subject).toBe('[Test] Your Dollyscope license key');
    expect(m.text).toMatch(/^TEST MODE/);
  });

  it('greets without a name when there is none', () => {
    expect(licenseEmail({ email: 'a@example.com', name: '', key: KEY, licenseId: 'lic_x', testMode: false }).text).toMatch(/^Hi,\n/);
  });

  it('recovery email lists every license', () => {
    const one = recoveryEmail({ email: 'a@example.com', licenses: [{ key: KEY, licenseId: 'lic_a', issuedAt: 1764547200 }], testMode: false });
    expect(one.subject).toBe('Your Dollyscope license key');
    expect(one.text).toContain('purchased 2025-12-01');
    const two = recoveryEmail({
      email: 'a@example.com',
      licenses: [
        { key: `${KEY}A`, licenseId: 'lic_a', issuedAt: 1764547200 },
        { key: `${KEY}B`, licenseId: 'lic_b', issuedAt: 1767225600 },
      ],
      testMode: false,
    });
    expect(two.subject).toBe('Your Dollyscope license keys');
    expect(two.text).toContain('License 2 of 2');
    expect(two.html).toContain(`${KEY}B`);
    expect(two.text).toMatch(/Didn't ask for this\?/);
  });
});

describe('email providers', () => {
  it('console provider prints the message instead of sending it', async () => {
    const lines: string[] = [];
    await new ConsoleEmailProvider({ from: 'Dollyscope <x@example.com>', log: (t) => lines.push(t) }).send({
      to: 'a@example.com',
      subject: 'Hello',
      text: 'Body',
      html: '<p>Body</p>',
    });
    expect(lines.join('\n')).toMatch(/To: a@example\.com[\s\S]*Subject: Hello[\s\S]*Body/);
  });

  it('Resend adapter posts the documented request and surfaces failures', async () => {
    const calls: Request[] = [];
    let status = 200;
    const fetchStub: FetchLike = async (input, init) => {
      calls.push(new Request(input, init));
      return new Response(status === 200 ? '{"id":"email_1"}' : '{"message":"invalid from"}', { status });
    };
    const resend = new ResendEmailProvider({ apiKey: 're_test_123', from: 'Dollyscope <licenses@dollyscope.example>', fetch: fetchStub });
    await resend.send({ to: 'a@example.com', subject: 'S', text: 'T', html: '<p>H</p>', idempotencyKey: 'license-email/pi_1' });
    const req = calls[0]!;
    expect(req.url).toBe('https://api.resend.com/emails');
    expect(req.method).toBe('POST');
    expect(req.headers.get('Authorization')).toBe('Bearer re_test_123');
    expect(req.headers.get('Content-Type')).toBe('application/json');
    expect(req.headers.get('Idempotency-Key')).toBe('license-email/pi_1');
    expect(await req.json()).toEqual({ from: 'Dollyscope <licenses@dollyscope.example>', to: ['a@example.com'], subject: 'S', text: 'T', html: '<p>H</p>' });

    status = 422;
    await expect(resend.send({ to: 'a@example.com', subject: 'S', text: 'T', html: 'H' })).rejects.toThrow(/Resend responded 422/);
  });

  it('EMAIL_PROVIDER=resend routes license emails through Resend', async () => {
    const sent: Request[] = [];
    const app = createApp({
      store: new MemoryStore(),
      log: silentLogger,
      now: () => 1796040100_000,
      fetch: async (input, init) => {
        sent.push(new Request(input, init));
        return new Response('{"id":"email_1"}', { status: 200 });
      },
    });
    const env = {
      MOCK_PAYMENTS: '1',
      LICENSE_PRIVATE_KEY: KEYS.privateB64,
      STRIPE_WEBHOOK_SECRET: WEBHOOK_SECRET,
      EMAIL_PROVIDER: 'resend',
      RESEND_API_KEY: 're_live_abc',
      EMAIL_FROM: 'Dollyscope <licenses@dollyscope.example>',
    };
    const payload = JSON.stringify(stripeEvent('payment_intent.succeeded', paymentIntent()));
    const res = await app.fetch(
      new Request('https://license.example.test/api/webhook', {
        method: 'POST',
        body: payload,
        headers: { 'Stripe-Signature': stripeSignature(payload, WEBHOOK_SECRET, 1796040100) },
      }),
      env,
    );
    expect(res.status).toBe(200);
    expect(sent).toHaveLength(1);
    expect(sent[0]!.url).toBe('https://api.resend.com/emails');
    expect(((await sent[0]!.json()) as { to: string[] }).to).toEqual(['ada@example.com']);
  });
});
