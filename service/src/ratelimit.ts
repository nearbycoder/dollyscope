// Fixed-window counters in the store. KV has no atomic increment, so limits are
// approximate under concurrency, which is fine for abuse throttling.

import { keys, type Store } from './store.ts';

/** Consumes one unit; false when `limit` is already used up in the current window. */
export async function takeRateLimit(
  store: Store,
  scope: string,
  subject: string,
  limit: number,
  windowSeconds: number,
  nowMs: number,
): Promise<boolean> {
  const window = Math.floor(nowMs / 1000 / windowSeconds);
  const key = keys.rateLimit(scope, subject, window);
  const used = (await store.get<number>(key)) ?? 0;
  if (used >= limit) return false;
  await store.put(key, used + 1, { ttlSeconds: windowSeconds + 60 });
  return true;
}

/** Best-effort client IP: Cloudflare's header first, then common proxy headers. */
export function clientIp(request: Request): string {
  return (
    request.headers.get('CF-Connecting-IP') ??
    request.headers.get('X-Real-IP') ??
    request.headers.get('X-Forwarded-For')?.split(',')[0]?.trim() ??
    'unknown'
  );
}
