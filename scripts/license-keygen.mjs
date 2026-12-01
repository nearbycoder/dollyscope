#!/usr/bin/env node
// Generates the Ed25519 keypair that signs Dollyscope license keys (format DS1, see PAYMENTS.md).
//
//   node scripts/license-keygen.mjs [--out <file>] [--pub-out <file>] [--force]
//       Production keypair. Private key (base64 PKCS#8 DER) → --out, default
//       .dev-keys/license-private.b64 (gitignored, mode 600, never printed).
//       Public key (base64 of the raw 32 bytes) → printed, and written to --pub-out if given.
//
//   node scripts/license-keygen.mjs --dev [--force]
//       Development keypair: private → .dev-keys/license-test.private.b64,
//       public → keys/license-test.pub (committed). No-op when both already exist.
//
// Rotating a keypair means keys signed with the old private key stop verifying in app
// builds that embed only the new public key. --force is required to overwrite.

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
  const opts = { dev: false, force: false, out: null, pubOut: null };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--dev') opts.dev = true;
    else if (arg === '--force') opts.force = true;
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
  if (opts.dev && (opts.out || opts.pubOut)) {
    console.error('--dev always writes .dev-keys/license-test.private.b64 and keys/license-test.pub; drop --out/--pub-out.');
    process.exit(2);
  }
  return opts;
}

/** { privateB64: base64 PKCS#8 DER, publicB64: base64 raw 32 bytes } */
export function generateLicenseKeypair() {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const privateB64 = privateKey.export({ format: 'der', type: 'pkcs8' }).toString('base64');
  const publicB64 = Buffer.from(publicKey.export({ format: 'jwk' }).x, 'base64url').toString('base64');

  // Self-check: the raw public key, re-imported, verifies a signature from the private key.
  const message = Buffer.from('dollyscope keygen self-check');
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
  // No trailing newline: the file can be piped straight into a secret store.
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

  if (opts.dev) {
    const privFile = join(repoRoot, '.dev-keys', 'license-test.private.b64');
    const pubFile = join(repoRoot, 'keys', 'license-test.pub');
    const havePriv = existsSync(privFile);
    const havePub = existsSync(pubFile);
    if (havePriv && havePub && !opts.force) {
      console.log(`Dev keypair already exists (use --force to replace it):`);
      console.log(`  private: ${show(privFile)}`);
      console.log(`  public:  ${show(pubFile)} = ${readFileSync(pubFile, 'utf8').trim()}`);
      return;
    }
    if ((havePriv || havePub) && !opts.force) {
      console.error(
        `Only one half of the dev keypair exists (${havePriv ? show(privFile) : show(pubFile)}).\n` +
          'Re-run with --dev --force to generate a fresh pair; this changes keys/license-test.pub, so commit it.',
      );
      process.exit(1);
    }
    const { privateB64, publicB64 } = generateLicenseKeypair();
    writePrivate(privFile, privateB64);
    writePublic(pubFile, publicB64);
    console.log('Dev license keypair written.');
    console.log(`  private (base64 PKCS#8, gitignored): ${show(privFile)}`);
    console.log(`  public  (base64 raw 32 bytes, commit it): ${show(pubFile)}`);
    console.log(`  public key: ${publicB64}`);
    console.log('The local service (service/scripts/serve-local.mjs) signs with the private half automatically.');
    return;
  }

  const privFile = opts.out ?? join(repoRoot, '.dev-keys', 'license-private.b64');
  if (existsSync(privFile) && !opts.force) {
    console.error(
      `${show(privFile)} already exists. Refusing to overwrite: replacing the signing key invalidates ` +
        'every license key already issued with it. Pass --force if you really mean to rotate, or --out <file>.',
    );
    process.exit(1);
  }
  if (opts.pubOut && existsSync(opts.pubOut) && !opts.force) {
    console.error(`${show(opts.pubOut)} already exists. Pass --force to overwrite.`);
    process.exit(1);
  }

  const { privateB64, publicB64 } = generateLicenseKeypair();
  writePrivate(privFile, privateB64);
  if (opts.pubOut) writePublic(opts.pubOut, publicB64);

  console.log('Ed25519 license keypair generated.\n');
  console.log(`LICENSE_PRIVATE_KEY (base64 PKCS#8 DER) written to ${show(privFile)} (mode 600). It is not printed.`);
  console.log('  - Store it ONLY in your host\'s secret store, for example:');
  console.log(`      cd service && npx wrangler secret put LICENSE_PRIVATE_KEY < ${relative(join(repoRoot, 'service'), privFile)}`);
  console.log('  - Keep an offline backup (password manager or encrypted drive), then delete the local file.');
  console.log('  - Never commit it.\n');
  console.log('Public key (base64 of the raw 32-byte Ed25519 key). Set it as the DOLLYSCOPE_LICENSE_PUBKEY CI variable for app builds:');
  console.log(`  ${publicB64}`);
  if (opts.pubOut) console.log(`  (also written to ${show(opts.pubOut)})`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
