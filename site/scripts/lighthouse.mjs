// Lighthouse, mobile + desktop, for the key pages of a running preview (npm run preview).
//   npm run lighthouse [-- --base http://localhost:4101/dollyscope-site/ --pages /,download/,buy/]
// Uses `npx lighthouse` and Chrome (CHROME_PATH, default: /Applications/Google Chrome.app).
// Reports land in lighthouse/ (gitignored); a score table is printed.
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const outDir = path.resolve(here, '../lighthouse');
const args = process.argv.slice(2);
const arg = (n, d) => (args.includes(`--${n}`) ? args[args.indexOf(`--${n}`) + 1] : d);
const base = arg('base', 'http://localhost:4101/dollyscope-site/');
const pages = arg('pages', '/,download/,buy/').split(',');
const chrome = process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
mkdirSync(outDir, { recursive: true });

const rows = [];
for (const p of pages) {
  for (const preset of ['mobile', 'desktop']) {
    const url = new URL(p.replace(/^\//, ''), base).toString();
    const name = `${p === '/' ? 'home' : p.replace(/\/$/, '').replace(/\//g, '-')}-${preset}`;
    const out = path.join(outDir, `${name}.json`);
    execFileSync(
      'npx',
      [
        '--yes',
        'lighthouse',
        url,
        '--quiet',
        '--output=json',
        `--output-path=${out}`,
        '--only-categories=performance,accessibility,best-practices,seo',
        '--chrome-flags=--headless=new --no-first-run',
        ...(preset === 'desktop' ? ['--preset=desktop'] : []),
      ],
      { stdio: ['ignore', 'ignore', 'inherit'], env: { ...process.env, CHROME_PATH: chrome } },
    );
    const lhr = JSON.parse(readFileSync(out, 'utf8'));
    const score = (k) => Math.round(lhr.categories[k].score * 100);
    const failing = Object.values(lhr.audits)
      .filter((a) => a.score !== null && a.score < 0.9 && a.scoreDisplayMode !== 'informative' && a.scoreDisplayMode !== 'manual')
      .map((a) => `${a.id}${a.displayValue ? ` (${a.displayValue})` : ''}`);
    rows.push({
      page: p,
      preset,
      perf: score('performance'),
      a11y: score('accessibility'),
      bp: score('best-practices'),
      seo: score('seo'),
      lcp: lhr.audits['largest-contentful-paint'].displayValue,
      cls: lhr.audits['cumulative-layout-shift'].displayValue,
      tbt: lhr.audits['total-blocking-time'].displayValue,
      failing: failing.join(', '),
    });
    console.log(`${name}: P${score('performance')} A${score('accessibility')} BP${score('best-practices')} SEO${score('seo')}`);
  }
}
console.table(rows.map(({ failing, ...r }) => r));
for (const r of rows) if (r.failing) console.log(`${r.page} ${r.preset} below 0.9: ${r.failing}`);
