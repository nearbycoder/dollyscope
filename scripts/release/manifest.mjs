#!/usr/bin/env node
// Writes and signs the update manifest for a release, and the site's download data.
//
//   node scripts/release/manifest.mjs --version 1.0.0-beta.1 --dir <folder with installers>
//        [--repo nearbycoder/dollyscope-site] [--notes "text" | --notes-file CHANGELOG-excerpt.md]
//        [--key <base64 PKCS#8 Ed25519 private key file>] [--site-data site/src/data/release.json]
//
// Outputs in --dir:
//   latest.json      the manifest the app reads (see crates/licensing/src/update.rs)
//   latest.json.sig  base64 Ed25519 signature over latest.json's exact bytes
// and, with --site-data, the same JSON for the site's download page.
//
// The signing key: --key, else $UPDATE_SIGNING_KEY (the base64 text itself), else the development
// key in .dev-keys/update-test.private.b64. The script refuses to sign with a key whose public half
// isn't one of the keys in keys/ (so a release can't be signed with a key no app trusts).

import { createHash, createPrivateKey, createPublicKey, sign, verify } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');

function args() {
  const out = { repo: 'nearbycoder/dollyscope-site', notes: '' };
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    const v = () => {
      const x = argv[++i];
      if (x === undefined) throw new Error(`${k} needs a value`);
      return x;
    };
    if (k === '--version') out.version = v();
    else if (k === '--dir') out.dir = resolve(v());
    else if (k === '--repo') out.repo = v();
    else if (k === '--notes') out.notes = v();
    else if (k === '--notes-file') out.notes = readFileSync(v(), 'utf8').trim();
    else if (k === '--key') out.key = v();
    else if (k === '--site-data') out.siteData = resolve(v());
    else if (k === '--date') out.date = v();
    else throw new Error(`unknown argument ${k}`);
  }
  if (!out.version || !out.dir) throw new Error('--version and --dir are required');
  return out;
}

function privateKey(opts) {
  let b64;
  if (opts.key) b64 = readFileSync(opts.key, 'utf8');
  else if (process.env.UPDATE_SIGNING_KEY) b64 = process.env.UPDATE_SIGNING_KEY;
  else b64 = readFileSync(join(root, '.dev-keys/update-test.private.b64'), 'utf8');
  return createPrivateKey({ key: Buffer.from(b64.trim(), 'base64'), format: 'der', type: 'pkcs8' });
}

function rawPublic(key) {
  return Buffer.from(createPublicKey(key).export({ format: 'jwk' }).x, 'base64url').toString('base64');
}

// Platform key -> file name pattern (see UpdateManifest::asset_for_this_platform).
const PATTERNS = {
  macos: (v) => new RegExp(`^Dollyscope-${esc(v)}-macos-(universal|arm64|x86_64)\\.dmg$`),
  windows: (v) => new RegExp(`^Dollyscope-${esc(v)}-windows-x64-setup\\.exe$`),
  windows_zip: (v) => new RegExp(`^Dollyscope-${esc(v)}-windows-x64-portable\\.zip$`),
  linux_appimage: (v) => new RegExp(`^Dollyscope-${esc(v)}-x86_64\\.AppImage$`),
  linux_deb: (v) => new RegExp(`^dollyscope_${esc(v)}_amd64\\.deb$`),
};
function esc(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function main() {
  const opts = args();
  const files = readdirSync(opts.dir);
  const tag = `v${opts.version}`;
  const assets = {};
  for (const [platform, pattern] of Object.entries(PATTERNS)) {
    const re = pattern(opts.version);
    const name = files.filter((f) => re.test(f)).sort((a, b) => (a.includes('universal') ? -1 : b.includes('universal') ? 1 : 0))[0];
    if (!name) {
      console.warn(`warning: no ${platform} package in ${opts.dir}`);
      continue;
    }
    const bytes = readFileSync(join(opts.dir, name));
    assets[platform] = {
      name,
      url: `https://github.com/${opts.repo}/releases/download/${tag}/${name}`,
      sha256: createHash('sha256').update(bytes).digest('hex'),
      size: statSync(join(opts.dir, name)).size,
    };
  }
  if (Object.keys(assets).length === 0) throw new Error('no packages found');

  const manifest = {
    product: 'dollyscope',
    version: opts.version,
    date: opts.date ?? new Date().toISOString().slice(0, 10),
    notes: opts.notes,
    assets,
  };
  const json = Buffer.from(JSON.stringify(manifest, null, 2) + '\n');

  const key = privateKey(opts);
  const pub = rawPublic(key);
  const trusted = readdirSync(join(root, 'keys'))
    .filter((f) => f.startsWith('update') && f.endsWith('.pub'))
    .map((f) => readFileSync(join(root, 'keys', f), 'utf8').trim());
  if (!trusted.includes(pub)) throw new Error(`the signing key's public half (${pub}) isn't in keys/update*.pub`);

  const signature = sign(null, json, key);
  if (!verify(null, json, createPublicKey(key), signature)) throw new Error('signature self-check failed');
  writeFileSync(join(opts.dir, 'latest.json'), json);
  writeFileSync(join(opts.dir, 'latest.json.sig'), signature.toString('base64') + '\n');
  console.log(`latest.json for ${opts.version}: ${Object.keys(assets).join(', ')} (signed by ${pub})`);

  if (opts.siteData) {
    writeFileSync(opts.siteData, json);
    console.log(`site download data -> ${opts.siteData}`);
  }
}

try {
  main();
} catch (e) {
  console.error(`error: ${e.message}`);
  process.exit(1);
}
