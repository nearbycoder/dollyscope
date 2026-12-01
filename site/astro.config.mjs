// @ts-check
import { defineConfig } from 'astro/config';

// Served from the GitHub Pages project path https://nearbycoder.github.io/dollyscope-site/.
// Override with SITE_URL / BASE_PATH (e.g. BASE_PATH=/ for a custom domain).
const site = process.env.SITE_URL || 'https://nearbycoder.github.io';
const base = process.env.BASE_PATH || '/dollyscope-site';

export default defineConfig({
  site,
  base,
  trailingSlash: 'always',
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
