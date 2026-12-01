// Font sources (SIL OFL 1.1, from @fontsource packages) and the subsets we ship.
// `npm run assets` writes small woff2 subsets to src/fonts/ (self-hosted, no Google Fonts)
// and static TTF instances to node_modules/.cache for build-time SVG -> PNG rendering.
import { readFile, writeFile, mkdir } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import path from 'node:path';
import subsetFont from 'subset-font';

const require = createRequire(import.meta.url);
const pkgFile = (spec) => require.resolve(spec);

export const SOURCES = {
  display: pkgFile('@fontsource-variable/big-shoulders-display/files/big-shoulders-display-latin-wght-normal.woff2'),
  inter: pkgFile('@fontsource-variable/inter/files/inter-latin-wght-normal.woff2'),
  mono: pkgFile('@fontsource-variable/jetbrains-mono/files/jetbrains-mono-latin-wght-normal.woff2'),
};

const range = (a, b) => Array.from({ length: b - a + 1 }, (_, i) => String.fromCodePoint(a + i)).join('');

// Basic Latin + the punctuation and symbols the copy actually uses.
const ASCII = range(0x20, 0x7e);
const EXTRA = ' ©®°·×é–—‘’“”•…€™←↑→↓↗−⌘⌥⇧⌃↵✓';
export const WEB_TEXT = ASCII + EXTRA;

// Only the OpenType features we use are kept (JetBrains Mono's code ligatures alone are ~11 KB).
export const WEB_SUBSETS = [
  { name: 'display', src: SOURCES.display, text: WEB_TEXT, axes: { wght: { min: 500, max: 900 } }, features: ['kern'] },
  { name: 'inter', src: SOURCES.inter, text: WEB_TEXT, axes: { wght: { min: 400, max: 700 } }, features: ['kern', 'tnum'] },
  { name: 'mono', src: SOURCES.mono, text: ASCII + '·—–•×→←', axes: { wght: 500 }, features: ['kern'] },
];

export const TTF_INSTANCES = [
  { name: 'display-800', src: SOURCES.display, axes: { wght: 800 } },
  { name: 'display-900', src: SOURCES.display, axes: { wght: 900 } },
  { name: 'display-500', src: SOURCES.display, axes: { wght: 500 } },
  { name: 'inter-400', src: SOURCES.inter, axes: { wght: 400 } },
  { name: 'inter-600', src: SOURCES.inter, axes: { wght: 600 } },
  { name: 'mono-500', src: SOURCES.mono, axes: { wght: 500 } },
];

export async function buildWebFonts(outDir) {
  await mkdir(outDir, { recursive: true });
  const results = [];
  for (const s of WEB_SUBSETS) {
    const buf = await readFile(s.src);
    const out = await subsetFont(buf, s.text, { targetFormat: 'woff2', variationAxes: s.axes, keepFeatures: s.features });
    const file = path.join(outDir, `${s.name}.woff2`);
    await writeFile(file, out);
    results.push({ name: s.name, bytes: out.length, file });
  }
  return results;
}

export async function buildTtfInstances(cacheDir) {
  await mkdir(cacheDir, { recursive: true });
  const files = {};
  for (const s of TTF_INSTANCES) {
    const file = path.join(cacheDir, `${s.name}.ttf`);
    if (!existsSync(file)) {
      const buf = await readFile(s.src);
      // Keep every glyph so OG/brand text is never missing a character.
      const out = await subsetFont(buf, null, { targetFormat: 'truetype', variationAxes: s.axes, keepAllGlyphs: true });
      await writeFile(file, out);
    }
    files[s.name] = file;
  }
  return files;
}
