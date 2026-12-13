import type { APIRoute } from 'astro';
import { absoluteUrl } from '../lib/site';
import release from '../data/release.json';
import changelog from '../data/changelog.json';

const latestChangeDate = changelog.entries[0]?.date ?? release.date;

const pages = [
  { path: '', priority: '1.0', lastmod: release.date },
  { path: 'download/', priority: '0.9', lastmod: release.date },
  { path: 'changelog/', priority: '0.6', lastmod: latestChangeDate },
  { path: 'privacy/', priority: '0.4', lastmod: '2026-12-01' },
];

export const GET: APIRoute = () => {
  const body = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${pages
  .map((p) => `  <url><loc>${absoluteUrl(p.path)}</loc><lastmod>${p.lastmod}</lastmod><priority>${p.priority}</priority></url>`)
  .join('\n')}
</urlset>
`;
  return new Response(body, { headers: { 'Content-Type': 'application/xml; charset=utf-8' } });
};
