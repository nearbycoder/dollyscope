import { describe, expect, it } from 'vitest';

import { json, makeHarness, SITE_ORIGIN } from './helpers.ts';

function preflight(h: ReturnType<typeof makeHarness>, path: string, origin: string) {
  return h.request('OPTIONS', path, { origin, headers: { 'Access-Control-Request-Method': 'POST', 'Access-Control-Request-Headers': 'content-type' } });
}

describe('CORS and origin policy', () => {
  it('answers preflights from SITE_ORIGIN', async () => {
    const h = makeHarness();
    const res = await preflight(h, '/api/checkout', SITE_ORIGIN);
    expect(res.status).toBe(204);
    expect(res.headers.get('Access-Control-Allow-Origin')).toBe(SITE_ORIGIN);
    expect(res.headers.get('Access-Control-Allow-Methods')).toBe('GET, POST, OPTIONS');
    expect(res.headers.get('Access-Control-Allow-Headers')).toBe('Content-Type');
    expect(res.headers.get('Access-Control-Max-Age')).toBe('86400');
    expect(res.headers.get('Vary')).toBe('Origin');
  });

  it('adds Access-Control-Allow-Origin to real responses, including errors', async () => {
    const h = makeHarness();
    const ok = await h.request('GET', '/api/health', { origin: SITE_ORIGIN });
    expect(ok.headers.get('Access-Control-Allow-Origin')).toBe(SITE_ORIGIN);
    expect(ok.headers.get('Access-Control-Expose-Headers')).toBe('Retry-After');
    const bad = await h.request('POST', '/api/checkout', { body: { email: 'x' }, origin: SITE_ORIGIN });
    expect(bad.status).toBe(400);
    expect(bad.headers.get('Access-Control-Allow-Origin')).toBe(SITE_ORIGIN);
  });

  it('allows localhost:4100 in test/mock mode only', async () => {
    for (const origin of ['http://localhost:4100', 'http://127.0.0.1:4100']) {
      const test = makeHarness();
      expect((await preflight(test, '/api/checkout', origin)).headers.get('Access-Control-Allow-Origin')).toBe(origin);
      const mock = makeHarness({ env: { MOCK_PAYMENTS: '1' } });
      expect((await preflight(mock, '/api/checkout', origin)).status).toBe(204);

      const live = makeHarness({ env: { STRIPE_SECRET_KEY: 'sk_live_x', STRIPE_PUBLISHABLE_KEY: 'pk_live_x' } });
      const res = await preflight(live, '/api/checkout', origin);
      expect(res.status).toBe(403);
      expect(res.headers.get('Access-Control-Allow-Origin')).toBeNull();
    }
  });

  it('refuses other origins outright (403, no CORS headers), even for simple requests', async () => {
    const h = makeHarness();
    for (const origin of ['https://evil.example', 'https://nearbycoder.github.io.evil.example', 'http://localhost:4101', 'null']) {
      const pre = await preflight(h, '/api/checkout', origin);
      expect(pre.status).toBe(403);
      expect(pre.headers.get('Access-Control-Allow-Origin')).toBeNull();
      const post = await h.request('POST', '/api/recover', { body: { email: 'a@example.com' }, origin, headers: { 'Content-Type': 'text/plain' } });
      expect(post.status).toBe(403);
      expect(await post.json()).toEqual({ error: { code: 'origin_not_allowed', message: expect.any(String) } });
    }
    await h.flush();
    expect(h.email.sent).toHaveLength(0);
  });

  it('lets server-to-server calls without Origin through, and never origin-checks the webhook', async () => {
    const h = makeHarness();
    expect((await h.request('GET', '/api/health')).status).toBe(200);
    const res = await h.request('POST', '/api/webhook', { body: '{}', origin: 'https://evil.example' });
    expect(res.status).toBe(400); // reaches signature verification
    expect(((await res.json()) as { error: { code: string } }).error.code).toBe('invalid_signature');
  });

  it('supports several comma-separated SITE_ORIGIN values (paths ignored)', async () => {
    const h = makeHarness({ env: { SITE_ORIGIN: 'https://nearbycoder.github.io/dollyscope-site/, https://dollyscope.example' } });
    expect((await preflight(h, '/api/checkout', 'https://dollyscope.example')).status).toBe(204);
    expect((await preflight(h, '/api/checkout', SITE_ORIGIN)).status).toBe(204);
  });
});

describe('routing and basic endpoints', () => {
  it('GET /api/health → {ok:true}', async () => {
    const res = await makeHarness().request('GET', '/api/health');
    expect(res.status).toBe(200);
    expect(res.headers.get('Content-Type')).toBe('application/json; charset=utf-8');
    expect(await res.json()).toEqual({ ok: true });
  });

  it('GET /api/config reflects the environment', async () => {
    expect(await json(await makeHarness().request('GET', '/api/config'))).toEqual({
      publishableKey: 'pk_test_123',
      currency: 'usd',
      launchPriceCents: 5900,
      regularPriceCents: 8900,
      launchPricing: true,
      testMode: true,
      mockPayments: false,
    });
    const live = makeHarness({
      env: { STRIPE_SECRET_KEY: 'sk_live_1', STRIPE_PUBLISHABLE_KEY: 'pk_live_1', LAUNCH_PRICING: 'false', PRICE_REGULAR_CENTS: '9900' },
    });
    expect(await json(await live.request('GET', '/api/config'))).toMatchObject({
      publishableKey: 'pk_live_1',
      regularPriceCents: 9900,
      launchPricing: false,
      testMode: false,
    });
    const restricted = makeHarness({ env: { STRIPE_SECRET_KEY: 'rk_test_1' } });
    expect((await json(await restricted.request('GET', '/api/config'))).testMode).toBe(true);
  });

  it('404 for unknown paths, 405 (with Allow) for wrong methods', async () => {
    const h = makeHarness();
    const missing = await h.request('GET', '/api/nope');
    expect(missing.status).toBe(404);
    expect(await missing.json()).toEqual({ error: { code: 'not_found', message: 'Not found.' } });
    expect((await h.request('GET', '/')).status).toBe(404);
    const wrong = await h.request('GET', '/api/checkout');
    expect(wrong.status).toBe(405);
    expect(wrong.headers.get('Allow')).toBe('POST, OPTIONS');
    expect(((await wrong.json()) as { error: { code: string } }).error.code).toBe('method_not_allowed');
  });

  it('turns unexpected failures into 500 internal_error without leaking details', async () => {
    const h = makeHarness();
    h.store.get = async () => {
      throw new Error('disk on fire');
    };
    const res = await h.request('GET', '/api/license?payment_intent=pi_1&client_secret=s');
    expect(res.status).toBe(500);
    const body = (await res.json()) as { error: { code: string; message: string } };
    expect(body.error.code).toBe('internal_error');
    expect(body.error.message).not.toMatch(/fire/);
  });
});
