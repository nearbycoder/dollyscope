// POST /api/recover {email}: emails every active license for that address.
// Always answers 202 {ok:true} right away and does the work after responding, so
// neither the body nor the timing reveals whether the address has a license.

import type { Context } from '../context.ts';
import { sha256Hex } from '../crypto.ts';
import { recoveryEmail } from '../email.ts';
import { json, readJsonObject } from '../http.ts';
import { clientIp, takeRateLimit } from '../ratelimit.ts';
import { keys, type LicenseRecord } from '../store.ts';
import { parseEmail } from '../validate.ts';

export const RECOVER_LIMIT_PER_EMAIL = 5;
export const RECOVER_LIMIT_PER_IP = 20;
export const RECOVER_WINDOW_SECONDS = 3600;
const MAX_LICENSES_PER_EMAIL = 50;

export async function handleRecover(c: Context): Promise<Response> {
  let rawEmail: unknown = null;
  try {
    rawEmail = (await readJsonObject(c.request)).email;
  } catch {
    // Malformed bodies get the same answer.
  }
  c.waitUntil(recover(c, rawEmail, clientIp(c.request)));
  return json({ ok: true }, 202);
}

async function recover(c: Context, rawEmail: unknown, ip: string): Promise<void> {
  const nowMs = c.now();
  const ipAllowed = await takeRateLimit(c.store, 'recover-ip', await sha256Hex(`ip:${ip}`), RECOVER_LIMIT_PER_IP, RECOVER_WINDOW_SECONDS, nowMs);
  if (!ipAllowed) {
    c.log.warn('recover_rate_limited', { scope: 'ip' });
    return;
  }
  const email = parseEmail(rawEmail);
  if (!email) return;
  const emailHash = await sha256Hex(email);
  const emailAllowed = await takeRateLimit(c.store, 'recover-email', emailHash, RECOVER_LIMIT_PER_EMAIL, RECOVER_WINDOW_SECONDS, nowMs);
  if (!emailAllowed) {
    c.log.warn('recover_rate_limited', { scope: 'email' });
    return;
  }

  const prefix = keys.emailIndexPrefix(emailHash);
  const paymentIds = (await c.store.list(prefix)).map((k) => k.slice(prefix.length)).slice(0, MAX_LICENSES_PER_EMAIL);
  const records = (await Promise.all(paymentIds.map((id) => c.store.get<LicenseRecord>(keys.license(id)))))
    .filter((r): r is LicenseRecord => r !== null && r.status === 'active' && r.email === email)
    .sort((a, b) => a.issuedAt - b.issuedAt);
  if (records.length === 0) {
    c.log.info('recover_no_licenses');
    return;
  }
  const message = recoveryEmail({
    email,
    licenses: records.map((r) => ({ key: r.key, licenseId: r.licenseId, issuedAt: r.issuedAt })),
    testMode: c.config.testMode,
  });
  await c.email.send({ to: email, ...message });
  c.log.info('recover_email_sent', { licenses: records.length });
}
