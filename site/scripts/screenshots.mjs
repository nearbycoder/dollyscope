// Full-page screenshots of key pages at desktop and phone widths, in both themes.
//   npm run preview   (in another terminal; serves dist/ on :4101)
//   npm run screenshots [-- --base http://localhost:4101/dollyscope-site/] [--pages /,download/] [--motion reduce]
// Output: screenshots/<page>-<width>-<theme>.png (gitignored).
import { mkdir } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { existsSync, readdirSync } from 'node:fs';
import os from 'node:os';
import { chromium } from 'playwright-core';

const here = path.dirname(fileURLToPath(import.meta.url));
const outDir = path.resolve(here, '../screenshots');
const args = process.argv.slice(2);
const arg = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : fallback;
};
const base = arg('base', 'http://localhost:4101/dollyscope-site/');
const pages = arg('pages', '/,download/').split(',');
const widths = arg('widths', '1440,768,390').split(',').map(Number);
const themes = arg('themes', 'dark,light').split(',');
const motion = arg('motion', 'no-preference');
const fullPage = arg('full', 'true') !== 'false';

// Prefer Playwright's cached Chromium; fall back to an installed Chrome.
function findChromium() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  const cache = path.join(os.homedir(), 'Library/Caches/ms-playwright');
  if (existsSync(cache)) {
    const dir = readdirSync(cache).filter((d) => /^chromium-\d+$/.test(d)).sort().pop();
    if (dir) {
      const mac = path.join(cache, dir, 'chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
      if (existsSync(mac)) return mac;
    }
  }
  return '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
}

await mkdir(outDir, { recursive: true });
const browser = await chromium.launch({ executablePath: findChromium() });
for (const theme of themes) {
  for (const width of widths) {
    const context = await browser.newContext({
      viewport: { width, height: width > 800 ? 900 : 844 },
      // 1x keeps very tall phone captures under Chrome's 16,384 px surface limit.
      deviceScaleFactor: 1,
      colorScheme: theme,
      reducedMotion: motion,
      isMobile: width <= 800,
      hasTouch: width <= 800,
    });
    const page = await context.newPage();
    const errors = [];
    page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
    page.on('pageerror', (e) => errors.push(String(e)));
    for (const p of pages) {
      const url = new URL(p.replace(/^\//, ''), base).toString();
      await page.goto(url, { waitUntil: 'networkidle' });
      // Scroll through so reveal-on-scroll content is in its final state, then return to top.
      await page.evaluate(async () => {
        const step = window.innerHeight * 0.7;
        for (let y = 0; y < document.body.scrollHeight; y += step) {
          window.scrollTo(0, y);
          await new Promise((r) => setTimeout(r, 90));
        }
        window.scrollTo(0, 0);
        document.querySelectorAll('.reveal, .lines, .push').forEach((el) => el.classList.add('is-in'));
      });
      await page.waitForTimeout(1600);
      const name = (p === '/' ? 'home' : p.replace(/\/$/, '').replace(/\//g, '-')) + `-${width}-${theme}.png`;
      if (fullPage) {
        // Grow the viewport to the whole page (instead of Playwright's stitched fullPage mode) so
        // fixed layers such as the film grain cover everything, as they do for a real visitor.
        const height = await page.evaluate(() => document.documentElement.scrollHeight);
        await page.setViewportSize({ width, height });
        await page.waitForTimeout(500);
        await page.screenshot({ path: path.join(outDir, name) });
        await page.setViewportSize({ width, height: width > 800 ? 900 : 844 });
      } else {
        await page.screenshot({ path: path.join(outDir, name) });
      }
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
      console.log(`${name}${overflow > 0 ? `  (horizontal overflow ${overflow}px!)` : ''}`);
    }
    if (errors.length) console.log(`  console errors (${theme} ${width}):\n   ` + errors.join('\n   '));
    await context.close();
  }
}
await browser.close();
