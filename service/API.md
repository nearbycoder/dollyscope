# Dollyscope license service: HTTP API

The contract the website's buy, success and recover pages build against. Architecture,
configuration and deployment are in [`../PAYMENTS.md`](../PAYMENTS.md).

**Base URL**

| Where | URL |
|---|---|
| Local (`npm run dev` in `service/`) | `http://localhost:4110` |
| Deployed (Cloudflare Workers) | `https://dollyscope-license.<account>.workers.dev`, or a custom domain |

## Conventions

- Request and response bodies are JSON (UTF-8). Send `Content-Type: application/json` on POSTs.
- Every response has `Content-Type: application/json; charset=utf-8` and `Cache-Control: no-store`.
- Every error has this shape (the codes are listed per endpoint and in [Error codes](#error-codes)):

  ```json
  { "error": { "code": "invalid_email", "message": "Enter a valid email address." } }
  ```

  `code` is stable and meant for programs. `message` is plain English and may change.
- Amounts are integer cents. Currency is always `"usd"`.

### CORS and origins

- Allowed origins are `SITE_ORIGIN` (default `https://nearbycoder.github.io`). In test or mock mode
  (Stripe `sk_test_`/`rk_test_` key, or `MOCK_PAYMENTS=1`) `http://localhost:4100` and
  `http://127.0.0.1:4100` are allowed as well.
- For an allowed origin, responses carry `Access-Control-Allow-Origin: <origin>`,
  `Access-Control-Expose-Headers: Retry-After` and `Vary: Origin`.
  Preflight (`OPTIONS`) answers `204` with `Access-Control-Allow-Methods: GET, POST, OPTIONS`,
  `Access-Control-Allow-Headers: Content-Type`, `Access-Control-Max-Age: 86400`.
- A request whose `Origin` header is present but not allowed gets `403 origin_not_allowed`, preflight
  included. `/api/webhook` is exempt from this check. Requests without an `Origin` header (curl,
  servers) are accepted.

### Rules that apply to every endpoint

| Status | `code` | When |
|---|---|---|
| 404 | `not_found` | Unknown path (and `/api/dev/*` when mock mode is off) |
| 405 | `method_not_allowed` | Wrong method; the `Allow` header lists the right one |
| 403 | `origin_not_allowed` | `Origin` header present and not allowed |
| 413 | `payload_too_large` | Body too large (16 KiB for JSON endpoints, 1 MiB for the webhook) |
| 500 | `internal_error` | Unexpected failure |
| 503 | `not_configured` | The server is missing settings (see the message) |

---

## `GET /api/health`

`200`

```json
{ "ok": true }
```

## `GET /api/config`

What the buy page needs before it shows a price or loads Stripe.js.

`200`

```json
{
  "publishableKey": "pk_test_51...",
  "currency": "usd",
  "launchPriceCents": 5900,
  "regularPriceCents": 8900,
  "launchPricing": true,
  "testMode": true,
  "mockPayments": false
}
```

| Field | Meaning |
|---|---|
| `publishableKey` | Stripe publishable key for `Stripe(publishableKey)`. `""` in mock mode unless one is configured. |
| `currency` | Always `"usd"`. |
| `launchPriceCents` / `regularPriceCents` | The two prices (defaults 5900 and 8900). |
| `launchPricing` | `true`: a checkout charges `launchPriceCents`; `false`: `regularPriceCents`. |
| `testMode` | Stripe test keys or mock mode. Keys issued in test mode have `"k":"test"`. Show a "test mode" notice. |
| `mockPayments` | `MOCK_PAYMENTS=1`: no Stripe at all. Don't load Stripe.js; finish checkouts with `POST /api/dev/simulate-payment`. |

## `POST /api/checkout`

Creates a Stripe PaymentIntent for one license and returns its client secret.

Request:

```json
{ "email": "ada@example.com", "name": "Ada Lovelace" }
```

| Field | Rules |
|---|---|
| `email` | Required. Trimmed and lowercased on the server. It becomes the license email and the Stripe receipt email. |
| `name` | Optional (`string`, `null` or omitted). Control characters become spaces, runs of whitespace collapse, at most 100 characters. It is printed in the license; `""` if absent. |

`200`

```json
{ "clientSecret": "pi_3Q..._secret_...", "paymentIntentId": "pi_3Q...", "amount": 5900 }
```

| Status | `code` | When |
|---|---|---|
| 400 | `invalid_json` | Body is not a JSON object |
| 400 | `invalid_email` | Missing or implausible email (also when Stripe rejects it) |
| 400 | `invalid_name` | `name` is not a string or is longer than 100 characters |
| 502 | `payment_provider_error` | Stripe failed; safe to retry |
| 503 | `not_configured` | Server misconfigured; no payment is taken |

What the page does next:

- **Stripe (normal):** `stripe.elements({ clientSecret })`, mount the Payment Element, then
  `stripe.confirmPayment({ elements, confirmParams: { return_url: "<site>/success/" } })`. Stripe
  redirects to `return_url` with `?payment_intent=pi_…&payment_intent_client_secret=pi_…_secret_…&redirect_status=…`.
  If you pass `redirect: "if_required"`, card payments can finish without a redirect. In that case
  navigate to the success page yourself with the same two values.
- **Mock (`mockPayments: true`):** skip Stripe.js. Call `POST /api/dev/simulate-payment` with
  `{ paymentIntentId, clientSecret }`, then open the success page with
  `?payment_intent=<paymentIntentId>&payment_intent_client_secret=<clientSecret>`.

## `GET /api/license?payment_intent=pi_…&client_secret=…`

The success page polls this. `client_secret` is the PaymentIntent client secret: the
`payment_intent_client_secret` value from Stripe's redirect, or `clientSecret` from the checkout
response. The server compares its SHA-256 with the hash stored at checkout, so no account or
cookie is involved.

`200`: issued.

```json
{
  "status": "issued",
  "key": "DS1.eyJ2IjoxLCJwIjoiZG9sbHlzY29wZSIs....Mq1bmG2x...",
  "deepLink": "dollyscope://activate?key=DS1.eyJ2IjoxLCJwIjoiZG9sbHlzY29wZSIs....Mq1bmG2x...",
  "email": "ada@example.com"
}
```

`deepLink` is `"dollyscope://activate?key=" + encodeURIComponent(key)`. Show the key (with a copy
button), an "Activate Dollyscope" button pointing at `deepLink`, and a download link. The same key is
emailed to `email`.

`202`: not issued yet. The header `Retry-After: 2` is set.

```json
{ "status": "pending" }
```

| `status` | Meaning | Suggested UI |
|---|---|---|
| `pending` | Paid or paying; the webhook hasn't landed or Stripe was unreachable. Mock mode before simulate-payment. | Keep polling every 2 s. After about 60 s, say the key will arrive by email. |
| `processing` | Delayed payment method (for example a bank debit). | "Payment processing. We'll email your key when it clears." You may stop polling. |
| `requires_payment_method` | The payment failed or never happened. | "Payment didn't go through", with a link back to the buy page. |
| `requires_action`, `requires_confirmation`, `requires_capture`, `canceled` | Other PaymentIntent states, passed through as-is. | Treat like `requires_payment_method`. |

| Status | `code` | When |
|---|---|---|
| 400 | `invalid_request` | `payment_intent` missing or not `pi_…`, or `client_secret` missing |
| 403 | `forbidden` | `client_secret` doesn't match this payment |
| 404 | `not_found` | No checkout is known for this `payment_intent` |

If the success page loads before the webhook has arrived, the server asks Stripe for the
PaymentIntent. If it has succeeded, the server issues the license on the spot. The key is the same one
the webhook issues, so polling can't produce two different keys.

## `POST /api/recover`

Emails every license bought with an address.

Request:

```json
{ "email": "ada@example.com" }
```

The answer is always `202`, whatever the body, whether the address has licenses and whether a
rate limit applies:

```json
{ "ok": true }
```

The lookup and the email happen after the response, so neither the body nor the timing reveals
whether an address has a license. Refunded licenses are left out. The limits are 5 requests per email
address per hour and 20 per IP address per hour. Requests over a limit are dropped without telling
the caller. Only the generic origin, method and path rules above can produce a different status.

## `POST /api/webhook` (Stripe only)

Stripe calls this. Browsers never do. The body must be the raw event, signed in `Stripe-Signature` with
`STRIPE_WEBHOOK_SECRET` (any matching `v1`, timestamp within 300 s).

| Event | Effect |
|---|---|
| `payment_intent.succeeded` with `metadata.product = "dollyscope"` | Issue the license (idempotent per PaymentIntent), store it, email it |
| `charge.refunded` | Mark the license `refunded` (full refund) or record `amountRefunded` (partial). Keys can't be revoked offline; refunded licenses are left out of recovery emails. |
| `payment_intent.canceled` | Mark it `canceled` |
| anything else | `200 {"received":true,"ignored":true}` |

| Status | Body or `code` | Stripe's view |
|---|---|---|
| 200 | `{"received":true,...}` | Delivered |
| 400 | `invalid_signature`, `invalid_payload` | Failed; Stripe retries |
| 422 | `missing_email` | A Dollyscope payment without an email: needs a human; Stripe retries and flags the endpoint |
| 500 | `email_failed` | License stored, email failed; the retry sends the same key |
| 503 | `not_configured` | Server misconfigured |

## `POST /api/dev/simulate-payment` (mock mode only)

Only when `MOCK_PAYMENTS=1`; otherwise `404 not_found` for every method. It plays Stripe. It builds a
`payment_intent.succeeded` event for a mock checkout, signs it with the webhook secret the way Stripe
does, and passes it through `/api/webhook`. The local flow therefore goes checkout, signed webhook,
key, with no Stripe account.

Request:

```json
{ "paymentIntentId": "pi_mock_...", "clientSecret": "pi_mock_..._secret_..." }
```

`200`

```json
{ "ok": true, "paymentIntentId": "pi_mock_...", "eventId": "evt_mock_...", "webhookStatus": 200 }
```

| Status | `code` | When |
|---|---|---|
| 400 | `invalid_request` / `invalid_json` | Missing fields or bad JSON |
| 403 | `forbidden` | `clientSecret` doesn't match |
| 404 | `not_found` | Unknown checkout, or mock mode off |
| 502 | `webhook_failed` | The simulated webhook was rejected (the message has details) |

## Error codes

| `code` | Status | Endpoints |
|---|---|---|
| `invalid_json` | 400 | checkout, simulate-payment |
| `invalid_email` | 400 | checkout |
| `invalid_name` | 400 | checkout |
| `invalid_request` | 400 | license, simulate-payment |
| `invalid_signature` | 400 | webhook |
| `invalid_payload` | 400 | webhook |
| `forbidden` | 403 | license, simulate-payment |
| `origin_not_allowed` | 403 | any except webhook |
| `not_found` | 404 | any |
| `method_not_allowed` | 405 | any |
| `payload_too_large` | 413 | checkout, simulate-payment, webhook |
| `missing_email` | 422 | webhook |
| `internal_error` | 500 | any |
| `email_failed` | 500 | webhook |
| `payment_provider_error` | 502 | checkout |
| `webhook_failed` | 502 | simulate-payment |
| `not_configured` | 503 | checkout, webhook, license, simulate-payment |

## License key (for display)

`DS1.<base64url payload>.<base64url Ed25519 signature>`: one line, roughly 250 to 450 characters, only
`A–Z a–z 0–9 - _ .`. Show it in a monospace block that wraps anywhere (`word-break: break-all`). The
app verifies it offline. The full format is in `PAYMENTS.md`.
