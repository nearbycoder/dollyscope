// POST /api/dev/simulate-payment (MOCK_PAYMENTS=1 only; 404 otherwise).
// Plays Stripe: builds a payment_intent.succeeded event for a mock checkout, signs it
// with STRIPE_WEBHOOK_SECRET the way Stripe does, and posts it to /api/webhook
// in-process, so checkout → webhook → signed key runs locally without Stripe.

import type { Context } from '../context.ts';
import { randomToken, sha256Hex, timingSafeEqualString } from '../crypto.ts';
import { HttpError, json, readJsonObject } from '../http.ts';
import { LICENSE_PRODUCT } from '../license.ts';
import { keys, type PendingCheckout } from '../store.ts';
import { signStripePayload } from '../stripe-signature.ts';

/** A payment_intent.succeeded event shaped like Stripe's (API version 2025-09-30.clover). */
export function buildPaymentSucceededEvent(pending: PendingCheckout, clientSecret: string, nowSeconds: number) {
  const paymentIntent = {
    id: pending.piId,
    object: 'payment_intent',
    amount: pending.amount,
    amount_capturable: 0,
    amount_details: { tip: {} },
    amount_received: pending.amount,
    application: null,
    application_fee_amount: null,
    automatic_payment_methods: { allow_redirects: 'always', enabled: true },
    canceled_at: null,
    cancellation_reason: null,
    capture_method: 'automatic_async',
    client_secret: clientSecret,
    confirmation_method: 'automatic',
    created: pending.createdAt,
    currency: pending.currency,
    customer: null,
    description: 'Dollyscope license',
    last_payment_error: null,
    latest_charge: `ch_mock_${randomToken(24)}`,
    livemode: false,
    metadata: { email: pending.email, ...(pending.name ? { name: pending.name } : {}), product: LICENSE_PRODUCT },
    next_action: null,
    on_behalf_of: null,
    payment_method: `pm_mock_${randomToken(24)}`,
    payment_method_configuration_details: null,
    payment_method_options: {
      card: { installments: null, mandate_options: null, network: null, request_three_d_secure: 'automatic' },
    },
    payment_method_types: ['card'],
    processing: null,
    receipt_email: pending.email,
    review: null,
    setup_future_usage: null,
    shipping: null,
    source: null,
    statement_descriptor: null,
    statement_descriptor_suffix: null,
    status: 'succeeded',
    transfer_data: null,
    transfer_group: null,
  };
  return {
    id: `evt_mock_${randomToken(24)}`,
    object: 'event',
    api_version: '2025-09-30.clover',
    created: nowSeconds,
    data: { object: paymentIntent },
    livemode: false,
    pending_webhooks: 1,
    request: { id: null, idempotency_key: null },
    type: 'payment_intent.succeeded',
  };
}

export async function handleSimulatePayment(c: Context): Promise<Response> {
  const body = await readJsonObject(c.request);
  const paymentIntentId = typeof body.paymentIntentId === 'string' ? body.paymentIntentId : '';
  const clientSecret = typeof body.clientSecret === 'string' ? body.clientSecret : '';
  if (!paymentIntentId || !clientSecret) {
    throw new HttpError(400, 'invalid_request', 'paymentIntentId and clientSecret are required.');
  }
  const pending = await c.store.get<PendingCheckout>(keys.checkout(paymentIntentId));
  if (!pending) throw new HttpError(404, 'not_found', 'No checkout found for this payment.');
  if (!timingSafeEqualString(pending.clientSecretHash, await sha256Hex(clientSecret))) {
    throw new HttpError(403, 'forbidden', 'The client secret does not match this payment.');
  }

  const nowSeconds = Math.floor(c.now() / 1000);
  const event = buildPaymentSucceededEvent(pending, clientSecret, nowSeconds);
  const payload = JSON.stringify(event, null, 2);
  const signature = await signStripePayload(c.config.stripeWebhookSecret!, payload, nowSeconds);
  const res = await c.dispatch(
    new Request(new URL('/api/webhook', c.url), {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json; charset=utf-8',
        'Stripe-Signature': signature,
        'User-Agent': 'Stripe/1.0 (+https://stripe.com/docs/webhooks)',
      },
      body: payload,
    }),
  );
  if (!res.ok) {
    const detail = (await res.text()).slice(0, 300);
    throw new HttpError(502, 'webhook_failed', `The simulated webhook was rejected (HTTP ${res.status}): ${detail}`);
  }
  c.log.info('mock_payment_simulated', { paymentIntentId, eventId: event.id });
  return json({ ok: true, paymentIntentId, eventId: event.id, webhookStatus: res.status });
}
