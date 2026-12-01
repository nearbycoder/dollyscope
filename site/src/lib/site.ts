// Shared constants and helpers for the Dollyscope website.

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
export const TAGLINE = 'Free. Open source. No account.';

export const REPO = 'nearbycoder/dollyscope';
export const REPO_URL = `https://github.com/${REPO}`;
export const RELEASES_URL = `${REPO_URL}/releases`;
export const LATEST_DOWNLOAD = `${RELEASES_URL}/latest/download`;
export const ISSUES_URL = `${REPO_URL}/issues`;
export const DOCS_URL = `${REPO_URL}/blob/main/docs/USER-GUIDE.md`;
export const BUILDING_URL = `${REPO_URL}/blob/main/docs/BUILDING.md`;
export const TROUBLESHOOTING_URL = `${REPO_URL}/blob/main/docs/TROUBLESHOOTING.md`;

export const STABLE_FILES = {
  macos: 'Dollyscope-macos-universal.dmg',
  windows: 'Dollyscope-windows-x64-setup.exe',
  windows_zip: 'Dollyscope-windows-x64-portable.zip',
  linux_appimage: 'Dollyscope-linux-x86_64.AppImage',
  linux_deb: 'dollyscope-linux-amd64.deb',
} as const;

export function latestUrl(file: string): string {
  return `${LATEST_DOWNLOAD}/${file}`;
}

export const REQUIREMENTS = {
  macos: 'macOS 13 Ventura or later · Apple Silicon or Intel (universal)',
  windows: 'Windows 10 (version 2004+) or Windows 11 · 64-bit (x64)',
  linux: 'Linux x86_64 · Wayland (PipeWire + xdg-desktop-portal) or X11',
} as const;

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '';
  const mb = bytes / (1024 * 1024);
  return mb >= 100 ? `${Math.round(mb)} MB` : `${mb.toFixed(1)} MB`;
}

export function formatDate(iso: string): string {
  const d = new Date(`${iso}T12:00:00Z`);
  return d.toLocaleDateString('en-US', { year: 'numeric', month: 'long', day: 'numeric', timeZone: 'UTC' });
}
