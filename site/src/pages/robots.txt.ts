import type { APIRoute } from 'astro';
import { absoluteUrl, url } from '../lib/site';

export const GET: APIRoute = () =>
  new Response(
    `User-agent: *
Allow: /
Disallow: ${url('buy/success/')}

Sitemap: ${absoluteUrl('sitemap.xml')}
`,
    { headers: { 'Content-Type': 'text/plain; charset=utf-8' } },
  );
