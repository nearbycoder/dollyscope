// @ts-check
import { createHash } from 'node:crypto';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'astro/config';

// Served from the GitHub Pages project path https://nearbycoder.github.io/dollyscope-site/.
// Override with SITE_URL / BASE_PATH (e.g. BASE_PATH=/ for a custom domain).
const site = process.env.SITE_URL || 'https://nearbycoder.github.io';
const base = process.env.BASE_PATH || '/dollyscope-site';

/** @param {string} dir @returns {Promise<string[]>} */
async function collectHtml(dir) {
  const entries = await readdir(dir, { withFileTypes: true });
  /** @type {string[]} */
  const files = [];
  for (const e of entries) {
    const p = join(dir, e.name);
    if (e.isDirectory()) files.push(...(await collectHtml(p)));
    else if (e.name.endsWith('.html')) files.push(p);
  }
  return files;
}

/**
 * Compute per-page SHA-256 CSP hashes for every inline executable <script> emitted by Astro
 * so production pages run without `script-src 'unsafe-inline'`.
 * @returns {import('astro').AstroIntegration}
 */
function cspScriptHashes() {
  return {
    name: 'dollyscope-csp-hashes',
    hooks: {
      'astro:build:done': async ({ dir }) => {
        const outDir = fileURLToPath(dir);
        const scriptRe = /<script([^>]*)>([\s\S]*?)<\/script>/gi;
        for (const file of await collectHtml(outDir)) {
          const html = await readFile(file, 'utf8');
          if (!html.includes('__CSP_SCRIPT_HASHES__')) continue;
          const hashes = new Set();
          for (const m of html.matchAll(scriptRe)) {
            const attrs = m[1];
            const body = m[2];
            if (/\bsrc\s*=/i.test(attrs)) continue;
            if (/type\s*=\s*["']application\/ld\+json["']/i.test(attrs)) continue;
            const digest = createHash('sha256').update(body, 'utf8').digest('base64');
            hashes.add(`'sha256-${digest}'`);
          }
          const replacement = [...hashes].join(' ');
          await writeFile(file, html.replaceAll('__CSP_SCRIPT_HASHES__', replacement), 'utf8');
        }
      },
    },
  };
}

export default defineConfig({
  site,
  base,
  trailingSlash: 'always',
  integrations: [cspScriptHashes()],
  // Astro 7's HTML compression drops the whitespace between inline elements ("payment.<a>"),
  // which changes rendered text. The HTML is gzipped by the host anyway.
  compressHTML: false,
  build: {
    format: 'directory',
    // Inline all CSS: one request less on the critical path for every page.
    inlineStylesheets: 'always',
  },
  server: { port: 4100, host: 'localhost' },
  devToolbar: { enabled: false },
  prefetch: false,
});
