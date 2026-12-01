#!/usr/bin/env node
// Downloads the pinned stripe-mock release (MIT, https://github.com/stripe/stripe-mock)
// into service/.tools/ (gitignored) and verifies its SHA-256 against the values pinned
// below. The test suite runs it on 127.0.0.1:4112.
//
//   node scripts/fetch-stripe-mock.mjs          # no-op when already installed
//   STRIPE_MOCK_BIN=/path/to/stripe-mock ...    # use an existing binary instead
//
// To upgrade: bump STRIPE_MOCK_VERSION and copy the new hashes from the release's
// stripe-mock_<version>_checksums.txt.

import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

export const STRIPE_MOCK_VERSION = '0.206.0';

/** SHA-256 of each release archive, from stripe-mock_0.206.0_checksums.txt. */
const SHA256 = {
  darwin_amd64: 'bfe2cd0d5da86fb822f3d188d091d8af4c6074ce21b40a89eb08995ef2ff1e93',
  darwin_arm64: 'a476275b472d8e2b12e9a9d0d7815afb5042b13474d282e0addb7cd7ba3dc6d2',
  linux_amd64: 'b6fe5a8f02aaeb5a5001710b304fc93a222f1983a9a6050a38f55cfdc48b8d19',
  linux_arm64: '4211996f385e09a3705d3e7579134c520255261f442d804da0ac0ec7bd39f252',
};

const serviceDir = join(dirname(fileURLToPath(import.meta.url)), '..');
export const toolsDir = join(serviceDir, '.tools');

export function stripeMockBinaryPath() {
  if (process.env.STRIPE_MOCK_BIN) return process.env.STRIPE_MOCK_BIN;
  return join(toolsDir, `stripe-mock-${STRIPE_MOCK_VERSION}`, 'stripe-mock');
}

function platformTarget() {
  const os = { darwin: 'darwin', linux: 'linux' }[process.platform];
  const arch = { arm64: 'arm64', x64: 'amd64' }[process.arch];
  const target = os && arch ? `${os}_${arch}` : null;
  if (!target || !SHA256[target]) {
    throw new Error(
      `No pinned stripe-mock build for ${process.platform}/${process.arch}. ` +
        'Install it yourself (https://github.com/stripe/stripe-mock) and set STRIPE_MOCK_BIN.',
    );
  }
  return target;
}

export async function ensureStripeMock({ quiet = false } = {}) {
  const bin = stripeMockBinaryPath();
  if (existsSync(bin)) {
    if (!quiet) console.log(`stripe-mock ${STRIPE_MOCK_VERSION} present: ${bin}`);
    return bin;
  }
  if (process.env.STRIPE_MOCK_BIN) throw new Error(`STRIPE_MOCK_BIN does not exist: ${bin}`);

  const target = platformTarget();
  const asset = `stripe-mock_${STRIPE_MOCK_VERSION}_${target}.tar.gz`;
  const url = `https://github.com/stripe/stripe-mock/releases/download/v${STRIPE_MOCK_VERSION}/${asset}`;
  console.log(`Downloading ${url}`);
  const res = await fetch(url, { redirect: 'follow', signal: AbortSignal.timeout(180_000) });
  if (!res.ok) throw new Error(`Download failed: HTTP ${res.status} for ${url}`);
  const archive = Buffer.from(await res.arrayBuffer());

  const digest = createHash('sha256').update(archive).digest('hex');
  if (digest !== SHA256[target]) {
    throw new Error(`Checksum mismatch for ${asset}: expected ${SHA256[target]}, got ${digest}`);
  }

  // Archive and extraction each get their own fresh directory; the extracted tree is
  // moved into place only after the binary is found.
  const downloadsDir = join(toolsDir, 'downloads');
  mkdirSync(downloadsDir, { recursive: true });
  const archivePath = join(downloadsDir, asset);
  writeFileSync(archivePath, archive);
  const staging = mkdtempSync(join(toolsDir, '.extract-'));
  try {
    execFileSync('tar', ['-xzf', archivePath, '-C', staging], { stdio: 'inherit' });
    const extracted = join(staging, 'stripe-mock');
    if (!existsSync(extracted)) throw new Error(`stripe-mock binary not found in ${asset}`);
    chmodSync(extracted, 0o755);
    const finalDir = dirname(bin);
    rmSync(finalDir, { recursive: true, force: true });
    renameSync(staging, finalDir);
  } catch (err) {
    rmSync(staging, { recursive: true, force: true });
    throw err;
  }
  rmSync(archivePath, { force: true });
  console.log(`stripe-mock ${STRIPE_MOCK_VERSION} installed (sha256 ${digest.slice(0, 12)}…): ${bin}`);
  return bin;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  ensureStripeMock().catch((err) => {
    console.error(`fetch-stripe-mock: ${err.message}`);
    process.exit(1);
  });
}
