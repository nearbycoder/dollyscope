// Input validation for customer-supplied fields.

import { normalizeEmail } from './license.ts';

export const MAX_NAME_LENGTH = 100;

const DOMAIN_LABEL = /^[\p{L}\p{N}](?:[\p{L}\p{N}-]{0,61}[\p{L}\p{N}])?$/u;

/** Trimmed + lowercased email, or null when it is not a plausible address. */
export function parseEmail(value: unknown): string | null {
  if (typeof value !== 'string') return null;
  const email = normalizeEmail(value);
  if (email.length < 6 || email.length > 254 || !email.isWellFormed()) return null;
  if (/[\s\p{Cc}"<>()[\]\\,;:]/u.test(email)) return null;
  const at = email.lastIndexOf('@');
  if (at <= 0 || at !== email.indexOf('@')) return null;
  const local = email.slice(0, at);
  const labels = email.slice(at + 1).split('.');
  if (local.length > 64 || local.startsWith('.') || local.endsWith('.') || local.includes('..')) return null;
  if (labels.length < 2 || !labels.every((l) => DOMAIN_LABEL.test(l))) return null;
  if (!/^\p{L}{2,}$/u.test(labels[labels.length - 1]!) && !/^xn--[a-z0-9-]+$/.test(labels[labels.length - 1]!)) return null;
  return email;
}

/**
 * Optional display name: control characters become spaces, whitespace runs collapse,
 * NFC-normalized, at most MAX_NAME_LENGTH code points. `undefined`/`null` → "".
 * Returns null when the value is unusable.
 */
export function parseName(value: unknown): string | null {
  if (value === undefined || value === null) return '';
  if (typeof value !== 'string') return null;
  const name = value
    .toWellFormed()
    .normalize('NFC')
    .replace(/\p{Cc}/gu, ' ')
    .replace(/\s+/gu, ' ')
    .trim();
  if ([...name].length > MAX_NAME_LENGTH) return null;
  return name;
}
