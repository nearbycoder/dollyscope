import { createPrivateKey, createPublicKey, sign as nodeSign } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

import { fromBase64Url, toBase64Url } from '../src/encoding.ts';
import {
  createLicenseSigner,
  deepLinkFor,
  encodePayload,
  importLicensePrivateKey,
  importLicensePublicKey,
  LICENSE_ID_PATTERN,
  signLicense,
  verifyLicenseKey,
  type LicenseClaims,
} from '../src/license.ts';
import { KEYS, makeKeypair, publicKeyFromRaw, verifyKeyWithNode } from './helpers.ts';

const repoRoot = fileURLToPath(new URL('../../', import.meta.url));

const claims: LicenseClaims = {
  id: 'lic_0123456789abcdef0123',
  email: 'ada@example.com',
  name: 'Ada Lovelace',
  issuedAt: 1764547200,
  kind: 'standard',
};

describe('license key format v1', () => {
  it('payload is exactly the specified JSON (field order, no whitespace)', () => {
    expect(encodePayload(claims)).toBe(
      '{"v":1,"p":"dollyscope","id":"lic_0123456789abcdef0123","e":"ada@example.com","n":"Ada Lovelace","m":1,"t":1764547200,"k":"standard"}',
    );
    expect(encodePayload({ ...claims, name: '', kind: 'test' })).toBe(
      '{"v":1,"p":"dollyscope","id":"lic_0123456789abcdef0123","e":"ada@example.com","n":"","m":1,"t":1764547200,"k":"test"}',
    );
    // Non-ASCII stays raw UTF-8 (not \u-escaped), quotes/backslashes are JSON-escaped.
    expect(encodePayload({ ...claims, name: 'Zoë "Z" \\ 李' })).toContain('"n":"Zoë \\"Z\\" \\\\ 李"');
  });

  it('key = "DS1." + b64u(payload) + "." + b64u(Ed25519(ASCII of the signed part)), verified with node:crypto', async () => {
    const privateKey = await importLicensePrivateKey(KEYS.privateB64);
    const key = await signLicense(privateKey, claims);
    expect(key).toMatch(/^DS1\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]{86}$/); // 64-byte signature → 86 chars unpadded
    expect(key).not.toContain('=');
    const decoded = verifyKeyWithNode(key, KEYS.publicKey);
    expect(decoded.payloadJson).toBe(encodePayload(claims));
    expect(Object.keys(decoded.payload)).toEqual(['v', 'p', 'id', 'e', 'n', 'm', 't', 'k']);
    expect(decoded.payload).toEqual({ v: 1, p: 'dollyscope', id: claims.id, e: claims.email, n: claims.name, m: 1, t: 1764547200, k: 'standard' });
    for (const [field, type] of Object.entries({ v: 'number', p: 'string', id: 'string', e: 'string', n: 'string', m: 'number', t: 'number', k: 'string' })) {
      expect(typeof decoded.payload[field], field).toBe(type);
    }
    expect(Number.isInteger(decoded.payload.t)).toBe(true);

    // Ed25519 is deterministic: node:crypto signing the same bytes gives the same signature.
    const nodeSig = nodeSign(null, Buffer.from(decoded.signed, 'ascii'), createPrivateKey({ key: Buffer.from(KEYS.privateB64, 'base64'), format: 'der', type: 'pkcs8' }));
    expect(Buffer.compare(nodeSig, decoded.signature)).toBe(0);
  });

  it('round-trips through the reference verifier and the raw 32-byte public key format', async () => {
    const privateKey = await importLicensePrivateKey(KEYS.privateB64);
    const unicode = { ...claims, name: 'Zoë Ångström 李小龍 🎬' };
    const key = await signLicense(privateKey, unicode);
    const publicKey = await importLicensePublicKey(KEYS.publicB64);
    const result = await verifyLicenseKey(publicKey, key);
    expect(result).toMatchObject({ ok: true, claims: unicode });
    verifyKeyWithNode(key, publicKeyFromRaw(KEYS.publicB64));
    expect(Buffer.from(KEYS.publicB64, 'base64')).toHaveLength(32);
  });

  it('the reference verifier rejects tampering, other keys, other products and bad encodings', async () => {
    const privateKey = await importLicensePrivateKey(KEYS.privateB64);
    const publicKey = await importLicensePublicKey(KEYS.publicB64);
    const key = await signLicense(privateKey, claims);
    const [, payload, sig] = key.split('.') as [string, string, string];
    const reason = async (k: string) => {
      const r = await verifyLicenseKey(publicKey, k);
      return r.ok ? 'ok' : r.reason;
    };
    const tampered = toBase64Url(new TextEncoder().encode(encodePayload({ ...claims, email: 'eve@example.com' })));
    expect(await reason(`DS1.${tampered}.${sig}`)).toBe('bad signature');
    const other = makeKeypair();
    expect(await reason(await signLicense(await importLicensePrivateKey(other.privateB64), claims))).toBe('bad signature');
    expect(await reason(`DS2.${payload}.${sig}`)).toBe('bad prefix');
    expect(['invalid base64url', 'signature must be 64 bytes']).toContain(await reason(key.slice(0, -4)));
    expect(await reason(`${key}=`)).toBe('invalid base64url');
    expect(await reason(`${key}.x`)).toBe('expected three dot-separated parts');
  });

  it('refuses claims that would not round-trip', async () => {
    const privateKey = await importLicensePrivateKey(KEYS.privateB64);
    await expect(signLicense(privateKey, { ...claims, id: 'lic_short' })).rejects.toThrow(/license id/);
    await expect(signLicense(privateKey, { ...claims, email: 'Ada@Example.com' })).rejects.toThrow(/lowercased/);
    await expect(signLicense(privateKey, { ...claims, issuedAt: 1.5 })).rejects.toThrow(/integer/);
    await expect(signLicense(privateKey, { ...claims, name: 'bad \ud800 surrogate' })).rejects.toThrow(/well-formed/);
    await expect(signLicense(privateKey, { ...claims, kind: 'gold' as 'test' })).rejects.toThrow(/kind/);
  });

  it('license ids are lic_ + 20 hex chars, stable per payment and unguessable without the key', async () => {
    const signer = await createLicenseSigner(KEYS.privateB64);
    const a = await signer.licenseIdFor('pi_123');
    expect(a).toMatch(LICENSE_ID_PATTERN);
    expect(a).toMatch(/^lic_[0-9a-f]{20}$/);
    expect(await signer.licenseIdFor('pi_123')).toBe(a);
    expect(await signer.licenseIdFor('pi_124')).not.toBe(a);
    const other = await createLicenseSigner(makeKeypair().privateB64);
    expect(await other.licenseIdFor('pi_123')).not.toBe(a);
  });

  it('accepts LICENSE_PRIVATE_KEY as PEM too', async () => {
    const pem = createPrivateKey({ key: Buffer.from(KEYS.privateB64, 'base64'), format: 'der', type: 'pkcs8' }).export({ format: 'pem', type: 'pkcs8' }).toString();
    const key = await signLicense(await importLicensePrivateKey(pem), claims);
    verifyKeyWithNode(key, KEYS.publicKey);
  });

  it('deep link is dollyscope://activate?key=<encodeURIComponent(key)>', async () => {
    const key = await signLicense(await importLicensePrivateKey(KEYS.privateB64), claims);
    expect(deepLinkFor(key)).toBe(`dollyscope://activate?key=${encodeURIComponent(key)}`);
    expect(deepLinkFor('a+b/c=')).toBe('dollyscope://activate?key=a%2Bb%2Fc%3D');
  });

  it('base64url is unpadded and strict', () => {
    expect(toBase64Url(new Uint8Array([0xfb, 0xff]))).toBe('-_8');
    expect([...fromBase64Url('-_8')]).toEqual([0xfb, 0xff]);
    expect(() => fromBase64Url('-_8=')).toThrow();
    expect(() => fromBase64Url('-_9')).toThrow(/non-canonical/);
    expect(() => fromBase64Url('abcde')).toThrow();
  });
});

describe('crates/licensing/tests/vectors.json', () => {
  const file = join(repoRoot, 'crates', 'licensing', 'tests', 'vectors.json');
  const vectors = JSON.parse(readFileSync(file, 'utf8')) as {
    public_key: string;
    valid: { key: string; id: string; email: string; name: string; major: number; issued_at: number; kind: string }[];
    invalid: { key: string; why: string }[];
  };
  const publicKey = publicKeyFromRaw(vectors.public_key);

  it('has the documented shape', () => {
    expect(Object.keys(vectors)).toEqual(['public_key', 'valid', 'invalid']);
    expect(Buffer.from(vectors.public_key, 'base64')).toHaveLength(32);
    expect(vectors.valid).toHaveLength(3);
    expect(vectors.valid.some((v) => v.name === '')).toBe(true);
    expect(vectors.valid.some((v) => /[^\x00-\x7f]/.test(v.name))).toBe(true);
    expect(vectors.invalid.map((v) => v.why)).toEqual([
      'tampered payload',
      'wrong product',
      'signature from another key',
      'truncated',
      'bad prefix',
    ]);
  });

  it('every valid vector verifies (node:crypto) and decodes to its listed fields', () => {
    for (const v of vectors.valid) {
      expect(Object.keys(v)).toEqual(['key', 'id', 'email', 'name', 'major', 'issued_at', 'kind']);
      const { payload } = verifyKeyWithNode(v.key, publicKey);
      expect(payload).toEqual({ v: 1, p: 'dollyscope', id: v.id, e: v.email, n: v.name, m: v.major, t: v.issued_at, k: v.kind });
    }
  });

  it('every invalid vector is rejected by the reference verifier', async () => {
    const pk = await importLicensePublicKey(vectors.public_key);
    for (const v of vectors.invalid) {
      const result = await verifyLicenseKey(pk, v.key);
      expect(result.ok, v.why).toBe(false);
    }
  });
});

describe('dev keypair (scripts/license-keygen.mjs --dev)', () => {
  const pubFile = join(repoRoot, 'keys', 'license-test.pub');
  const privFile = join(repoRoot, '.dev-keys', 'license-test.private.b64');

  it('keys/license-test.pub is base64 of a raw 32-byte Ed25519 key', () => {
    expect(Buffer.from(readFileSync(pubFile, 'utf8').trim(), 'base64')).toHaveLength(32);
  });

  it.skipIf(!existsSync(privFile))('the gitignored private half matches keys/license-test.pub', async () => {
    const priv = readFileSync(privFile, 'utf8').trim();
    const derived = createPublicKey(createPrivateKey({ key: Buffer.from(priv, 'base64'), format: 'der', type: 'pkcs8' }));
    const raw = Buffer.from(derived.export({ format: 'jwk' }).x!, 'base64url').toString('base64');
    expect(raw).toBe(readFileSync(pubFile, 'utf8').trim());
    const key = await signLicense(await importLicensePrivateKey(priv), claims);
    verifyKeyWithNode(key, publicKeyFromRaw(raw));
  });
});
