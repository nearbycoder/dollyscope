// License key format v1. The desktop app verifies these offline (crates/licensing),
// so any change here is a breaking change for every shipped build.
//
//   payload = UTF-8 JSON, fields in exactly this order, no whitespace:
//             {"v":1,"p":"dollyscope","id":"lic_…","e":"<email>","n":"<name>","m":1,"t":<unix s>,"k":"standard"|"test"}
//   signed  = "DS1." + b64u(payload)
//   sig     = Ed25519(private key, ASCII bytes of signed)        (64 bytes)
//   key     = signed + "." + b64u(sig)
//
// b64u = base64url without padding (RFC 4648 §5). The private key is base64 of the
// PKCS#8 DER; the app embeds base64 of the raw 32-byte public key.

import { fromBase64, fromBase64Url, fromUtf8, toBase64Url, toHex, utf8 } from './encoding.ts';
import { randomHex } from './crypto.ts';

export const LICENSE_PREFIX = 'DS1';
export const LICENSE_PRODUCT = 'dollyscope';
export const LICENSE_VERSION = 1;
export const LICENSE_MAJOR = 1;
export const LICENSE_KINDS = ['standard', 'test'] as const;
export type LicenseKind = (typeof LICENSE_KINDS)[number];

/** `lic_` + 20 lowercase base32/hex characters. */
export const LICENSE_ID_PATTERN = /^lic_[0-9a-z]{20}$/;

export interface LicenseClaims {
  id: string;
  /** Trimmed and lowercased. */
  email: string;
  /** May be empty. */
  name: string;
  /** Unix seconds (integer). */
  issuedAt: number;
  kind: LicenseKind;
}

/** The decoded payload, with the field names used inside the key. */
export interface LicensePayload {
  v: number;
  p: string;
  id: string;
  e: string;
  n: string;
  m: number;
  t: number;
  k: string;
}

export function normalizeEmail(email: string): string {
  return email.trim().toLowerCase();
}

/** The exact payload JSON. Field order is part of the format, so keep the object literal as is. */
export function encodePayload(claims: LicenseClaims): string {
  return JSON.stringify({
    v: LICENSE_VERSION,
    p: LICENSE_PRODUCT,
    id: claims.id,
    e: claims.email,
    n: claims.name,
    m: LICENSE_MAJOR,
    t: claims.issuedAt,
    k: claims.kind,
  });
}

export function assertValidClaims(claims: LicenseClaims): void {
  if (!LICENSE_ID_PATTERN.test(claims.id)) throw new Error(`invalid license id: ${claims.id}`);
  if (!claims.email || claims.email !== normalizeEmail(claims.email)) {
    throw new Error('license email must be non-empty, trimmed and lowercased');
  }
  if (typeof claims.name !== 'string') throw new Error('license name must be a string');
  // Lone surrogates would serialize as \udXXX escapes that strict JSON parsers (serde_json) reject.
  if (!claims.email.isWellFormed() || !claims.name.isWellFormed()) {
    throw new Error('license email/name must be well-formed Unicode');
  }
  if (!Number.isSafeInteger(claims.issuedAt) || claims.issuedAt < 0) {
    throw new Error('license issuedAt must be a non-negative integer (unix seconds)');
  }
  if (!LICENSE_KINDS.includes(claims.kind)) throw new Error(`invalid license kind: ${String(claims.kind)}`);
}

/** Accepts base64 of the PKCS#8 DER; a PEM "PRIVATE KEY" block is tolerated too. */
export function decodePrivateKeyMaterial(value: string): Uint8Array<ArrayBuffer> {
  return fromBase64(value.replace(/-----(BEGIN|END) PRIVATE KEY-----/g, ''));
}

export async function importLicensePrivateKey(value: string): Promise<CryptoKey> {
  return crypto.subtle.importKey('pkcs8', decodePrivateKeyMaterial(value), { name: 'Ed25519' }, false, ['sign']);
}

/** `value` = base64 (standard) of the raw 32-byte Ed25519 public key. */
export async function importLicensePublicKey(value: string): Promise<CryptoKey> {
  const raw = fromBase64(value);
  if (raw.length !== 32) throw new Error('license public key must be 32 raw bytes');
  return crypto.subtle.importKey('raw', raw, { name: 'Ed25519' }, true, ['verify']);
}

/**
 * Low-level signer: wraps any payload string. The worker only ever calls it through
 * `signLicense`; the test-vector generator also uses it to build invalid keys.
 */
export async function signPayload(privateKey: CryptoKey, payloadJson: string, prefix: string = LICENSE_PREFIX): Promise<string> {
  const signed = `${prefix}.${toBase64Url(utf8(payloadJson))}`;
  const signature = await crypto.subtle.sign({ name: 'Ed25519' }, privateKey, utf8(signed));
  return `${signed}.${toBase64Url(new Uint8Array(signature))}`;
}

export async function signLicense(privateKey: CryptoKey, claims: LicenseClaims): Promise<string> {
  assertValidClaims(claims);
  return signPayload(privateKey, encodePayload(claims));
}

export interface LicenseSigner {
  sign(claims: LicenseClaims): Promise<string>;
  /**
   * License id for a purchase: `lic_` + 20 hex chars of HMAC-SHA256 keyed with the signing
   * key, over the payment id. Unguessable like a random id, but stable, so every issuance
   * path for one purchase (webhook, success-page fallback, redelivery, another edge
   * location) produces the same id. Ed25519 signatures are deterministic too, so the
   * whole key comes out byte-identical.
   */
  licenseIdFor(paymentId: string): Promise<string>;
}

export async function createLicenseSigner(privateKeyValue: string): Promise<LicenseSigner> {
  const der = decodePrivateKeyMaterial(privateKeyValue);
  const privateKey = await crypto.subtle.importKey('pkcs8', der, { name: 'Ed25519' }, false, ['sign']);
  const idKey = await crypto.subtle.importKey('raw', der, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  return {
    sign: (claims) => signLicense(privateKey, claims),
    async licenseIdFor(paymentId) {
      const mac = await crypto.subtle.sign('HMAC', idKey, utf8(`dollyscope/license-id/v1:${paymentId}`));
      return `lic_${toHex(new Uint8Array(mac).subarray(0, 10))}`;
    },
  };
}

export function randomLicenseId(): string {
  return `lic_${randomHex(10)}`;
}

export function deepLinkFor(key: string): string {
  return `dollyscope://activate?key=${encodeURIComponent(key)}`;
}

export type VerifyResult =
  | { ok: true; payload: LicensePayload; claims: LicenseClaims }
  | { ok: false; reason: string };

/**
 * Reference verifier (what the Rust app does): structure, prefix, strict base64url,
 * Ed25519 signature over the signed part, then the payload fields.
 */
export async function verifyLicenseKey(publicKey: CryptoKey, key: string): Promise<VerifyResult> {
  const fail = (reason: string): VerifyResult => ({ ok: false, reason });
  const parts = key.split('.');
  if (parts.length !== 3) return fail('expected three dot-separated parts');
  const [prefix, payloadPart, signaturePart] = parts as [string, string, string];
  if (prefix !== LICENSE_PREFIX) return fail('bad prefix');

  let payloadBytes: Uint8Array<ArrayBuffer>;
  let signature: Uint8Array<ArrayBuffer>;
  try {
    payloadBytes = fromBase64Url(payloadPart);
    signature = fromBase64Url(signaturePart);
  } catch {
    return fail('invalid base64url');
  }
  if (signature.length !== 64) return fail('signature must be 64 bytes');
  const valid = await crypto.subtle.verify({ name: 'Ed25519' }, publicKey, signature, utf8(`${prefix}.${payloadPart}`));
  if (!valid) return fail('bad signature');

  let parsed: unknown;
  try {
    parsed = JSON.parse(fromUtf8(payloadBytes));
  } catch {
    return fail('payload is not UTF-8 JSON');
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return fail('payload is not an object');
  const p = parsed as Record<string, unknown>;
  if (p.v !== LICENSE_VERSION) return fail('unsupported version');
  if (p.p !== LICENSE_PRODUCT) return fail('wrong product');
  if (typeof p.id !== 'string' || !LICENSE_ID_PATTERN.test(p.id)) return fail('bad license id');
  if (typeof p.e !== 'string' || p.e === '') return fail('bad email');
  if (typeof p.n !== 'string') return fail('bad name');
  if (typeof p.m !== 'number' || !Number.isSafeInteger(p.m)) return fail('bad major');
  if (typeof p.t !== 'number' || !Number.isSafeInteger(p.t)) return fail('bad issued-at');
  if (typeof p.k !== 'string' || !(LICENSE_KINDS as readonly string[]).includes(p.k)) return fail('bad kind');
  const payload: LicensePayload = { v: p.v, p: p.p, id: p.id, e: p.e, n: p.n, m: p.m, t: p.t, k: p.k };
  return {
    ok: true,
    payload,
    claims: { id: p.id, email: p.e, name: p.n, issuedAt: p.t, kind: p.k as LicenseKind },
  };
}
