#!/usr/bin/env node
// Generates an Ed25519 keypair for signing Dollyscope update manifests (`latest.json.sig`).
//
//   node scripts/update-keygen.mjs [--out <file>] [--pub-out <file>] [--force]
//       Private key (base64 PKCS#8 DER) → --out, default .dev-keys/update-private.b64
//       (gitignored, mode 600, never printed).
//       Public key (base64 of the raw 32 bytes) → printed, and written to --pub-out if given
//       (typically keys/update.pub).
//
// Rotating the update signing key requires shipping a transition release signed with the previous
// key so already-installed copies can verify and upgrade to the build embedding the new public key.
// --force is required to overwrite an existing file.

import { createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function usage(exitCode) {
  const header = [];
  for (const line of readFileSync(fileURLToPath(import.meta.url), 'utf8').split('\n').slice(1)) {
    if (!line.startsWith('//')) break;
    header.push(line.replace(/^\/\/ ?/, ''));
  }
  (exitCode ? console.error : console.log)(header.join('\n'));
  process.exit(exitCode);
}

function parseArgs(argv) {
  const opts = { force: false, out: null, pubOut: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--force') opts.force = true;
    else if (arg === '--out' || arg === '--pub-out') {
      const value = argv[++i];
      if (!value) usage(2);
      opts[arg === '--out' ? 'out' : 'pubOut'] = resolve(process.cwd(), value);
    } else if (arg === '-h' || arg === '--help') usage(0);
    else {
      console.error(`Unknown argument: ${arg}\n`);
      usage(2);
    }
  }
  return opts;
}

/** { privateB64: base64 PKCS#8 DER, publicB64: base64 raw 32 bytes } */
export function generateUpdateKeypair() {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const privateB64 = privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64');
  const publicB64 = Buffer.from(publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64');

  const message = Buffer.from('dollyscope update keygen self-check');
  const signature = sign(null, message, privateKey);
  const rawPublic = createPublicKey({
    key: { kty: 'OKP', crv: 'Ed25519', x: Buffer.from(publicB64, 'base64').toString('base64url') },
    format: 'jwk',
  });
  if (Buffer.from(publicB64, 'base64').length !== 32 || !verify(null, message, rawPublic, signature)) {
    throw new Error('keypair self-check failed');
  }
  return { privateB64, publicB64 };
}

function warnIfNotIgnored(file) {
  const rel = relative(repoRoot, file);
  if (rel.startsWith('..')) return;
  const gitignore = existsSync(join(repoRoot, '.gitignore')) ? readFileSync(join(repoRoot, '.gitignore'), 'utf8') : '';
  const ignored = gitignore.split('\n').some((l) => ['.dev-keys/', '/.dev-keys/', '.dev-keys'].includes(l.trim()));
  if (rel.startsWith('.dev-keys') && !ignored) {
    console.warn('WARNING: .dev-keys/ is not in .gitignore. Add it before committing anything.');
  }
}

function writePrivate(file, value) {
  mkdirSync(dirname(file), { recursive: true, mode: 0o700 });
  writeFileSync(file, value, { mode: 0o600 });
  chmodSync(file, 0o600);
  warnIfNotIgnored(file);
}

function writePublic(file, value) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, `${value}\n`);
}

function show(file) {
  const rel = relative(process.cwd(), file);
  return rel.startsWith('..') ? file : rel;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const privFile = opts.out ?? join(repoRoot, '.dev-keys', 'update-private.b64');
  if (existsSync(privFile) && !opts.force) {
    console.error(
      `${show(privFile)} already exists. Refusing to overwrite: replacing the update signing key means ` +
        'existing installs cannot verify manifests signed with the new key. Pass --force or --out <file>.',
    );
    process.exit(1);
  }
  if (opts.pubOut && existsSync(opts.pubOut) && !opts.force) {
    console.error(`${show(opts.pubOut)} already exists. Pass --force to overwrite.`);
    process.exit(1);
  }

  const { privateB64, publicB64 } = generateUpdateKeypair();
  writePrivate(privFile, privateB64);
  if (opts.pubOut) writePublic(opts.pubOut, publicB64);

  console.log('Ed25519 update-signing keypair generated.\n');
  console.log(`UPDATE_SIGNING_KEY (base64 PKCS#8 DER) written to ${show(privFile)} (mode 600). It is not printed.`);
  console.log('  - Store it as the UPDATE_SIGNING_KEY GitHub Actions secret and keep an offline backup.');
  console.log('  - Never commit the private key.\n');
  console.log('Public key (base64 of the raw 32-byte Ed25519 key; commit as keys/update.pub):');
  console.log(`  ${publicB64}`);
  if (opts.pubOut) console.log(`  (also written to ${show(opts.pubOut)})`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
