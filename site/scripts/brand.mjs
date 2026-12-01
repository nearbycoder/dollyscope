// Builds assets/brand/wordmark.svg (text converted to outlines, so it never depends on an
// installed font) and syncs the brand SVGs into public/brand/ for the site.
//   node scripts/brand.mjs
import { readFile, writeFile, mkdir, copyFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import opentype from 'opentype.js';
import { buildTtfInstances } from './lib/fonts.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, '..');
const repoBrand = path.resolve(site, '../assets/brand');
const publicBrand = path.join(site, 'public/brand');
const cache = path.join(site, 'node_modules/.cache/dollyscope-assets');

const ttf = await buildTtfInstances(cache);
const fontBuf = await readFile(ttf['display-800']);
const font = opentype.parse(fontBuf.buffer.slice(fontBuf.byteOffset, fontBuf.byteOffset + fontBuf.byteLength));

// Wordmark geometry: a 256-unit tall lockup; the tile is the 1024 mark scaled by 1/4.
const H = 256;
const capTarget = 128; // cap height in lockup units
const capHeight = font.tables.os2.sCapHeight || font.unitsPerEm * 0.7;
const fontSize = (capTarget / capHeight) * font.unitsPerEm;
const tracking = 0.06; // em
const gap = 64;
const textX = H + gap;
const baseline = H / 2 + capTarget / 2;
const word = 'DOLLYSCOPE';
const glyphPath = font.getPath(word, textX, baseline, fontSize, { kerning: true, letterSpacing: tracking });
const bb = glyphPath.getBoundingBox();
// Trailing tracking is not part of the ink; trim it from the width.
const width = Math.ceil(bb.x2 + 2);
// opentype.js 2.0's own toPathData() emits NaN for values with tiny float error (1e-13), so
// serialise the commands ourselves.
const n = (v) => String(Math.round(v * 100) / 100);
const d = glyphPath.commands
  .map((c) => {
    if (c.type === 'M' || c.type === 'L') return `${c.type}${n(c.x)} ${n(c.y)}`;
    if (c.type === 'Q') return `Q${n(c.x1)} ${n(c.y1)} ${n(c.x)} ${n(c.y)}`;
    if (c.type === 'C') return `C${n(c.x1)} ${n(c.y1)} ${n(c.x2)} ${n(c.y2)} ${n(c.x)} ${n(c.y)}`;
    return 'Z';
  })
  .join('');

const markSvg = await readFile(path.join(repoBrand, 'mark.svg'), 'utf8');
const markInner = markSvg
  .replace(/^[\s\S]*?<defs>/, '<defs>')
  .replace(/<\/svg>\s*$/, '')
  .replace(/ds-(tile|glow|lens)/g, 'wm-$1');

const wordmark = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${width} ${H}" width="${width}" height="${H}">
  <title>Dollyscope</title>
  <!-- Dollyscope wordmark: the mark plus DOLLYSCOPE set in Big Shoulders Display ExtraBold (SIL OFL 1.1), converted to outlines. Ink follows the viewer's colour scheme. -->
  <style>.ds-ink{fill:#121014}@media (prefers-color-scheme:dark){.ds-ink{fill:#F4F1EA}}</style>
  <g transform="scale(0.25)">
  ${markInner.trim()}
  </g>
  <path class="ds-ink" d="${d}"/>
</svg>
`;
await writeFile(path.join(repoBrand, 'wordmark.svg'), wordmark);

await mkdir(publicBrand, { recursive: true });
for (const f of ['mark.svg', 'mark-mono.svg', 'wordmark.svg']) {
  await copyFile(path.join(repoBrand, f), path.join(publicBrand, f));
}
console.log(`wordmark ${width}x${H}, font size ${fontSize.toFixed(1)}; brand SVGs synced to public/brand/`);
