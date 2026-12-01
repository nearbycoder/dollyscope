// Minimal Stripe REST client over fetch (form-encoded requests, JSON responses).
// Deliberately not the stripe npm SDK, so the worker stays dependency-free and portable.

import type { FetchLike } from './types.ts';

export interface PaymentIntent {
  id: string;
  object: 'payment_intent';
  amount: number;
  amount_received?: number;
  currency: string;
  status: string;
  client_secret?: string | null;
  created: number;
  livemode: boolean;
  metadata?: Record<string, string> | null;
  receipt_email?: string | null;
  description?: string | null;
  canceled_at?: number | null;
}

export class StripeApiError extends Error {
  readonly status: number;
  readonly type: string | null;
  readonly code: string | null;
  readonly param: string | null;
  constructor(status: number, message: string, type: string | null, code: string | null, param: string | null) {
    super(message);
    this.status = status;
    this.type = type;
    this.code = code;
    this.param = param;
  }
}

type FormValue = string | number | boolean | null | undefined | FormObject;
interface FormObject {
  [key: string]: FormValue;
}

/** Stripe's bracket notation: { metadata: { a: 'b' } } → metadata[a]=b. Null/undefined are skipped. */
export function formEncode(params: FormObject): URLSearchParams {
  const out = new URLSearchParams();
  const walk = (prefix: string, value: FormValue): void => {
    if (value === null || value === undefined) return;
    if (typeof value === 'object') {
      for (const [k, v] of Object.entries(value)) walk(prefix ? `${prefix}[${k}]` : k, v);
    } else {
      out.append(prefix, String(value));
    }
  };
  walk('', params);
  return out;
}

export interface StripeClient {
  createPaymentIntent(params: FormObject, idempotencyKey: string): Promise<PaymentIntent>;
  /** null when Stripe says the PaymentIntent does not exist. */
  retrievePaymentIntent(id: string): Promise<PaymentIntent | null>;
}

export interface StripeClientOptions {
  secretKey: string;
  apiBase: string;
  fetch: FetchLike;
  timeoutMs?: number;
  /** Total attempts for network errors / 409 / 429 / 5xx (same Idempotency-Key on every try). */
  maxAttempts?: number;
}

export function createStripeClient(options: StripeClientOptions): StripeClient {
  const { secretKey, apiBase, fetch: fetchFn, timeoutMs = 10_000, maxAttempts = 2 } = options;

  async function request(method: 'GET' | 'POST', path: string, body?: URLSearchParams, idempotencyKey?: string): Promise<unknown> {
    const headers: Record<string, string> = {
      Authorization: `Bearer ${secretKey}`,
      'User-Agent': 'dollyscope-license/1.0',
    };
    if (body) headers['Content-Type'] = 'application/x-www-form-urlencoded';
    if (idempotencyKey) headers['Idempotency-Key'] = idempotencyKey;

    let lastError: unknown;
    for (let attempt = 1; attempt <= maxAttempts; attempt++) {
      let res: Response;
      try {
        res = await fetchFn(`${apiBase}${path}`, {
          method,
          headers,
          body: body?.toString(),
          signal: AbortSignal.timeout(timeoutMs),
        });
      } catch (err) {
        lastError = err;
        if (attempt < maxAttempts) {
          await sleep(250 * attempt);
          continue;
        }
        throw new StripeApiError(0, `Stripe request failed: ${(err as Error).message}`, 'network_error', null, null);
      }
      const text = await res.text();
      let data: unknown = null;
      try {
        data = text ? JSON.parse(text) : null;
      } catch {
        // fall through with data = null
      }
      if (res.ok) return data;
      const e = (data as { error?: { message?: string; type?: string; code?: string; param?: string } } | null)?.error;
      const error = new StripeApiError(
        res.status,
        e?.message ?? `Stripe HTTP ${res.status}`,
        e?.type ?? null,
        e?.code ?? null,
        e?.param ?? null,
      );
      const retryable = res.status === 409 || res.status === 429 || res.status >= 500;
      if (retryable && res.headers.get('Stripe-Should-Retry') !== 'false' && attempt < maxAttempts) {
        lastError = error;
        await sleep(250 * attempt);
        continue;
      }
      throw error;
    }
    throw lastError;
  }

  return {
    async createPaymentIntent(params, idempotencyKey) {
      return (await request('POST', '/v1/payment_intents', formEncode(params), idempotencyKey)) as PaymentIntent;
    },
    async retrievePaymentIntent(id) {
      try {
        return (await request('GET', `/v1/payment_intents/${encodeURIComponent(id)}`)) as PaymentIntent;
      } catch (err) {
        if (err instanceof StripeApiError && err.status === 404) return null;
        throw err;
      }
    },
  };
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}
