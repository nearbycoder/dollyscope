// Pluggable storage: Workers KV in production, an in-memory map for tests and the
// local Node server. Values are JSON; listing is by key prefix.

import type { KVNamespaceLike } from './types.ts';

export interface Store {
  get<T>(key: string): Promise<T | null>;
  /** `ttlSeconds` expires the record (KV enforces a 60 s minimum). */
  put(key: string, value: unknown, options?: { ttlSeconds?: number }): Promise<void>;
  delete(key: string): Promise<void>;
  /** Keys starting with `prefix`, sorted. Eventually consistent on KV. */
  list(prefix: string): Promise<string[]>;
}

/** Key layout (all values JSON). */
export const keys = {
  /** PendingCheckout, written by /api/checkout. */
  checkout: (paymentIntentId: string) => `checkout:${paymentIntentId}`,
  /** LicenseRecord: the single source of truth per purchase. */
  license: (paymentIntentId: string) => `license:${paymentIntentId}`,
  /** Email index entry: one key per license, so concurrent writers never lose an entry. */
  emailIndexPrefix: (emailHash: string) => `email:${emailHash}:`,
  emailIndex: (emailHash: string, paymentIntentId: string) => `email:${emailHash}:${paymentIntentId}`,
  /** Refund/cancel that arrived before the license was issued (Stripe does not order events). */
  voided: (paymentIntentId: string) => `void:${paymentIntentId}`,
  rateLimit: (scope: string, subject: string, window: number) => `rl:${scope}:${subject}:${window}`,
};

export const TTL = {
  checkout: 30 * 24 * 3600,
  voided: 180 * 24 * 3600,
};

export interface PendingCheckout {
  piId: string;
  email: string;
  name: string;
  /** Hex SHA-256 of the PaymentIntent client secret. */
  clientSecretHash: string;
  amount: number;
  currency: string;
  /** Unix seconds. */
  createdAt: number;
  mock?: boolean;
}

export type LicenseStatus = 'active' | 'refunded' | 'canceled';

export interface LicenseRecord {
  licenseId: string;
  key: string;
  paymentIntentId: string;
  email: string;
  name: string;
  kind: 'standard' | 'test';
  /** The key's `t` (unix seconds). */
  issuedAt: number;
  /** When this record was first written (unix ms). */
  createdAt: number;
  amount: number | null;
  currency: string | null;
  livemode: boolean;
  /** Hex SHA-256 of the client secret, used to authorize GET /api/license. */
  clientSecretHash: string | null;
  status: LicenseStatus;
  amountRefunded?: number;
  refundedAt?: number;
  canceledAt?: number;
  emailSentAt?: number;
  emailAttempts?: number;
  lastEmailError?: string;
  source: 'webhook' | 'license_fallback';
}

export interface VoidMarker {
  status: Exclude<LicenseStatus, 'active'>;
  at: number;
  eventId: string;
}

export interface EmailIndexEntry {
  licenseId: string;
  paymentIntentId: string;
}

export class MemoryStore implements Store {
  readonly #data = new Map<string, { json: string; expiresAt: number | null }>();
  readonly #now: () => number;

  constructor(now: () => number = Date.now) {
    this.#now = now;
  }

  #live(key: string): string | null {
    const entry = this.#data.get(key);
    if (!entry) return null;
    if (entry.expiresAt !== null && entry.expiresAt <= this.#now()) {
      this.#data.delete(key);
      return null;
    }
    return entry.json;
  }

  async get<T>(key: string): Promise<T | null> {
    const json = this.#live(key);
    return json === null ? null : (JSON.parse(json) as T);
  }

  async put(key: string, value: unknown, options?: { ttlSeconds?: number }): Promise<void> {
    const ttl = options?.ttlSeconds;
    this.#data.set(key, {
      json: JSON.stringify(value),
      expiresAt: ttl ? this.#now() + Math.max(60, ttl) * 1000 : null,
    });
  }

  async delete(key: string): Promise<void> {
    this.#data.delete(key);
  }

  async list(prefix: string): Promise<string[]> {
    return [...this.#data.keys()].filter((k) => k.startsWith(prefix) && this.#live(k) !== null).sort();
  }

  /** Test helper: number of live records. */
  get size(): number {
    return [...this.#data.keys()].filter((k) => this.#live(k) !== null).length;
  }
}

export class KvStore implements Store {
  readonly #kv: KVNamespaceLike;

  constructor(kv: KVNamespaceLike) {
    this.#kv = kv;
  }

  async get<T>(key: string): Promise<T | null> {
    const json = await this.#kv.get(key);
    return json === null ? null : (JSON.parse(json) as T);
  }

  async put(key: string, value: unknown, options?: { ttlSeconds?: number }): Promise<void> {
    const ttl = options?.ttlSeconds;
    await this.#kv.put(key, JSON.stringify(value), ttl ? { expirationTtl: Math.max(60, Math.ceil(ttl)) } : undefined);
  }

  async delete(key: string): Promise<void> {
    await this.#kv.delete(key);
  }

  async list(prefix: string): Promise<string[]> {
    const out: string[] = [];
    let cursor: string | undefined;
    // 1000 keys per page; cap the walk so a pathological prefix cannot run away.
    for (let page = 0; page < 10; page++) {
      const res = await this.#kv.list({ prefix, cursor: cursor ?? null });
      out.push(...res.keys.map((k) => k.name));
      if (res.list_complete || !res.cursor) break;
      cursor = res.cursor;
    }
    return out.sort();
  }
}
