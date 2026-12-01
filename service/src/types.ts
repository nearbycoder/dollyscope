// Minimal structural types for the host environment, so the worker needs no
// @cloudflare/workers-types and adapts to any fetch-style host.

/** The subset of the Workers KV API the store uses. */
export interface KVNamespaceLike {
  get(key: string): Promise<string | null>;
  put(key: string, value: string, options?: { expirationTtl?: number }): Promise<void>;
  delete(key: string): Promise<void>;
  list(options?: { prefix?: string; limit?: number; cursor?: string | null }): Promise<{
    keys: { name: string; expiration?: number }[];
    list_complete: boolean;
    cursor?: string;
  }>;
}

/**
 * Worker bindings. Every setting is a string (Workers vars may also arrive as TOML
 * numbers/booleans, which the config loader coerces). See PAYMENTS.md for each one.
 */
export interface Env {
  STRIPE_SECRET_KEY?: string;
  STRIPE_PUBLISHABLE_KEY?: string;
  STRIPE_WEBHOOK_SECRET?: string;
  STRIPE_API_BASE?: string;
  LICENSE_PRIVATE_KEY?: string;
  LAUNCH_PRICING?: string | boolean;
  PRICE_LAUNCH_CENTS?: string | number;
  PRICE_REGULAR_CENTS?: string | number;
  SITE_ORIGIN?: string;
  EMAIL_PROVIDER?: string;
  RESEND_API_KEY?: string;
  EMAIL_FROM?: string;
  MOCK_PAYMENTS?: string | number | boolean;
  /** Workers KV namespace binding. */
  LICENSES?: KVNamespaceLike;
}

export interface ExecutionContextLike {
  waitUntil(promise: Promise<unknown>): void;
}

export type FetchLike = (input: Request | string | URL, init?: RequestInit) => Promise<Response>;
