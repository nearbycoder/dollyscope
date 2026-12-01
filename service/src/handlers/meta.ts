// GET /api/health and GET /api/config.

import { CURRENCY } from '../config.ts';
import type { Context } from '../context.ts';
import { json } from '../http.ts';

export function handleHealth(): Response {
  return json({ ok: true });
}

export function handleConfig(c: Context): Response {
  const { config } = c;
  return json({
    publishableKey: config.stripePublishableKey,
    currency: CURRENCY,
    launchPriceCents: config.launchPriceCents,
    regularPriceCents: config.regularPriceCents,
    launchPricing: config.launchPricing,
    testMode: config.testMode,
    mockPayments: config.mockPayments,
  });
}
