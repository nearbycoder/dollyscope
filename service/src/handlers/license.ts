// GET /api/license?payment_intent=pi_…&client_secret=… (polled by the success page).

import type { Context } from '../context.ts';
import { sha256Hex, timingSafeEqualString } from '../crypto.ts';
import { HttpError, json } from '../http.ts';
import { deliverLicenseEmail, ensureLicense, paymentFacts } from '../issue.ts';
import { deepLinkFor } from '../license.ts';
import { errorMessage } from '../log.ts';
import { keys, type LicenseRecord, type PendingCheckout } from '../store.ts';

const PAYMENT_INTENT_ID = /^pi_[A-Za-z0-9_]{1,200}$/;

function issued(record: LicenseRecord): Response {
  return json({ status: 'issued', key: record.key, deepLink: deepLinkFor(record.key), email: record.email });
}

function notYet(status: string): Response {
  return json({ status }, 202, { 'Retry-After': '2' });
}

const forbidden = () => new HttpError(403, 'forbidden', 'The client secret does not match this payment.');

export async function handleLicense(c: Context): Promise<Response> {
  const paymentIntentId = c.url.searchParams.get('payment_intent') ?? '';
  const clientSecret = c.url.searchParams.get('client_secret') ?? '';
  if (!PAYMENT_INTENT_ID.test(paymentIntentId) || clientSecret === '' || clientSecret.length > 500) {
    throw new HttpError(400, 'invalid_request', 'payment_intent and client_secret query parameters are required.');
  }
  const secretHash = await sha256Hex(clientSecret);

  // Authorize against the stored SHA-256 of the client secret; no Stripe call needed.
  let license = await c.store.get<LicenseRecord>(keys.license(paymentIntentId));
  let pending: PendingCheckout | null = null;
  if (license?.clientSecretHash) {
    if (!timingSafeEqualString(license.clientSecretHash, secretHash)) throw forbidden();
  } else {
    pending = await c.store.get<PendingCheckout>(keys.checkout(paymentIntentId));
    if (pending) {
      if (!timingSafeEqualString(pending.clientSecretHash, secretHash)) throw forbidden();
    } else if (license) {
      // Issued, but no record holds the hash (checkout record expired and the event had
      // no client_secret): let Stripe vouch for the secret, then remember its hash.
      const pi = c.stripe ? await c.stripe.retrievePaymentIntent(paymentIntentId) : null;
      if (!pi?.client_secret || !timingSafeEqualString(pi.client_secret, clientSecret)) throw forbidden();
      license = { ...license, clientSecretHash: secretHash };
      await c.store.put(keys.license(paymentIntentId), license);
    } else {
      throw new HttpError(404, 'not_found', 'No checkout found for this payment.');
    }
  }
  if (license) return issued(license);

  // Not issued yet; usually the webhook is still in flight. Mock mode has no Stripe to ask.
  if (!c.stripe) return notYet('pending');
  let pi;
  try {
    pi = await c.stripe.retrievePaymentIntent(paymentIntentId);
  } catch (err) {
    c.log.warn('license_fallback_stripe_error', { paymentIntentId, error: errorMessage(err) });
    return notYet('pending');
  }
  if (!pi) throw new HttpError(404, 'not_found', 'Stripe has no such payment.');
  if (pi.status !== 'succeeded') return notYet(pi.status);

  // Paid but the webhook has not landed: issue now through the same idempotent path.
  const facts = await paymentFacts(pi, pending, c.now());
  if (!facts) return notYet('pending');
  // The caller just proved it holds this secret; that hash is what later requests must match.
  facts.clientSecretHash = secretHash;
  const { record, created } = await ensureLicense(c, facts, 'license_fallback');
  if (created && record.status === 'active') {
    // Failures are recorded on the license; the webhook then retries the email.
    c.waitUntil(deliverLicenseEmail(c, record));
  }
  return issued(record);
}
