// License issuance, delivery and refund bookkeeping. Every path that can mint a key
// (webhook, the success-page fallback, webhook redelivery) goes through ensureLicense.

import type { Context } from './context.ts';
import { sha256Hex } from './crypto.ts';
import { licenseEmail } from './email.ts';
import { errorMessage } from './log.ts';
import { keys, TTL, type EmailIndexEntry, type LicenseRecord, type PendingCheckout, type VoidMarker } from './store.ts';
import type { PaymentIntent } from './stripe.ts';
import { parseEmail, parseName } from './validate.ts';

/** What issuance needs to know about a successful payment. */
export interface PaymentFacts {
  paymentIntentId: string;
  email: string;
  name: string;
  /** PaymentIntent `created` (unix seconds): the key's `t`. */
  created: number;
  amount: number | null;
  currency: string | null;
  livemode: boolean;
  clientSecretHash: string | null;
}

/**
 * Builds the facts from the PaymentIntent, falling back to the pending checkout record.
 * PaymentIntent metadata comes first because both issuance paths see the same copy of
 * it, which keeps the minted key identical whichever path runs. null = no usable email.
 */
export async function paymentFacts(pi: PaymentIntent, pending: PendingCheckout | null, nowMs: number): Promise<PaymentFacts | null> {
  const email = parseEmail(pi.metadata?.email) ?? pending?.email ?? parseEmail(pi.receipt_email);
  if (!email) return null;
  const name = parseName(pi.metadata?.name ?? pending?.name ?? '') ?? '';
  const created = Number.isSafeInteger(pi.created) && pi.created > 0 ? pi.created : (pending?.createdAt ?? Math.floor(nowMs / 1000));
  const amount = pi.amount_received || pi.amount || pending?.amount || null;
  return {
    paymentIntentId: pi.id,
    email,
    name,
    created,
    amount,
    currency: pi.currency ?? pending?.currency ?? null,
    livemode: pi.livemode === true,
    clientSecretHash: pi.client_secret ? await sha256Hex(pi.client_secret) : (pending?.clientSecretHash ?? null),
  };
}

/**
 * Returns the license for this PaymentIntent, minting and storing it the first time.
 * The key is a pure function of the purchase (derived id, PaymentIntent `created` as t,
 * deterministic Ed25519), so concurrent or repeated calls agree on the key even when
 * KV has not propagated the first write yet.
 */
export async function ensureLicense(
  c: Context,
  facts: PaymentFacts,
  source: LicenseRecord['source'],
): Promise<{ record: LicenseRecord; created: boolean }> {
  const recordKey = keys.license(facts.paymentIntentId);
  const existing = await c.store.get<LicenseRecord>(recordKey);
  if (existing) {
    if (!existing.clientSecretHash && facts.clientSecretHash) {
      existing.clientSecretHash = facts.clientSecretHash;
      await c.store.put(recordKey, existing);
    }
    return { record: existing, created: false };
  }

  const signer = await c.signer();
  const licenseId = await signer.licenseIdFor(facts.paymentIntentId);
  const kind = c.config.testMode ? 'test' : 'standard';
  const key = await signer.sign({ id: licenseId, email: facts.email, name: facts.name, issuedAt: facts.created, kind });
  const voided = await c.store.get<VoidMarker>(keys.voided(facts.paymentIntentId));

  const record: LicenseRecord = {
    licenseId,
    key,
    paymentIntentId: facts.paymentIntentId,
    email: facts.email,
    name: facts.name,
    kind,
    issuedAt: facts.created,
    createdAt: c.now(),
    amount: facts.amount,
    currency: facts.currency,
    livemode: facts.livemode,
    clientSecretHash: facts.clientSecretHash,
    status: voided?.status ?? 'active',
    source,
  };
  if (voided?.status === 'refunded') record.refundedAt = voided.at;
  if (voided?.status === 'canceled') record.canceledAt = voided.at;

  // Index first: if the record write fails, a retry rewrites both.
  const index: EmailIndexEntry = { licenseId, paymentIntentId: facts.paymentIntentId };
  await c.store.put(keys.emailIndex(await sha256Hex(facts.email), facts.paymentIntentId), index);
  await c.store.put(recordKey, record);
  c.log.info('license_issued', { licenseId, paymentIntentId: facts.paymentIntentId, kind, source, status: record.status });
  return { record, created: true };
}

/** Sends the license email and records the outcome. Rethrows delivery failures. */
export async function deliverLicenseEmail(c: Context, record: LicenseRecord): Promise<LicenseRecord> {
  const recordKey = keys.license(record.paymentIntentId);
  const message = licenseEmail({
    email: record.email,
    name: record.name,
    key: record.key,
    licenseId: record.licenseId,
    testMode: record.kind === 'test',
  });
  try {
    await c.email.send({ to: record.email, ...message, idempotencyKey: `license-email/${record.paymentIntentId}` });
  } catch (err) {
    const latest = (await c.store.get<LicenseRecord>(recordKey)) ?? record;
    await c.store.put(recordKey, {
      ...latest,
      emailAttempts: (latest.emailAttempts ?? 0) + 1,
      lastEmailError: errorMessage(err).slice(0, 300),
    } satisfies LicenseRecord);
    c.log.error('license_email_failed', { licenseId: record.licenseId, provider: c.email.name, error: errorMessage(err) });
    throw err;
  }
  // Re-read so a refund recorded meanwhile is not overwritten.
  const latest = (await c.store.get<LicenseRecord>(recordKey)) ?? record;
  const { lastEmailError: _cleared, ...rest } = latest;
  const updated: LicenseRecord = { ...rest, emailSentAt: c.now(), emailAttempts: (latest.emailAttempts ?? 0) + 1 };
  await c.store.put(recordKey, updated);
  c.log.info('license_email_sent', { licenseId: record.licenseId, provider: c.email.name });
  return updated;
}

/**
 * Records a refund or cancellation. Keys cannot be revoked offline, so this is
 * bookkeeping: the record's status changes and refunded licenses are left out of
 * recovery emails. If the license does not exist yet (Stripe does not guarantee event
 * order), a marker makes the license start out refunded/canceled with no email.
 */
export async function recordVoid(
  c: Context,
  paymentIntentId: string,
  update: { status: VoidMarker['status'] | null; at: number; eventId: string; amountRefunded?: number },
  markerAllowed: boolean,
): Promise<'license' | 'marker' | 'none'> {
  const recordKey = keys.license(paymentIntentId);
  const record = await c.store.get<LicenseRecord>(recordKey);
  if (record) {
    if (update.status) record.status = update.status;
    if (update.status === 'refunded') record.refundedAt = update.at;
    if (update.status === 'canceled') record.canceledAt = update.at;
    if (update.amountRefunded !== undefined) record.amountRefunded = update.amountRefunded;
    await c.store.put(recordKey, record);
    c.log.info('license_status_updated', { licenseId: record.licenseId, paymentIntentId, status: record.status, amountRefunded: record.amountRefunded });
    return 'license';
  }
  if (update.status && markerAllowed) {
    const marker: VoidMarker = { status: update.status, at: update.at, eventId: update.eventId };
    await c.store.put(keys.voided(paymentIntentId), marker, { ttlSeconds: TTL.voided });
    c.log.info('void_marker_written', { paymentIntentId, status: update.status });
    return 'marker';
  }
  return 'none';
}
