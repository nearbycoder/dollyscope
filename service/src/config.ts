// Environment → validated settings. Every variable is documented in PAYMENTS.md.

import type { Env } from './types.ts';

export const CURRENCY = 'usd';
export const DEFAULT_SITE_ORIGIN = 'https://nearbycoder.github.io';
export const DEFAULT_STRIPE_API_BASE = 'https://api.stripe.com';
export const DEFAULT_LAUNCH_PRICE_CENTS = 5900;
export const DEFAULT_REGULAR_PRICE_CENTS = 8900;
export const DEFAULT_EMAIL_FROM = 'Dollyscope <licenses@example.com>';
/** The site's local dev server; allowed by CORS only in test/mock mode. */
export const DEV_SITE_ORIGINS = ['http://localhost:4100', 'http://127.0.0.1:4100'];
/** Used to sign simulated webhooks when MOCK_PAYMENTS=1 and no secret is configured. */
export const MOCK_WEBHOOK_SECRET = 'whsec_mock_dollyscope_local_dev';
export const DOWNLOAD_URL = 'https://nearbycoder.github.io/dollyscope-site/download/';
export const REFUND_WINDOW_DAYS = 14;

export type EmailProviderName = 'console' | 'resend';

export interface Config {
  mockPayments: boolean;
  /** Stripe test keys (sk_test_/rk_test_) or mock mode. Keys are issued with kind "test". */
  testMode: boolean;
  stripeSecretKey: string | null;
  stripePublishableKey: string;
  stripeWebhookSecret: string | null;
  stripeApiBase: string;
  licensePrivateKey: string | null;
  launchPricing: boolean;
  launchPriceCents: number;
  regularPriceCents: number;
  /** What a checkout charges right now. */
  priceCents: number;
  allowedOrigins: Set<string>;
  emailProvider: EmailProviderName;
  resendApiKey: string | null;
  emailFrom: string;
  /** Misconfigurations. Checkout refuses to take payments while any exist. */
  problems: string[];
}

function text(value: unknown): string {
  return value === undefined || value === null ? '' : String(value).trim();
}

const TRUE = new Set(['1', 'true', 'yes', 'on']);
const FALSE = new Set(['0', 'false', 'no', 'off']);

function flag(value: unknown, fallback: boolean, name: string, problems: string[]): boolean {
  const v = text(value).toLowerCase();
  if (v === '') return fallback;
  if (TRUE.has(v)) return true;
  if (FALSE.has(v)) return false;
  problems.push(`${name} must be true or false (got "${v}")`);
  return fallback;
}

function cents(value: unknown, fallback: number, name: string, problems: string[]): number {
  const v = text(value);
  if (v === '') return fallback;
  const n = Number(v);
  // Stripe's USD minimum is 50 cents.
  if (!/^\d+$/.test(v) || !Number.isSafeInteger(n) || n < 50) {
    problems.push(`${name} must be a whole number of cents >= 50 (got "${v}")`);
    return fallback;
  }
  return n;
}

function origins(value: unknown, problems: string[]): string[] {
  const raw = text(value) || DEFAULT_SITE_ORIGIN;
  const out: string[] = [];
  for (const entry of raw.split(',').map((s) => s.trim()).filter(Boolean)) {
    try {
      const url = new URL(entry);
      if (url.protocol !== 'https:' && url.protocol !== 'http:') throw new Error('not http(s)');
      out.push(url.origin);
    } catch {
      problems.push(`SITE_ORIGIN entry is not a URL origin: "${entry}"`);
    }
  }
  return out;
}

export function loadConfig(env: Env): Config {
  const problems: string[] = [];
  const stripeSecretKey = text(env.STRIPE_SECRET_KEY) || null;
  let mockPayments = flag(env.MOCK_PAYMENTS, false, 'MOCK_PAYMENTS', problems);
  // Mock mode hands out keys signed with the configured private key for free, so it must
  // never run next to live Stripe credentials (a sign that this is production).
  if (mockPayments && /^(sk|rk)_live_/.test(stripeSecretKey ?? '')) {
    problems.push('MOCK_PAYMENTS=1 cannot be combined with a live Stripe key; mock mode stays off');
    mockPayments = false;
  }
  const stripePublishableKey = text(env.STRIPE_PUBLISHABLE_KEY);
  const testMode = mockPayments || /^(sk|rk)_test_/.test(stripeSecretKey ?? '');

  if (!mockPayments) {
    if (!stripeSecretKey) problems.push('STRIPE_SECRET_KEY is not set');
    else if (!/^(sk|rk)_(test|live)_/.test(stripeSecretKey)) problems.push('STRIPE_SECRET_KEY is not a Stripe secret or restricted key');
    if (!stripePublishableKey) problems.push('STRIPE_PUBLISHABLE_KEY is not set');
    else if (stripeSecretKey && /_live_/.test(stripeSecretKey) !== stripePublishableKey.startsWith('pk_live_')) {
      problems.push('STRIPE_SECRET_KEY and STRIPE_PUBLISHABLE_KEY are from different modes (test vs live)');
    }
    if (!text(env.STRIPE_WEBHOOK_SECRET)) problems.push('STRIPE_WEBHOOK_SECRET is not set');
  }
  const stripeWebhookSecret = text(env.STRIPE_WEBHOOK_SECRET) || (mockPayments ? MOCK_WEBHOOK_SECRET : null);

  let stripeApiBase = (text(env.STRIPE_API_BASE) || DEFAULT_STRIPE_API_BASE).replace(/\/+$/, '');
  try {
    if (!/^https?:$/.test(new URL(stripeApiBase).protocol)) throw new Error('not http(s)');
  } catch {
    problems.push(`STRIPE_API_BASE is not an http(s) URL: "${stripeApiBase}"`);
    stripeApiBase = DEFAULT_STRIPE_API_BASE;
  }

  const licensePrivateKey = text(env.LICENSE_PRIVATE_KEY) || null;
  if (!licensePrivateKey) problems.push('LICENSE_PRIVATE_KEY is not set');

  const launchPricing = flag(env.LAUNCH_PRICING, true, 'LAUNCH_PRICING', problems);
  const launchPriceCents = cents(env.PRICE_LAUNCH_CENTS, DEFAULT_LAUNCH_PRICE_CENTS, 'PRICE_LAUNCH_CENTS', problems);
  const regularPriceCents = cents(env.PRICE_REGULAR_CENTS, DEFAULT_REGULAR_PRICE_CENTS, 'PRICE_REGULAR_CENTS', problems);

  const allowedOrigins = new Set(origins(env.SITE_ORIGIN, problems));
  if (testMode) for (const o of DEV_SITE_ORIGINS) allowedOrigins.add(o);

  const providerName = text(env.EMAIL_PROVIDER).toLowerCase() || 'console';
  let emailProvider: EmailProviderName = 'console';
  if (providerName === 'console' || providerName === 'resend') emailProvider = providerName;
  else problems.push(`EMAIL_PROVIDER must be "console" or "resend" (got "${providerName}")`);
  const resendApiKey = text(env.RESEND_API_KEY) || null;
  const emailFrom = text(env.EMAIL_FROM) || DEFAULT_EMAIL_FROM;
  if (emailProvider === 'resend') {
    if (!resendApiKey) problems.push('RESEND_API_KEY is required when EMAIL_PROVIDER=resend');
    if (!text(env.EMAIL_FROM)) problems.push('EMAIL_FROM is required when EMAIL_PROVIDER=resend');
  }

  return {
    mockPayments,
    testMode,
    stripeSecretKey,
    stripePublishableKey,
    stripeWebhookSecret,
    stripeApiBase,
    licensePrivateKey,
    launchPricing,
    launchPriceCents,
    regularPriceCents,
    priceCents: launchPricing ? launchPriceCents : regularPriceCents,
    allowedOrigins,
    emailProvider,
    resendApiKey,
    emailFrom,
    problems,
  };
}
