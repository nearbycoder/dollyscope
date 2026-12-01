#!/usr/bin/env node
// Generates the 1280×640 GitHub repository social preview card at docs/images/social-preview.png
// using the real Dollyscope brand mark and real editor screenshot (docs/images/editor-dark.png).
import { readFile, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(path.join(root, 'site/package.json'));
const { chromium } = require('playwright-core');

function findChrome() {
  const candidates = [
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Chromium.app/Contents/MacOS/Chromium',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome',
  ].filter(Boolean);
  for (const p of candidates) {
    if (existsSync(p)) return p;
  }
  return undefined;
}

const shotB64 = (await readFile(path.join(root, 'docs/images/editor-dark.png'))).toString('base64');
const markSvg = await readFile(path.join(root, 'site/public/brand/mark.svg'), 'utf8');
const displayFontB64 = (await readFile(path.join(root, 'site/src/fonts/display.woff2'))).toString('base64');
const interB64 = (await readFile(path.join(root, 'site/src/fonts/inter.woff2'))).toString('base64');
const monoB64 = (await readFile(path.join(root, 'site/src/fonts/mono.woff2'))).toString('base64');

const html = `<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  @font-face { font-family: 'Display'; src: url(data:font/woff2;base64,${displayFontB64}) format('woff2'); font-weight: 800; }
  @font-face { font-family: 'Sans'; src: url(data:font/woff2;base64,${interB64}) format('woff2'); font-weight: 600; }
  @font-face { font-family: 'Mono'; src: url(data:font/woff2;base64,${monoB64}) format('woff2'); font-weight: 500; }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body {
    width: 1280px;
    height: 640px;
    overflow: hidden;
    background: #09090c;
    color: #f5f3ee;
    font-family: 'Sans', -apple-system, BlinkMacSystemFont, sans-serif;
    position: relative;
  }
  .glow-a {
    position: absolute;
    width: 780px;
    height: 520px;
    left: -140px;
    top: -120px;
    background: radial-gradient(ellipse at center, rgba(255, 177, 59, 0.22), rgba(255, 177, 59, 0.0) 68%);
    pointer-events: none;
  }
  .glow-b {
    position: absolute;
    width: 680px;
    height: 520px;
    right: -100px;
    bottom: -140px;
    background: radial-gradient(ellipse at center, rgba(139, 92, 246, 0.16), rgba(139, 92, 246, 0.0) 70%);
    pointer-events: none;
  }
  .grid {
    position: absolute;
    inset: 0;
    background-image:
      linear-gradient(to right, rgba(255,255,255,0.03) 1px, transparent 1px),
      linear-gradient(to bottom, rgba(255,255,255,0.03) 1px, transparent 1px);
    background-size: 64px 64px;
    mask-image: linear-gradient(120deg, rgba(0,0,0,0.85), rgba(0,0,0,0.1));
  }
  .wrap {
    position: relative;
    z-index: 2;
    display: flex;
    align-items: center;
    height: 100%;
    padding: 56px 0 56px 64px;
    gap: 44px;
  }
  .copy {
    width: 470px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .brand svg {
    width: 44px;
    height: 44px;
    border-radius: 10px;
    box-shadow: 0 8px 24px rgba(0,0,0,0.5);
  }
  .brand-name {
    font-size: 26px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: #f5f3ee;
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    width: fit-content;
    padding: 7px 14px;
    border-radius: 999px;
    border: 1px solid rgba(255, 177, 59, 0.32);
    background: rgba(255, 177, 59, 0.11);
    color: #ffc261;
    font-family: 'Mono', monospace;
    font-size: 13px;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #ffb13b;
    box-shadow: 0 0 10px #ffb13b;
  }
  h1 {
    font-family: 'Display', sans-serif;
    font-size: 92px;
    line-height: 0.9;
    letter-spacing: -0.01em;
    text-transform: uppercase;
    color: #f7f4ee;
  }
  h1 span {
    color: #ffb13b;
  }
  p {
    font-size: 19px;
    line-height: 1.48;
    color: #b5b0a8;
    font-weight: 500;
  }
  .meta {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 6px;
  }
  .pill {
    padding: 6px 12px;
    border-radius: 8px;
    background: rgba(255,255,255,0.05);
    border: 1px solid rgba(255,255,255,0.1);
    font-family: 'Mono', monospace;
    font-size: 13px;
    color: #e4e0d8;
  }
  .stage {
    position: relative;
    flex: 1;
    height: 528px;
    display: flex;
    align-items: center;
  }
  .frame {
    width: 820px;
    border-radius: 14px;
    overflow: hidden;
    border: 1px solid rgba(255,255,255,0.14);
    box-shadow:
      0 36px 90px rgba(0, 0, 0, 0.72),
      0 0 0 1px rgba(255, 177, 59, 0.08);
    transform: translateX(0);
  }
  .frame img {
    display: block;
    width: 100%;
    height: auto;
  }
</style>
</head>
<body>
  <div class="glow-a"></div>
  <div class="glow-b"></div>
  <div class="grid"></div>
  <div class="wrap">
    <div class="copy">
      <div class="brand">
        ${markSvg}
        <div class="brand-name">Dollyscope</div>
      </div>
      <div class="badge"><span class="dot"></span>Free &amp; Open Source · MIT</div>
      <h1>Hit record.<br><span>We'll direct.</span></h1>
      <p>Automatic click-following zoom, smooth cursor, cinema backdrops, and local captions. Nothing leaves your computer.</p>
      <div class="meta">
        <span class="pill">macOS</span>
        <span class="pill">Windows</span>
        <span class="pill">Linux</span>
        <span class="pill">Rust + wgpu</span>
      </div>
    </div>
    <div class="stage">
      <div class="frame">
        <img src="data:image/png;base64,${shotB64}" alt="" />
      </div>
    </div>
  </div>
</body>
</html>`;

const browser = await chromium.launch({ executablePath: findChrome(), headless: true });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 640 }, deviceScaleFactor: 1 });
  await page.setContent(html, { waitUntil: 'load' });
  await page.evaluate(() => document.fonts.ready);
  const out = path.join(root, 'docs/images/social-preview.png');
  await page.screenshot({ path: out, type: 'png' });
  console.log('wrote', out);
} finally {
  await browser.close();
}
