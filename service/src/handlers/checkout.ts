// POST /api/checkout {email, name?} → creates a PaymentIntent and a pending checkout record.

import { CURRENCY } from '../config.ts';
import type { Context } from '../context.ts';
import { randomToken, sha256Hex } from '../crypto.ts';
import { HttpError, json, readJsonObject } from '../http.ts';
import { LICENSE_PRODUCT } from '../license.ts';
import { errorMessage } from '../log.ts';
import { keys, TTL, type PendingCheckout } from '../store.ts';
import { StripeApiError } from '../stripe.ts';
import { MAX_NAME_LENGTH, parseEmail, parseName } from '../validate.ts';

export async function handleCheckout(c: Context): Promise<Response> {
  // Never take a payment the service could not fulfil.
  if (c.config.problems.length > 0) {
    c.log.error('checkout_refused_misconfigured', { problems: c.config.problems });
    throw new HttpError(503, 'not_configured', `Payments are not configured: ${c.config.problems.join('; ')}`);
  }
  await c.signer();

  const body = await readJsonObject(c.request);
  const email = parseEmail(body.email);
  if (!email) throw new HttpError(400, 'invalid_email', 'Enter a valid email address.');
  const name = parseName(body.name);
  if (name === null) throw new HttpError(400, 'invalid_name', `Name must be text of at most ${MAX_NAME_LENGTH} characters.`);

  const amount = c.config.priceCents;
  const nowSeconds = Math.floor(c.now() / 1000);
  let paymentIntentId: string;
  let clientSecret: string;

  if (c.config.mockPayments || !c.stripe) {
    paymentIntentId = `pi_mock_${randomToken(24)}`;
    clientSecret = `${paymentIntentId}_secret_${randomToken(24)}`;
  } else {
    try {
      const pi = await c.stripe.createPaymentIntent(
        {
          amount,
          currency: CURRENCY,
          automatic_payment_methods: { enabled: true },
          receipt_email: email,
          description: c.config.launchPricing ? 'Dollyscope license (launch price)' : 'Dollyscope license',
          // Stripe drops empty metadata values anyway; omit the name when there is none.
          metadata: { product: LICENSE_PRODUCT, email, name: name || undefined },
        },
        `dollyscope-checkout-${randomToken(32)}`,
      );
      if (typeof pi?.id !== 'string' || typeof pi.client_secret !== 'string') {
        throw new StripeApiError(502, 'PaymentIntent response is missing id/client_secret', null, null, null);
      }
      paymentIntentId = pi.id;
      clientSecret = pi.client_secret;
    } catch (err) {
      if (err instanceof StripeApiError && err.status === 400 && (err.param === 'receipt_email' || err.code === 'email_invalid')) {
        throw new HttpError(400, 'invalid_email', 'Enter a valid email address.');
      }
      c.log.error('checkout_stripe_failed', { error: errorMessage(err), status: err instanceof StripeApiError ? err.status : null });
      throw new HttpError(502, 'payment_provider_error', 'Could not start the payment. Please try again.');
    }
  }

  const pending: PendingCheckout = {
    piId: paymentIntentId,
    email,
    name,
    clientSecretHash: await sha256Hex(clientSecret),
    amount,
    currency: CURRENCY,
    createdAt: nowSeconds,
  };
  if (c.config.mockPayments) pending.mock = true;
  await c.store.put(keys.checkout(paymentIntentId), pending, { ttlSeconds: TTL.checkout });
  c.log.info('checkout_created', { paymentIntentId, amount, mock: c.config.mockPayments });
  return json({ clientSecret, paymentIntentId, amount });
}
