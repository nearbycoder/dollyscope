// Stripe webhook signatures, verified the way Stripe's own libraries do:
//   Stripe-Signature: t=<unix seconds>,v1=<hex HMAC>,v1=<hex HMAC>,v0=...
//   v1 = hex(HMAC-SHA256(key = endpoint secret "whsec_…", message = "<t>.<raw body>"))
// Any matching v1 is accepted (Stripe sends several while a secret is being rolled),
// comparisons are constant-time, and timestamps more than 300 s away from now are refused.

import { hmacSha256, timingSafeEqual } from './crypto.ts';
import { concatBytes, fromHex, toHex, utf8 } from './encoding.ts';

export const SIGNATURE_TOLERANCE_SECONDS = 300;

export type SignatureFailure = 'missing_header' | 'malformed_header' | 'no_matching_signature' | 'timestamp_out_of_tolerance';

export type SignatureCheck =
  | { ok: true; timestamp: number }
  | { ok: false; reason: SignatureFailure; message: string };

export interface ParsedSignatureHeader {
  timestamp: number;
  signatures: string[];
}

/** null when there is no usable `t=` (exactly one, digits only) or no `v1=` entry. */
export function parseSignatureHeader(header: string): ParsedSignatureHeader | null {
  let timestamp: number | null = null;
  const signatures: string[] = [];
  for (const item of header.split(',')) {
    const eq = item.indexOf('=');
    if (eq <= 0) continue;
    const key = item.slice(0, eq).trim();
    const value = item.slice(eq + 1).trim();
    if (key === 't') {
      if (timestamp !== null || !/^\d{1,12}$/.test(value)) return null;
      timestamp = Number(value);
    } else if (key === 'v1') {
      signatures.push(value);
    }
  }
  if (timestamp === null || signatures.length === 0) return null;
  return { timestamp, signatures };
}

export async function computeStripeSignature(secret: string, timestamp: number, payload: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
  return hmacSha256(utf8(secret), concatBytes(utf8(`${timestamp}.`), payload));
}

export async function verifyStripeSignature(options: {
  payload: Uint8Array;
  header: string | null;
  secret: string;
  nowSeconds: number;
  toleranceSeconds?: number;
}): Promise<SignatureCheck> {
  const { payload, header, secret, nowSeconds, toleranceSeconds = SIGNATURE_TOLERANCE_SECONDS } = options;
  if (!header) return { ok: false, reason: 'missing_header', message: 'Missing Stripe-Signature header.' };
  const parsed = parseSignatureHeader(header);
  if (!parsed) {
    return { ok: false, reason: 'malformed_header', message: 'Stripe-Signature header has no valid timestamp or v1 signature.' };
  }
  const expected = await computeStripeSignature(secret, parsed.timestamp, payload);
  let matched = false;
  for (const candidate of parsed.signatures) {
    const bytes = fromHex(candidate);
    // No early exit: every candidate is compared.
    if (bytes !== null && timingSafeEqual(bytes, expected)) matched = true;
  }
  if (!matched) {
    return { ok: false, reason: 'no_matching_signature', message: 'No v1 signature matches the payload.' };
  }
  if (Math.abs(nowSeconds - parsed.timestamp) > toleranceSeconds) {
    return { ok: false, reason: 'timestamp_out_of_tolerance', message: 'Signature timestamp is outside the 300 s tolerance.' };
  }
  return { ok: true, timestamp: parsed.timestamp };
}

/** Builds a Stripe-Signature header value exactly as Stripe does (used by mock mode and tests). */
export async function signStripePayload(secret: string, payload: string | Uint8Array, timestamp: number): Promise<string> {
  const bytes = typeof payload === 'string' ? utf8(payload) : payload;
  return `t=${timestamp},v1=${toHex(await computeStripeSignature(secret, timestamp, bytes))}`;
}
