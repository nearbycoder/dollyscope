import type { APIRoute } from 'astro';
import { url } from '../lib/site';

export const GET: APIRoute = () =>
  new Response(
    JSON.stringify(
      {
        name: 'Dollyscope',
        short_name: 'Dollyscope',
        description: 'Free, open-source screen recorder for macOS, Windows and Linux that edits like a pro, automatically.',
        start_url: url(),
        scope: url(),
        display: 'browser',
        background_color: '#08080A',
        theme_color: '#08080A',
        icons: [
          { src: url('favicon.svg'), sizes: 'any', type: 'image/svg+xml' },
          { src: url('icon-192.png'), sizes: '192x192', type: 'image/png' },
          { src: url('icon-512.png'), sizes: '512x512', type: 'image/png' },
          { src: url('icon-maskable-512.png'), sizes: '512x512', type: 'image/png', purpose: 'maskable' },
        ],
      },
      null,
      2,
    ),
    { headers: { 'Content-Type': 'application/manifest+json; charset=utf-8' } },
  );
