#!/usr/bin/env node
// Writes crates/licensing/tests/vectors.json: DS1 license-key test vectors for the Rust
// verifier. They are signed with an EPHEMERAL Ed25519 keypair whose private key is discarded;
// only the public key is written. Signing goes through the worker's own code (src/license.ts,
// with the private key imported from base64 PKCS#8 exactly like LICENSE_PRIVATE_KEY), so the
// vectors are byte-for-byte what the service issues.
//
//   node scripts/make-vectors.mjs [output path]

import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { toBase64, toBase64Url, utf8 } from '../src/encoding.ts';
import {
  encodePayload,
  importLicensePrivateKey,
  importLicensePublicKey,
  randomLicenseId,
  signLicense,
  signPayload,
  verifyLicenseKey,
} from '../src/license.ts';

const serviceDir = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const outFile = resolve(process.argv[2] ?? resolve(serviceDir, '..', 'crates', 'licensing', 'tests', 'vectors.json'));

async function ephemeralKeypair() {
  const pair = await crypto.subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify']);
  const pkcs8B64 = toBase64(new Uint8Array(await crypto.subtle.exportKey('pkcs8', pair.privateKey)));
  const publicB64 = toBase64(new Uint8Array(await crypto.subtle.exportKey('raw', pair.publicKey)));
  return { privateKey: await importLicensePrivateKey(pkcs8B64), publicB64 };
}

const signing = await ephemeralKeypair();
const stranger = await ephemeralKeypair();

const validClaims = [
  { id: randomLicenseId(), email: 'ada@example.com', name: 'Ada Lovelace', issuedAt: 1764547200, kind: 'standard' },
  { id: randomLicenseId(), email: 'grace.hopper@example.org', name: '', issuedAt: 1767225600, kind: 'standard' },
  { id: randomLicenseId(), email: 'zoe@example.de', name: 'Zoë Ångström 李小龍 🎬', issuedAt: 1780272000, kind: 'standard' },
];

const valid = [];
for (const c of validClaims) {
  valid.push({
    key: await signLicense(signing.privateKey, c),
    id: c.id,
    email: c.email,
    name: c.name,
    major: 1,
    issued_at: c.issuedAt,
    kind: c.kind,
  });
}

const base = validClaims[0];
const [, , baseSig] = valid[0].key.split('.');
const tamperedPayload = toBase64Url(utf8(encodePayload({ ...base, email: 'eve@example.com' })));
const otherProduct = encodePayload(base).replace('"p":"dollyscope"', '"p":"otherapp"');

const invalid = [
  // Payload edited after signing; the original signature no longer matches.
  { key: `DS1.${tamperedPayload}.${baseSig}`, why: 'tampered payload' },
  // Correctly signed by the right key, but for another product.
  { key: await signPayload(signing.privateKey, otherProduct), why: 'wrong product' },
  // Well-formed key signed by a different private key.
  { key: await signLicense(stranger.privateKey, base), why: 'signature from another key' },
  // Last 10 characters missing: the signature decodes to 57 bytes.
  { key: valid[0].key.slice(0, -10), why: 'truncated' },
  // Correctly signed over "DS2.<payload>", but DS2 is not the v1 prefix.
  { key: await signPayload(signing.privateKey, encodePayload(base), 'DS2'), why: 'bad prefix' },
];

// Self-check with the reference verifier before writing anything.
const publicKey = await importLicensePublicKey(signing.publicB64);
for (const v of valid) {
  const r = await verifyLicenseKey(publicKey, v.key);
  if (!r.ok) throw new Error(`valid vector failed: ${r.reason}`);
}
for (const v of invalid) {
  const r = await verifyLicenseKey(publicKey, v.key);
  if (r.ok) throw new Error(`invalid vector verified: ${v.why}`);
}

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, `${JSON.stringify({ public_key: signing.publicB64, valid, invalid }, null, 2)}\n`);
console.log(`Wrote ${relative(process.cwd(), outFile)} (${valid.length} valid, ${invalid.length} invalid; ephemeral key discarded)`);
