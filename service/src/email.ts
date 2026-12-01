// Pluggable email delivery plus the two customer emails (license delivery, recovery).

import { DOWNLOAD_URL, REFUND_WINDOW_DAYS } from './config.ts';
import { deepLinkFor } from './license.ts';
import type { FetchLike } from './types.ts';

export interface EmailMessage {
  to: string;
  subject: string;
  text: string;
  html: string;
  /** Providers that support it use this to drop duplicate sends (e.g. webhook retries). */
  idempotencyKey?: string;
}

export interface EmailProvider {
  readonly name: string;
  send(message: EmailMessage): Promise<void>;
}

/** Default provider: prints the message. Used for local dev and tests. */
export class ConsoleEmailProvider implements EmailProvider {
  readonly name = 'console';
  readonly #from: string;
  readonly #log: (text: string) => void;

  constructor(options: { from: string; log?: (text: string) => void }) {
    this.#from = options.from;
    this.#log = options.log ?? ((text) => console.log(text));
  }

  async send(message: EmailMessage): Promise<void> {
    this.#log(
      [
        '──────── email (EMAIL_PROVIDER=console, not sent) ────────',
        `From: ${this.#from}`,
        `To: ${message.to}`,
        `Subject: ${message.subject}`,
        '',
        message.text,
        '──────────────────────────────────────────────────────────',
      ].join('\n'),
    );
  }
}

/** https://resend.com/docs/api-reference/emails/send-email */
export class ResendEmailProvider implements EmailProvider {
  readonly name = 'resend';
  readonly #apiKey: string;
  readonly #from: string;
  readonly #fetch: FetchLike;
  readonly #endpoint: string;

  constructor(options: { apiKey: string; from: string; fetch: FetchLike; endpoint?: string }) {
    this.#apiKey = options.apiKey;
    this.#from = options.from;
    this.#fetch = options.fetch;
    this.#endpoint = options.endpoint ?? 'https://api.resend.com/emails';
  }

  async send(message: EmailMessage): Promise<void> {
    const headers: Record<string, string> = {
      Authorization: `Bearer ${this.#apiKey}`,
      'Content-Type': 'application/json',
    };
    if (message.idempotencyKey) headers['Idempotency-Key'] = message.idempotencyKey;
    const res = await this.#fetch(this.#endpoint, {
      method: 'POST',
      headers,
      body: JSON.stringify({
        from: this.#from,
        to: [message.to],
        subject: message.subject,
        text: message.text,
        html: message.html,
      }),
      signal: AbortSignal.timeout(10_000),
    });
    if (!res.ok) {
      const detail = (await res.text().catch(() => '')).slice(0, 300);
      throw new Error(`Resend responded ${res.status}: ${detail}`);
    }
  }
}

// ── Templates ────────────────────────────────────────────────────────────────

export function escapeHtml(value: string): string {
  return value.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

const REFUND_LINE = `Refund policy: if Dollyscope isn't right for you, reply to this email within ${REFUND_WINDOW_DAYS} days of purchase for a full refund.`;
const TEST_LINE = 'TEST MODE: this license comes from a test payment. No money was charged.';

function layout(title: string, bodyHtml: string, testMode: boolean): string {
  const banner = testMode
    ? `<p style="margin:0 0 20px;padding:10px 12px;border-radius:8px;background:#fff4d6;color:#7a5200;font-size:13px;">${escapeHtml(TEST_LINE)}</p>`
    : '';
  return `<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${escapeHtml(title)}</title></head>
<body style="margin:0;padding:24px 12px;background:#f4f4f2;color:#1d1d1f;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;font-size:15px;line-height:1.5;">
<div style="max-width:560px;margin:0 auto;background:#ffffff;border-radius:12px;padding:28px;">
${banner}${bodyHtml}
<p style="margin:28px 0 0;color:#6e6e73;font-size:13px;">${escapeHtml(REFUND_LINE)}</p>
<p style="margin:8px 0 0;color:#6e6e73;font-size:13px;">Dollyscope</p>
</div>
</body>
</html>`;
}

function keyBlock(key: string): string {
  return `<div style="margin:0 0 16px;padding:12px 14px;border-radius:8px;background:#f2f2f0;font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:13px;line-height:1.4;word-break:break-all;">${escapeHtml(key)}</div>`;
}

function button(href: string, label: string): string {
  return `<p style="margin:0 0 16px;"><a href="${escapeHtml(href)}" style="display:inline-block;padding:12px 20px;border-radius:8px;background:#1d1d1f;color:#ffffff;text-decoration:none;font-weight:600;">${escapeHtml(label)}</a></p>`;
}

export interface LicenseEmailInput {
  email: string;
  name: string;
  key: string;
  licenseId: string;
  testMode: boolean;
}

export function licenseEmail(input: LicenseEmailInput): { subject: string; text: string; html: string } {
  const deepLink = deepLinkFor(input.key);
  const greeting = input.name ? `Hi ${input.name},` : 'Hi,';
  const subject = `${input.testMode ? '[Test] ' : ''}Your Dollyscope license key`;
  const text = [
    ...(input.testMode ? [TEST_LINE, ''] : []),
    greeting,
    '',
    'Thanks for buying Dollyscope! Here is your license key:',
    '',
    input.key,
    '',
    'Activate in one click (opens Dollyscope):',
    deepLink,
    '',
    "If the link doesn't open the app, copy the key above and paste it into Dollyscope when it asks for a license.",
    '',
    "Haven't installed Dollyscope yet? Download it for macOS, Windows and Linux:",
    DOWNLOAD_URL,
    '',
    `Licensed to: ${input.email}`,
    `License ID: ${input.licenseId}`,
    'The key is checked offline, so no account or internet connection is needed. Keep this email somewhere safe.',
    '',
    REFUND_LINE,
    '',
    'Dollyscope',
  ].join('\n');
  const html = layout(
    subject,
    `<h1 style="margin:0 0 16px;font-size:22px;line-height:1.3;">Your Dollyscope license</h1>
<p style="margin:0 0 16px;">${escapeHtml(greeting)}</p>
<p style="margin:0 0 16px;">Thanks for buying Dollyscope! Activate it in one click:</p>
${button(deepLink, 'Activate Dollyscope')}
<p style="margin:0 0 8px;">If the button doesn't open the app, copy this key and paste it into Dollyscope when it asks for a license:</p>
${keyBlock(input.key)}
<p style="margin:0 0 16px;">Haven't installed it yet? <a href="${escapeHtml(DOWNLOAD_URL)}" style="color:#0a58ca;">Download Dollyscope</a> for macOS, Windows and Linux.</p>
<p style="margin:0;color:#6e6e73;font-size:13px;">Licensed to ${escapeHtml(input.email)} · License ID ${escapeHtml(input.licenseId)}<br>The key is checked offline, so no account or internet connection is needed. Keep this email somewhere safe.</p>`,
    input.testMode,
  );
  return { subject, text, html };
}

export interface RecoveryEmailInput {
  email: string;
  licenses: { key: string; licenseId: string; issuedAt: number }[];
  testMode: boolean;
}

export function recoveryEmail(input: RecoveryEmailInput): { subject: string; text: string; html: string } {
  const many = input.licenses.length > 1;
  const subject = `${input.testMode ? '[Test] ' : ''}Your Dollyscope license ${many ? 'keys' : 'key'}`;
  const date = (t: number) => new Date(t * 1000).toISOString().slice(0, 10);
  const textBlocks = input.licenses.map((l, i) =>
    [
      many ? `License ${i + 1} of ${input.licenses.length} (purchased ${date(l.issuedAt)}, ${l.licenseId}):` : `License ${l.licenseId} (purchased ${date(l.issuedAt)}):`,
      l.key,
      `Activate: ${deepLinkFor(l.key)}`,
    ].join('\n'),
  );
  const text = [
    ...(input.testMode ? [TEST_LINE, ''] : []),
    'Hi,',
    '',
    `Someone (hopefully you) asked us to resend the Dollyscope ${many ? 'licenses' : 'license'} for ${input.email}.`,
    '',
    ...textBlocks.flatMap((b) => [b, '']),
    "If an activation link doesn't open the app, paste the key into Dollyscope when it asks for a license.",
    '',
    'Download Dollyscope for macOS, Windows and Linux:',
    DOWNLOAD_URL,
    '',
    "Didn't ask for this? You can ignore this email. Nothing about your license has changed.",
    '',
    'Dollyscope',
  ].join('\n');
  const htmlBlocks = input.licenses
    .map(
      (l, i) => `<p style="margin:0 0 8px;font-weight:600;">${escapeHtml(many ? `License ${i + 1} of ${input.licenses.length}` : 'Your license')} <span style="font-weight:400;color:#6e6e73;">· purchased ${escapeHtml(date(l.issuedAt))} · ${escapeHtml(l.licenseId)}</span></p>
${keyBlock(l.key)}
${button(deepLinkFor(l.key), 'Activate Dollyscope')}`,
    )
    .join('\n');
  const html = layout(
    subject,
    `<h1 style="margin:0 0 16px;font-size:22px;line-height:1.3;">Your Dollyscope ${many ? 'licenses' : 'license'}</h1>
<p style="margin:0 0 16px;">Someone (hopefully you) asked us to resend the Dollyscope ${many ? 'licenses' : 'license'} for ${escapeHtml(input.email)}.</p>
${htmlBlocks}
<p style="margin:0 0 16px;">If an activation button doesn't open the app, paste the key into Dollyscope when it asks for a license. Need the app? <a href="${escapeHtml(DOWNLOAD_URL)}" style="color:#0a58ca;">Download Dollyscope</a>.</p>
<p style="margin:0;color:#6e6e73;font-size:13px;">Didn't ask for this? You can ignore this email. Nothing about your license has changed.</p>`,
    input.testMode,
  );
  return { subject, text, html };
}
