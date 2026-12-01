import { describe, expect, it } from 'vitest';

import { KvStore, MemoryStore } from '../src/store.ts';
import { FakeKv } from './fake-kv.ts';

describe('KvStore', () => {
  it('stores JSON, applies TTLs with KV’s 60 s minimum, and lists across pages', async () => {
    const kv = new FakeKv();
    kv.pageSize = 2;
    const store = new KvStore(kv);
    await store.put('a:1', { n: 1 });
    await store.put('a:2', { n: 2 }, { ttlSeconds: 10 });
    await store.put('a:3', 3, { ttlSeconds: 3600.4 });
    await store.put('b:1', 'x');
    expect(kv.puts.map((p) => p.options)).toEqual([undefined, { expirationTtl: 60 }, { expirationTtl: 3601 }, undefined]);
    expect(await store.get('a:1')).toEqual({ n: 1 });
    expect(await store.get('missing')).toBeNull();
    expect(await store.list('a:')).toEqual(['a:1', 'a:2', 'a:3']);
    await store.delete('a:1');
    expect(await store.get('a:1')).toBeNull();
  });
});

describe('MemoryStore', () => {
  it('expires records and copies values (no shared references)', async () => {
    let now = 0;
    const store = new MemoryStore(() => now);
    const value = { nested: { n: 1 } };
    await store.put('k', value, { ttlSeconds: 120 });
    value.nested.n = 2;
    expect(await store.get('k')).toEqual({ nested: { n: 1 } });
    now = 119_000;
    expect(await store.list('')).toEqual(['k']);
    now = 120_000;
    expect(await store.get('k')).toBeNull();
    expect(await store.list('')).toEqual([]);
  });
});
