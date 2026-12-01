#!/usr/bin/env node
// End-to-end purchase test against mocks: the real buy page (Astro dev server, :4120) talks to the
// real license service (mock payments, :4121); headless Chrome fills in the checkout, the service
// receives a fabricated *signed* Stripe webhook and issues an Ed25519 key, the success page shows the
// key and the dollyscope:// activation link, and the app activates from that link in a sandboxed home.
//
//   node scripts/e2e/purchase.mjs [--app target/debug/dollyscope] [--out <dir for screenshots>]
//
// Needs: `npm install` in site/ and service/, a built app binary, and Chrome (or Playwright's
// Chromium). Uses only ports 4120–4121.

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(root, 'site/package.json'));
const { chromium } = require('playwright-core');

const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const appBin = path.resolve(arg('app', path.join(root, 'target/debug/dollyscope')));
const outDir = path.resolve(arg('out', path.join(root, 'target/e2e')));
mkdirSync(outDir, { recursive: true });

const SERVICE = 'http://localhost:4121';
const SITE = 'http://localhost:4120';
const BASE = '/dollyscope-site/';

function findChromium() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  const cache = path.join(os.homedir(), 'Library/Caches/ms-playwright');
  if (existsSync(cache)) {
    const dir = readdirSync(cache).filter((d) => /^chromium-\d+$/.test(d)).sort().pop();
    if (dir) {
      for (const sub of ['chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing', 'chrome-linux/chrome']) {
        const p = path.join(cache, dir, sub);
        if (existsSync(p)) return p;
      }
    }
  }
  for (const p of ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium']) {
    if (existsSync(p)) return p;
  }
  throw new Error('no Chrome found; set CHROME_PATH');
}

const children = [];
function start(name, cmd, args, opts) {
  const child = spawn(cmd, args, { ...opts, stdio: ['ignore', 'pipe', 'pipe'] });
  let log = '';
  child.stdout.on('data', (d) => (log += d));
  child.stderr.on('data', (d) => (log += d));
  child.on('exit', (code) => {
    if (code && !child.stopping) console.error(`${name} exited with ${code}:\n${log}`);
  });
  children.push(child);
  child.log = () => log;
  return child;
}
function stopAll() {
  for (const c of children) {
    c.stopping = true;
    c.kill('SIGTERM');
  }
}
process.on('exit', stopAll);

async function waitFor(url, what, timeoutMs = 90_000) {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    try {
      const r = await fetch(url);
      if (r.status < 500) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 300));
  }
  throw new Error(`${what} didn't come up at ${url}`);
}

function step(msg) {
  console.log(`✓ ${msg}`);
}

async function main() {
  if (!existsSync(appBin)) throw new Error(`build the app first (cargo build -p dollyscope-app); no ${appBin}`);

  // 1. The license service in mock-payment mode (in-memory store, console email).
  start('service', process.execPath, ['scripts/serve-local.mjs'], {
    cwd: path.join(root, 'service'),
    env: { ...process.env, PORT: '4121', MOCK_PAYMENTS: '1', SITE_ORIGIN: SITE, EMAIL_PROVIDER: 'console' },
  });
  await waitFor(`${SERVICE}/api/config`, 'license service');
  const config = await (await fetch(`${SERVICE}/api/config`)).json();
  if (!config.mockPayments) throw new Error('the service is not in mock-payment mode');
  step(`license service on :4121 (mock payments, launch price ${config.priceCents ?? config.launchPriceCents ?? '?'} cents)`);

  // 2. The site's dev server pointed at it.
  start('site', 'npx', ['astro', 'dev', '--port', '4120', '--host', 'localhost'], {
    cwd: path.join(root, 'site'),
    env: { ...process.env, PUBLIC_API_BASE: SERVICE },
  });
  await waitFor(`${SITE}${BASE}buy/`, 'site dev server');
  step('site dev server on :4120');

  // 3. Checkout in headless Chrome.
  const browser = await chromium.launch({ executablePath: findChromium() });
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  const consoleErrors = [];
  page.on('console', (m) => m.type() === 'error' && consoleErrors.push(m.text()));
  await page.goto(`${SITE}${BASE}buy/`, { waitUntil: 'networkidle' });
  await page.waitForSelector('[data-banner]:not([hidden])', { timeout: 20_000 });
  const banner = (await page.locator('[data-banner]:not([hidden])').first().innerText()).trim();
  if (!/test/i.test(banner)) throw new Error(`expected a test-mode banner, got "${banner}"`);
  const now = (await page.locator('[data-price-now]').first().innerText()).trim();
  const was = (await page.locator('[data-price-was]').first().innerText()).trim();
  if (now !== '$59' || was !== '$89') throw new Error(`prices: now ${now}, was ${was}`);
  step(`buy page: "${banner.replace(/\s+/g, ' ')}", $59 with $89 struck through`);
  await page.screenshot({ path: path.join(outDir, '1-buy.png'), fullPage: true });

  await page.locator('input[type=email]').fill('e2e-buyer@example.com');
  const nameInput = page.locator('input[name=name], input[autocomplete=name]').first();
  if (await nameInput.count()) await nameInput.fill('E2E Buyer');
  await page.locator('[data-continue]').click();
  await page.waitForSelector('[data-pay]:not([hidden])');
  await page.waitForSelector('[data-mock]:not([hidden])');
  await page.screenshot({ path: path.join(outDir, '2-pay.png'), fullPage: true });
  step('checkout created a PaymentIntent; mock card form shown');

  await Promise.all([page.waitForURL(/\/buy\/success\//, { timeout: 30_000 }), page.locator('[data-pay-button]').click()]);
  step('payment "succeeded"; redirected to the success page');
  await page.waitForFunction(() => /^DS1\./.test(document.querySelector('[data-key]')?.textContent?.trim() ?? ''), null, { timeout: 30_000 });
  const key = (await page.locator('[data-key]').innerText()).trim();
  const link = await page.locator('[data-activate]').getAttribute('href');
  await page.screenshot({ path: path.join(outDir, '3-success.png'), fullPage: true });
  if (!link?.startsWith('dollyscope://activate?key=')) throw new Error(`activation link: ${link}`);
  step(`webhook issued a key (${key.slice(0, 24)}…); success page links ${link.slice(0, 40)}…`);
  if (consoleErrors.length) console.warn(`browser console errors:\n  ${consoleErrors.join('\n  ')}`);
  await browser.close();

  // The emailed copy (console email provider) carries the same key.
  await new Promise((r) => setTimeout(r, 300));
  const serviceLog = children[0].log();
  if (!serviceLog.includes(key)) throw new Error('the license email (console provider) did not include the key');
  step('license email sent (console provider) with the same key');

  // 4. The app activates from the deep link, in a sandboxed home (never the real config/keychain).
  const home = mkdtempSync(path.join(os.tmpdir(), 'dollyscope-e2e-'));
  try {
    const run = spawnSync(appBin, ['--activate', link], { env: { ...process.env, DOLLYSCOPE_HOME: home }, encoding: 'utf8' });
    if (run.status !== 0) throw new Error(`app activation failed: ${run.stderr || run.stdout}`);
    const stored = JSON.parse(readFileSync(path.join(home, 'config/license.json'), 'utf8'));
    if (stored.key !== key) throw new Error('the stored key differs from the issued one');
    step(`app: ${run.stdout.trim()}`);
    // A tampered key is refused.
    const bad = spawnSync(appBin, ['--activate', key.slice(0, -4) + 'AAAA'], { env: { ...process.env, DOLLYSCOPE_HOME: home }, encoding: 'utf8' });
    if (bad.status === 0) throw new Error('a tampered key was accepted');
    step(`app refuses a tampered key: ${bad.stderr.trim()}`);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }

  // 5. Optional (macOS, --os-link <Dollyscope.app>): the operating system routes the link to the
  //    running packaged app (Info.plist URL scheme → Apple Event → App::on_open_url).
  const bundle = arg('os-link', null);
  if (bundle && process.platform === 'darwin') {
    const home2 = mkdtempSync(path.join(os.tmpdir(), 'dollyscope-e2e-os-'));
    const lsregister = '/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister';
    spawnSync(lsregister, ['-f', path.resolve(bundle)]);
    const app = spawn(path.join(path.resolve(bundle), 'Contents/MacOS/Dollyscope'), [], { env: { ...process.env, DOLLYSCOPE_HOME: home2 }, stdio: 'ignore' });
    try {
      await new Promise((r) => setTimeout(r, 2500));
      spawnSync('open', [link]);
      const licenseFile = path.join(home2, 'config/license.json');
      const until = Date.now() + 15_000;
      while (!existsSync(licenseFile) && Date.now() < until) await new Promise((r) => setTimeout(r, 250));
      if (!existsSync(licenseFile)) throw new Error('the OS did not deliver the link to the app (no license stored)');
      const stored = JSON.parse(readFileSync(licenseFile, 'utf8'));
      if (stored.key !== key) throw new Error('the app stored a different key');
      step('macOS delivered dollyscope://activate to the running app; it activated');
    } finally {
      spawnSync('osascript', ['-e', 'tell application id "com.dollyscope.app" to quit']);
      await new Promise((r) => setTimeout(r, 800));
      app.kill('SIGTERM');
      rmSync(home2, { recursive: true, force: true });
    }
  }
  console.log(`\nPurchase flow OK. Screenshots in ${outDir}`);
}

main()
  .then(() => {
    stopAll();
    process.exit(0);
  })
  .catch((e) => {
    console.error(`✗ ${e.message}`);
    stopAll();
    process.exit(1);
  });
