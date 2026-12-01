// POST /api/webhook: Stripe events, signature-verified against the raw body.

import type { Context } from '../context.ts';
import { fromUtf8 } from '../encoding.ts';
import { HttpError, json } from '../http.ts';
import { deliverLicenseEmail, ensureLicense, paymentFacts, recordVoid } from '../issue.ts';
import { LICENSE_PRODUCT } from '../license.ts';
import { keys, type PendingCheckout } from '../store.ts';
import type { PaymentIntent } from '../stripe.ts';
import { verifyStripeSignature } from '../stripe-signature.ts';

const MAX_WEBHOOK_BYTES = 1024 * 1024;

interface StripeEvent {
  id: string;
  type: string;
  created: number;
  data: { object: Record<string, unknown> };
}

function isStripeEvent(value: unknown): value is StripeEvent {
  const e = value as StripeEvent | null;
  return (
    typeof e === 'object' &&
    e !== null &&
    typeof e.id === 'string' &&
    typeof e.type === 'string' &&
    typeof e.data === 'object' &&
    e.data !== null &&
    typeof e.data.object === 'object' &&
    e.data.object !== null
  );
}

export async function handleWebhook(c: Context): Promise<Response> {
  const secret = c.config.stripeWebhookSecret;
  if (!secret) throw new HttpError(503, 'not_configured', 'STRIPE_WEBHOOK_SECRET is not set.');

  if (Number(c.request.headers.get('Content-Length') ?? '0') > MAX_WEBHOOK_BYTES) {
    throw new HttpError(413, 'payload_too_large', 'Webhook body is too large.');
  }
  const raw = new Uint8Array(await c.request.arrayBuffer());
  if (raw.length > MAX_WEBHOOK_BYTES) throw new HttpError(413, 'payload_too_large', 'Webhook body is too large.');
  const check = await verifyStripeSignature({
    payload: raw,
    header: c.request.headers.get('Stripe-Signature'),
    secret,
    nowSeconds: Math.floor(c.now() / 1000),
  });
  if (!check.ok) {
    c.log.warn('webhook_signature_rejected', { reason: check.reason });
    throw new HttpError(400, 'invalid_signature', check.message);
  }

  let event: unknown;
  try {
    event = JSON.parse(fromUtf8(raw));
  } catch {
    throw new HttpError(400, 'invalid_payload', 'Webhook body is not JSON.');
  }
  if (!isStripeEvent(event)) throw new HttpError(400, 'invalid_payload', 'Webhook body is not a Stripe event.');

  switch (event.type) {
    case 'payment_intent.succeeded':
      return onPaymentSucceeded(c, event);
    case 'charge.refunded':
      return onChargeRefunded(c, event);
    case 'payment_intent.canceled':
      return onPaymentCanceled(c, event);
    default:
      c.log.info('webhook_ignored', { type: event.type, eventId: event.id });
      return json({ received: true, ignored: true });
  }
}

async function onPaymentSucceeded(c: Context, event: StripeEvent): Promise<Response> {
  const pi = event.data.object as unknown as PaymentIntent;
  if (pi.object !== 'payment_intent' || typeof pi.id !== 'string') {
    throw new HttpError(400, 'invalid_payload', 'payment_intent.succeeded without a PaymentIntent.');
  }
  // Payments for anything else on the same Stripe account are not ours to license.
  if (pi.metadata?.product !== LICENSE_PRODUCT) {
    c.log.info('webhook_ignored', { type: event.type, eventId: event.id, paymentIntentId: pi.id, reason: 'not_dollyscope' });
    return json({ received: true, ignored: true });
  }

  const pending = await c.store.get<PendingCheckout>(keys.checkout(pi.id));
  const facts = await paymentFacts(pi, pending, c.now());
  if (!facts) {
    // Non-2xx so Stripe keeps retrying and flags the endpoint: a paid order needs a human.
    c.log.error('license_not_issued', { reason: 'missing_email', paymentIntentId: pi.id, eventId: event.id });
    throw new HttpError(422, 'missing_email', 'The PaymentIntent has no usable customer email.');
  }

  const { record, created } = await ensureLicense(c, facts, 'webhook');
  let emailed = false;
  if (record.status === 'active' && !record.emailSentAt) {
    try {
      await deliverLicenseEmail(c, record);
      emailed = true;
    } catch {
      // The license is stored (the success page can show it); a non-2xx makes Stripe
      // redeliver, and the redelivery retries the email for the same key.
      throw new HttpError(500, 'email_failed', 'License stored, but the license email could not be sent.');
    }
  }
  return json({ received: true, licenseId: record.licenseId, created, emailed });
}

async function onChargeRefunded(c: Context, event: StripeEvent): Promise<Response> {
  const charge = event.data.object as {
    payment_intent?: string | { id?: string } | null;
    refunded?: boolean;
    amount_refunded?: number;
    metadata?: Record<string, string> | null;
  };
  const paymentIntentId = typeof charge.payment_intent === 'string' ? charge.payment_intent : charge.payment_intent?.id;
  if (!paymentIntentId) return json({ received: true, ignored: true });
  const ours =
    charge.metadata?.product === LICENSE_PRODUCT || (await c.store.get(keys.checkout(paymentIntentId))) !== null;
  const updated = await recordVoid(
    c,
    paymentIntentId,
    {
      // Partial refunds are recorded (amountRefunded) but leave the license active.
      status: charge.refunded === true ? 'refunded' : null,
      at: event.created,
      eventId: event.id,
      ...(typeof charge.amount_refunded === 'number' ? { amountRefunded: charge.amount_refunded } : {}),
    },
    ours,
  );
  return json({ received: true, updated });
}

async function onPaymentCanceled(c: Context, event: StripeEvent): Promise<Response> {
  const pi = event.data.object as unknown as PaymentIntent;
  if (typeof pi.id !== 'string') throw new HttpError(400, 'invalid_payload', 'payment_intent.canceled without a PaymentIntent.');
  const ours = pi.metadata?.product === LICENSE_PRODUCT || (await c.store.get(keys.checkout(pi.id))) !== null;
  const updated = await recordVoid(c, pi.id, { status: 'canceled', at: pi.canceled_at ?? event.created, eventId: event.id }, ours);
  return json({ received: true, updated });
}
