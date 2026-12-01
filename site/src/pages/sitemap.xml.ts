import type { APIRoute } from 'astro';
import { absoluteUrl } from '../lib/site';
import release from '../data/release.json';

// Indexable pages only (the success page and 404 are noindex).
const pages = [
  { path: '', priority: '1.0' },
  { path: 'download/', priority: '0.9' },
  { path: 'buy/', priority: '0.9' },
  { path: 'changelog/', priority: '0.6' },
  { path: 'recover/', priority: '0.3' },
  { path: 'privacy/', priority: '0.3' },
  { path: 'terms/', priority: '0.3' },
  { path: 'refund/', priority: '0.3' },
];

export const GET: APIRoute = () => {
  const body = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${pages
  .map((p) => `  <url><loc>${absoluteUrl(p.path)}</loc><lastmod>${release.date}</lastmod><priority>${p.priority}</priority></url>`)
  .join('\n')}
</urlset>
`;
  return new Response(body, { headers: { 'Content-Type': 'application/xml; charset=utf-8' } });
};
