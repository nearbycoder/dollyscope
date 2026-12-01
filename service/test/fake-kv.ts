import type { KVNamespaceLike } from '../src/types.ts';

/** In-memory stand-in for a Workers KV namespace, with KV's rules (TTL ≥ 60 s, 1000-key pages). */
export class FakeKv implements KVNamespaceLike {
  readonly data = new Map<string, { value: string; expiresAt: number | null }>();
  readonly puts: { key: string; options?: { expirationTtl?: number } }[] = [];
  now = 0;
  pageSize = 1000;

  async get(key: string) {
    const e = this.data.get(key);
    if (!e || (e.expiresAt !== null && e.expiresAt <= this.now)) return null;
    return e.value;
  }
  async put(key: string, value: string, options?: { expirationTtl?: number }) {
    if (typeof value !== 'string') throw new TypeError('KV values here must be strings');
    if (options?.expirationTtl !== undefined && options.expirationTtl < 60) throw new Error('expirationTtl must be at least 60');
    this.puts.push({ key, options });
    this.data.set(key, { value, expiresAt: options?.expirationTtl ? this.now + options.expirationTtl * 1000 : null });
  }
  async delete(key: string) {
    this.data.delete(key);
  }
  async list(options: { prefix?: string; cursor?: string | null } = {}) {
    const all = [...this.data.keys()].filter((k) => k.startsWith(options.prefix ?? '')).sort();
    const start = options.cursor ? Number(options.cursor) : 0;
    const keys = all.slice(start, start + this.pageSize).map((name) => ({ name }));
    const done = start + this.pageSize >= all.length;
    return done ? { keys, list_complete: true } : { keys, list_complete: false, cursor: String(start + this.pageSize) };
  }
}
