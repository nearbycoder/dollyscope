// Generates the site's derived assets. Run after changing fonts, the brand mark or release info:
//   npm run assets
// Writes: src/fonts/*.woff2 (subsets), public/favicon.svg + PNG icons, public/og/*.png (1200x630).
import { readFile, writeFile, mkdir, copyFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Resvg } from '@resvg/resvg-js';
import { buildWebFonts, buildTtfInstances } from './lib/fonts.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, '..');
const pub = path.join(site, 'public');
const cache = path.join(site, 'node_modules/.cache/dollyscope-assets');
const repoBrand = path.resolve(site, '../assets/brand');
const siteBrand = path.join(pub, 'brand');

// ---------- fonts ----------
const fonts = await buildWebFonts(path.join(site, 'src/fonts'));
for (const f of fonts) console.log(`font  ${f.name}.woff2  ${(f.bytes / 1024).toFixed(1)} KB`);
const ttf = await buildTtfInstances(cache);

// ---------- brand → icons ----------
await mkdir(siteBrand, { recursive: true });
if (existsSync(repoBrand)) {
  for (const f of ['mark.svg', 'mark-mono.svg', 'wordmark.svg']) {
    if (existsSync(path.join(repoBrand, f))) await copyFile(path.join(repoBrand, f), path.join(siteBrand, f));
  }
}
const mark = await readFile(path.join(siteBrand, 'mark.svg'), 'utf8');
await writeFile(path.join(pub, 'favicon.svg'), mark);

const png = (svg, width) => new Resvg(svg, { fitTo: { mode: 'width', value: width } }).render().asPng();
// Full-bleed square (no rounded corners, no hairline) for platforms that apply their own mask.
const square = mark.replace('rx="230"', 'rx="0"').replace(/\s*<rect x="5"[^>]*\/>/, '');
// Maskable: glyph shrunk into the 80% safe zone.
const maskable = square.replace(
  /(<circle cx="512" cy="512" r="330"[\s\S]*?)(<\/svg>)/,
  '<g transform="translate(512 512) scale(0.82) translate(-512 -512)">$1</g>$2',
);
const icons = [
  ['favicon-32.png', mark, 32],
  ['apple-touch-icon.png', square, 180],
  ['icon-192.png', mark, 192],
  ['icon-512.png', mark, 512],
  ['icon-maskable-512.png', maskable, 512],
];
for (const [name, svg, size] of icons) {
  await writeFile(path.join(pub, name), png(svg, size));
  console.log(`icon  ${name}`);
}

// ---------- Open Graph cards ----------
const release = JSON.parse(await readFile(path.join(site, 'src/data/release.json'), 'utf8'));
const fontFiles = [ttf['display-800'], ttf['inter-600'], ttf['mono-500']];
const DISPLAY = 'Big Shoulders Display Thin'; // the instance keeps the variable font's family name
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

const markInner = mark
  .replace(/^[\s\S]*?<defs>/, '<defs>')
  .replace(/<\/svg>\s*$/, '')
  .replace(/ds-(tile|glow|lens)/g, 'og-$1');

// The big D-viewfinder glyph (no tile), used as a lit prop on the right of every card.
const glyph = `
  <g fill="none" stroke="#F4F1EA" stroke-width="72" stroke-linecap="round" stroke-linejoin="round">
    <path d="M224 400V320a96 96 0 0 1 96-96h80"/>
    <path d="M400 800h-80a96 96 0 0 1-96-96v-80"/>
    <path d="M562 228.4A288 288 0 0 1 562 795.6"/>
  </g>
  <circle cx="512" cy="512" r="160" fill="url(#og-lens2)"/>
  <ellipse cx="457.6" cy="452.8" rx="46" ry="27" transform="rotate(-40 457.6 452.8)" fill="#FFFFFF" fill-opacity="0.6"/>
  <circle cx="697.1" cy="291.4" r="54" fill="#08080A"/>
  <circle cx="697.1" cy="291.4" r="42" fill="#FF453A"/>`;

function card({ kicker, body, rightNote }) {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="630" viewBox="0 0 1200 630">
  <defs>
    <radialGradient id="leak-a" cx="0.82" cy="0.18" r="0.62">
      <stop offset="0" stop-color="#FF9A2E" stop-opacity="0.42"/>
      <stop offset="1" stop-color="#FF9A2E" stop-opacity="0"/>
    </radialGradient>
    <radialGradient id="leak-b" cx="0.05" cy="0.95" r="0.55">
      <stop offset="0" stop-color="#FF453A" stop-opacity="0.18"/>
      <stop offset="1" stop-color="#FF453A" stop-opacity="0"/>
    </radialGradient>
    <radialGradient id="og-lens2" cx="0.36" cy="0.32" r="0.78">
      <stop offset="0" stop-color="#FFE3A6"/>
      <stop offset="0.42" stop-color="#FFB13B"/>
      <stop offset="1" stop-color="#E5780A"/>
    </radialGradient>
    <radialGradient id="glow2" cx="0.5" cy="0.5" r="0.5">
      <stop offset="0" stop-color="#FFB13B" stop-opacity="0.45"/>
      <stop offset="1" stop-color="#FFB13B" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="1200" height="630" fill="#08080A"/>
  <rect width="1200" height="630" fill="url(#leak-a)"/>
  <rect width="1200" height="630" fill="url(#leak-b)"/>
  <g transform="translate(826 150) scale(0.4)" opacity="0.95">
    <circle cx="512" cy="512" r="420" fill="url(#glow2)"/>
    ${glyph}
  </g>
  <rect width="1200" height="54" fill="#000"/>
  <rect y="576" width="1200" height="54" fill="#000"/>
  <text x="60" y="34" font-family="JetBrains Mono" font-weight="500" font-size="15" letter-spacing="3" fill="#948D82">${esc(kicker)}</text>
  <circle cx="944" cy="29" r="6" fill="#FF453A"/>
  <text x="1140" y="34" text-anchor="end" font-family="JetBrains Mono" font-weight="500" font-size="15" letter-spacing="3" fill="#F4F1EA">REC 00:00:07:12</text>
  <text x="60" y="609" font-family="JetBrains Mono" font-weight="500" font-size="15" letter-spacing="3" fill="#948D82">WINDOWS · MACOS · LINUX</text>
  <text x="1140" y="609" text-anchor="end" font-family="JetBrains Mono" font-weight="500" font-size="15" letter-spacing="3" fill="#948D82">${esc(rightNote)}</text>
  <g transform="translate(60 84) scale(0.0586)">${markInner}</g>
  <text x="134" y="120" font-family="${DISPLAY}" font-weight="800" font-size="40" letter-spacing="3" fill="#F4F1EA">DOLLYSCOPE</text>
  ${body}
</svg>`;
}

const D = (x, y, size, fill, text, extra = '') =>
  `<text x="${x}" y="${y}" font-family="${DISPLAY}" font-weight="800" font-size="${size}" fill="${fill}" ${extra}>${esc(text)}</text>`;
const S = (x, y, size, fill, text, extra = '') =>
  `<text x="${x}" y="${y}" font-family="Inter" font-weight="600" font-size="${size}" fill="${fill}" ${extra}>${esc(text)}</text>`;

const cards = {
  home: card({
    kicker: 'DOLLYSCOPE PRESENTS',
    rightNote: 'PAY ONCE',
    body: `${D(56, 316, 168, '#F4F1EA', 'HIT RECORD.')}${D(56, 470, 168, '#FFB13B', 'WE’LL DIRECT.')}${S(62, 538, 38, '#F4F1EA', 'Windows, Mac and Linux. Pay once.')}`,
  }),
  download: card({
    kicker: 'SC. 15 — DOWNLOAD',
    rightNote: `V${release.version.toUpperCase()}`,
    body: `${D(56, 330, 188, '#F4F1EA', 'DOWNLOAD.')}${D(60, 448, 96, '#FFB13B', 'FREE FOR 14 DAYS.')}${S(62, 528, 36, '#F4F1EA', `Windows · macOS · Linux — v${release.version}`)}`,
  }),
  buy: card({
    kicker: 'BOX OFFICE — ADMIT ONE',
    rightNote: 'ONE-TIME PURCHASE',
    body: `${D(56, 226, 92, '#F4F1EA', 'ADMIT ONE.')}${D(50, 486, 250, '#FFB13B', '$59')}${D(420, 470, 112, '#948D82', '$89')}<rect x="414" y="418" width="150" height="8" rx="4" fill="#FF453A" transform="rotate(-9 489 422)"/>${S(62, 540, 36, '#F4F1EA', 'Launch price. Pay once, keep it forever.')}`,
  }),
  changelog: card({
    kicker: 'REEL NOTES',
    rightNote: release.date,
    body: `${D(56, 330, 188, '#F4F1EA', 'CHANGELOG.')}${D(60, 448, 96, '#FFB13B', `V${release.version.toUpperCase()}`)}${S(62, 528, 36, '#F4F1EA', 'What’s new in Dollyscope')}`,
  }),
};

await mkdir(path.join(pub, 'og'), { recursive: true });
for (const [name, svg] of Object.entries(cards)) {
  const out = new Resvg(svg, {
    fitTo: { mode: 'width', value: 1200 },
    font: { fontFiles, loadSystemFonts: false, defaultFontFamily: 'Inter' },
  })
    .render()
    .asPng();
  await writeFile(path.join(pub, 'og', `${name}.png`), out);
  console.log(`og    og/${name}.png  ${(out.length / 1024).toFixed(0)} KB`);
}
