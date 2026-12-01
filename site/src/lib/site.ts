// Shared constants and helpers. Everything user-facing that's a fact lives here so the pages
// can't drift apart.

const BASE = import.meta.env.BASE_URL.endsWith('/') ? import.meta.env.BASE_URL : `${import.meta.env.BASE_URL}/`;

/** Base-relative URL for an internal path: url('download/') -> '/dollyscope-site/download/'. */
export function url(path = ''): string {
  return BASE + path.replace(/^\/+/, '');
}

/** Absolute URL (for canonical / Open Graph). */
export function absoluteUrl(path = ''): string {
  return new URL(url(path), import.meta.env.SITE).toString();
}

export const PRODUCT = 'Dollyscope';
export const TAGLINE = 'Windows, Mac and Linux. Pay once.';

export const PRICE = {
  launch: 59,
  regular: 89,
  currency: 'USD',
  /** Launch pricing is on: show $59 with $89 struck through. */
  launchPricing: true,
} as const;

export const TRIAL_DAYS = 14;
export const REFUND_DAYS = 14;
export const MAX_DEVICES = 3;

export const SELLER = '[Seller legal name]';
export const SUPPORT_EMAIL = '[support email]';

export const RELEASES_REPO = 'nearbycoder/dollyscope-site';
export const RELEASES_URL = `https://github.com/${RELEASES_REPO}/releases`;

export const REQUIREMENTS = {
  macos: 'macOS 13 Ventura or later, Apple silicon or Intel',
  windows: 'Windows 10 (version 1903 or later) or Windows 11, x64',
  linux: 'Linux x86_64 with X11, or Wayland with PipeWire',
} as const;

/** Checkout API base. Dev defaults to the local service; production builds without
 *  PUBLIC_API_BASE have no checkout (the buy page says "Checkout opens at launch"). */
const rawApi = import.meta.env.PUBLIC_API_BASE as string | undefined;
export const API_BASE = (rawApi ?? (import.meta.env.DEV ? 'http://localhost:4110' : '')).trim().replace(/\/+$/, '');

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '';
  const mb = bytes / (1024 * 1024);
  return mb >= 100 ? `${Math.round(mb)} MB` : `${mb.toFixed(1)} MB`;
}

export function formatDate(iso: string): string {
  const d = new Date(`${iso}T12:00:00Z`);
  return d.toLocaleDateString('en-US', { year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC' });
}
