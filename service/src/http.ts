// JSON responses, the error shape, CORS and body parsing.

import type { Config } from './config.ts';

/** Thrown by handlers; rendered as `{ error: { code, message } }`. */
export class HttpError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

const BASE_HEADERS: Record<string, string> = {
  'Content-Type': 'application/json; charset=utf-8',
  'Cache-Control': 'no-store',
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'no-referrer',
};

export function json(body: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(body), { status, headers: { ...BASE_HEADERS, ...headers } });
}

export function errorResponse(status: number, code: string, message: string, headers: Record<string, string> = {}): Response {
  return json({ error: { code, message } }, status, headers);
}

export function isAllowedOrigin(origin: string | null, config: Config): boolean {
  return origin !== null && config.allowedOrigins.has(origin);
}

/** Headers for an allowed origin. Always varies on Origin so caches never mix them up. */
export function corsHeaders(origin: string | null, config: Config): Record<string, string> {
  if (origin === null || !isAllowedOrigin(origin, config)) return { Vary: 'Origin' };
  // Retry-After (on 202 from /api/license) is not CORS-safelisted, so expose it explicitly.
  return { 'Access-Control-Allow-Origin': origin, 'Access-Control-Expose-Headers': 'Retry-After', Vary: 'Origin' };
}

export const PREFLIGHT_HEADERS: Record<string, string> = {
  'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
  'Access-Control-Allow-Headers': 'Content-Type',
  'Access-Control-Max-Age': '86400',
};

export function withHeaders(response: Response, headers: Record<string, string>): Response {
  const out = new Response(response.body, response);
  for (const [k, v] of Object.entries(headers)) out.headers.set(k, v);
  return out;
}

const MAX_JSON_BYTES = 16 * 1024;

/** Reads a small JSON object body (any content type; size-capped). */
export async function readJsonObject(request: Request): Promise<Record<string, unknown>> {
  const declared = Number(request.headers.get('Content-Length') ?? '0');
  if (declared > MAX_JSON_BYTES) throw new HttpError(413, 'payload_too_large', 'Request body is too large.');
  const raw = await request.text();
  if (raw.length > MAX_JSON_BYTES) throw new HttpError(413, 'payload_too_large', 'Request body is too large.');
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new HttpError(400, 'invalid_json', 'Request body must be a JSON object.');
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    throw new HttpError(400, 'invalid_json', 'Request body must be a JSON object.');
  }
  return parsed as Record<string, unknown>;
}
