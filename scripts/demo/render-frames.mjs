// Renders the fictional "Fernwork" app (scripts/demo/subject/) frame by frame in headless Chromium
// and writes the matching input track, for Dollyscope's demo clips.
//
//   node scripts/demo/render-frames.mjs [--out target/demo/frames] [--scale 2] [--workers 4]
//   node scripts/demo/render-frames.mjs --stills 1.4,3.2 [--pointer]   (quick previews only)
//
// Output (in --out): f00000.png … one PNG per frame at <scale>× the page size, and timeline.json
// with the pointer samples, clicks and key presses in screen-video pixels, plus the pointer shape
// at each frame. playwright-core comes from site/node_modules; Chromium is Playwright's cached
// build, CHROME_PATH, or an installed Google Chrome (as in site/scripts/screenshots.mjs).
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../..');
const require = createRequire(path.join(root, 'site/package.json'));
const { chromium } = require('playwright-core');

const args = process.argv.slice(2);
const arg = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 ? args[i + 1] : fallback;
};
const out = path.resolve(root, arg('out', 'target/demo/frames'));
const scale = Number(arg('scale', '2'));
const workers = Math.max(1, Number(arg('workers', String(Math.min(6, Math.max(2, os.cpus().length >> 1))))));
const stills = arg('stills', '');
const showPointer = args.includes('--pointer');

function findChromium() {
  if (process.env.CHROME_PATH) return process.env.CHROME_PATH;
  const cache = path.join(os.homedir(), 'Library/Caches/ms-playwright');
  if (existsSync(cache)) {
    const dir = readdirSync(cache).filter((d) => /^chromium-\d+$/.test(d)).sort().pop();
    if (dir) {
      for (const sub of ['chrome-mac-arm64', 'chrome-mac']) {
        const mac = path.join(cache, dir, sub, 'Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
        if (existsSync(mac)) return mac;
      }
      const linux = path.join(cache, dir, 'chrome-linux/chrome');
      if (existsSync(linux)) return linux;
    }
  }
  for (const p of ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/google-chrome', '/usr/bin/chromium']) {
    if (existsSync(p)) return p;
  }
  throw new Error('No Chromium found: set CHROME_PATH or install Google Chrome');
}

// A loopback server for the page and its font (file:// pages can't load web fonts reliably).
const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2' };
const allowed = [path.join(root, 'scripts/demo/subject'), path.join(root, 'site/node_modules/@fontsource-variable/inter/files')];
const server = createServer((req, res) => {
  const pathname = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  if (pathname === '/favicon.ico') {
    res.writeHead(204).end();
    return;
  }
  const file = path.normalize(path.join(root, pathname));
  if (!allowed.some((dir) => file.startsWith(dir + path.sep)) || !existsSync(file)) {
    console.error(`  404 ${pathname}`);
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, { 'content-type': types[path.extname(file)] ?? 'application/octet-stream' });
  res.end(readFileSync(file));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const pageUrl = `http://127.0.0.1:${server.address().port}/scripts/demo/subject/index.html`;

const browser = await chromium.launch({ executablePath: findChromium(), args: ['--font-render-hinting=none', '--disable-lcd-text'] });

async function openPage() {
  const context = await browser.newContext({ viewport: { width: 1600, height: 900 }, deviceScaleFactor: scale, colorScheme: 'light' });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
  await page.goto(pageUrl, { waitUntil: 'load' });
  await page.evaluate(() => window.demo.ready);
  const fontOk = await page.evaluate(() => document.fonts.check('600 16px "Fernwork Sans"'));
  if (!fontOk) throw new Error('The UI font did not load (is site/node_modules installed? run npm ci in site/)');
  if (errors.length) throw new Error(`page errors:\n${errors.join('\n')}`);
  return page;
}

async function drawPointer(page, t) {
  await page.evaluate((t) => {
    let dot = document.getElementById('__pointer');
    if (!dot) {
      dot = document.createElement('div');
      dot.id = '__pointer';
      dot.style.cssText = 'position:absolute;z-index:99;width:10px;height:10px;margin:-5px 0 0 -5px;border-radius:50%;background:#ff2d55;box-shadow:0 0 0 2px #fff;pointer-events:none';
      document.body.appendChild(dot);
    }
    const p = window.demo.pointerAt(t);
    dot.style.left = `${p.x}px`;
    dot.style.top = `${p.y}px`;
  }, t);
}

try {
  mkdirSync(out, { recursive: true });
  if (stills) {
    const page = await openPage();
    for (const s of stills.split(',')) {
      const t = Number(s);
      await page.evaluate((t) => window.seek(t), t);
      if (showPointer) await drawPointer(page, t);
      const file = path.join(out, `still-${t.toFixed(2)}.png`);
      await page.screenshot({ path: file, animations: 'disabled', caret: 'hide' });
      console.log(file);
    }
  } else {
    for (const f of readdirSync(out)) if (/^f\d+\.png$/.test(f)) rmSync(path.join(out, f));
    const pages = await Promise.all(Array.from({ length: workers }, openPage));
    const info = await pages[0].evaluate(() => ({ fps: window.demo.fps, duration: window.demo.duration, title: window.demo.title, script: window.demo.script }));
    const frames = Math.round(info.duration * info.fps);
    const shapes = new Array(frames).fill(0);
    let next = 0;
    let done = 0;
    const started = Date.now();
    await Promise.all(
      pages.map(async (page) => {
        for (let i = next++; i < frames; i = next++) {
          shapes[i] = await page.evaluate((t) => window.seek(t), i / info.fps);
          await page.screenshot({ path: path.join(out, `f${String(i).padStart(5, '0')}.png`), animations: 'disabled', caret: 'hide' });
          done++;
          if (done % 60 === 0 || done === frames) process.stdout.write(`\r  frames ${done}/${frames}`);
        }
      }),
    );
    process.stdout.write(`  (${((Date.now() - started) / 1000).toFixed(1)} s)\n`);
    const log = await pages[0].evaluate(() => window.demo.inputLog());
    const px = (v) => v * scale;
    const timeline = {
      note: 'Fernwork demo input track, in screen-video pixels (page px × scale). Written by scripts/demo/render-frames.mjs.',
      width: 1600 * scale,
      height: 900 * scale,
      scale,
      fps: info.fps,
      duration: info.duration,
      frames,
      title: info.title,
      script: info.script,
      cursor: log.cursor.map(([t, x, y]) => [t, px(x), px(y)]),
      clicks: log.clicks.map((c) => ({ ...c, x: px(c.x), y: px(c.y) })),
      keys: log.keys,
      shapes,
    };
    writeFileSync(path.join(out, 'timeline.json'), JSON.stringify(timeline));
    console.log(`  wrote ${frames} frames (${1600 * scale}×${900 * scale}) and timeline.json to ${path.relative(root, out)}`);
  }
} finally {
  await browser.close();
  server.close();
}
