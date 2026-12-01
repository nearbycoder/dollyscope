# Payments and licensing

Dollyscope is a one-time purchase: $59 at launch, $89 regular (USD), with refunds within 14 days. A
small serverless service in [`service/`](service/) takes the payment through Stripe and issues an
Ed25519-signed license key. The app verifies that key offline in [`crates/licensing`](crates/licensing).
There are no accounts, and the app never calls a license server.

Nothing has to be deployed or signed up for during development. `npm run dev` in `service/` runs the
whole flow locally with mock payments. The HTTP contract the website uses is
[`service/API.md`](service/API.md).

## How it works

```
 Website (GitHub Pages)            License service (Worker)                    Stripe
 ──────────────────────            ────────────────────────                    ──────
 buy page ── GET /api/config ────▶ prices, publishable key
          ── POST /api/checkout ─▶ create PaymentIntent (amount, metadata) ──▶ PaymentIntent
          ◀── clientSecret ─────── store pending {sha256(client secret), email, name}
 Payment Element ── stripe.confirmPayment ───────────────────────────────────▶ charge
 success page ◀──────────────────── redirect ?payment_intent=…&payment_intent_client_secret=…
                                   ◀── POST /api/webhook payment_intent.succeeded (signed)
                                       verify signature → sign DS1 key → store → email it
 success page ── GET /api/license ▶ sha256(client secret) matches? → { key, deepLink }
 "Activate" ── dollyscope://activate?key=DS1… ──▶ app verifies offline with its embedded public key
```

1. The buy page reads `/api/config` (price, publishable key) and posts the customer's email and
   optional name to `/api/checkout`.
2. The service creates a Stripe PaymentIntent for the current price, with `metadata[product]=dollyscope`
   plus the email and name. It stores a pending record holding the SHA-256 of the PaymentIntent's
   client secret and returns the client secret.
3. The page confirms the payment with Stripe's Payment Element. Card data goes straight to Stripe and
   never reaches the service. Stripe redirects to the success page.
4. Stripe sends `payment_intent.succeeded` to `/api/webhook`. The service checks the `Stripe-Signature`
   header, signs a license key with the Ed25519 private key, stores it and emails it.
5. The success page polls `/api/license` with the PaymentIntent id and client secret. Holding the
   client secret proves the visitor made the purchase. The page shows the key and an "Activate" button
   pointing at `dollyscope://activate?key=…`. If the page polls before the webhook arrives, the service
   asks Stripe directly and issues the same key itself.
6. The app checks the signature offline against the public key compiled into it. Refunds are recorded
   (`charge.refunded`), but a key can't be revoked offline.

## License keys

Format v1. Any change here breaks shipped apps.

```
payload = UTF-8 JSON, exactly these fields in this order, no whitespace:
          {"v":1,"p":"dollyscope","id":"lic_<20 hex>","e":"<email>","n":"<name>","m":1,"t":<unix s>,"k":"standard"}
signed  = "DS1." + b64u(payload)
sig     = Ed25519(private key, ASCII bytes of signed)          (64 bytes)
key     = signed + "." + b64u(sig)
b64u    = base64url without padding (RFC 4648 §5)
```

| Field | Value |
|---|---|
| `v` | 1 |
| `p` | `"dollyscope"` |
| `id` | `lic_` + 20 lowercase hex characters |
| `e` | Email, trimmed and lowercased |
| `n` | Name or `""` |
| `m` | Major version covered: 1 |
| `t` | Issue time, unix seconds (integer) |
| `k` | `"standard"`, or `"test"` when the service runs on Stripe test keys or in mock mode |

- **Private key** (`LICENSE_PRIVATE_KEY`): base64 (standard) of the PKCS#8 DER Ed25519 private key.
- **Public key** (in the app): base64 (standard) of the raw 32-byte Ed25519 public key.
- **Verifier:** `crates/licensing/src/key.rs`. It strips whitespace and quotes and accepts a pasted deep link.
- **Test vectors:** `crates/licensing/tests/vectors.json` holds 3 valid and 5 invalid keys signed by
  a throwaway keypair. Regenerate with `cd service && npm run vectors`; the script uses the
  service's own signing code. All of them have been checked against `licensing::verify_with`.
- **Signing code:** `service/src/license.ts`.

**Issuance is deterministic.** The webhook and the success page's fallback can run at the same moment
in different Cloudflare locations, and Workers KV takes up to about 60 s to show a write in other
locations. To keep them from minting two different keys, the key is a pure function of the purchase:

- `id` = `lic_` + hex of the first 10 bytes of HMAC-SHA256(key = the PKCS#8 private key bytes,
  message = `dollyscope/license-id/v1:<PaymentIntent id>`). It is unguessable without the private key,
  like a random id, but stable.
- `t` = the PaymentIntent's `created` time (when checkout started, normally seconds or minutes before
  the payment succeeds).
- Ed25519 signatures are deterministic.

So redeliveries, retries and both paths always produce the byte-identical key.

**Test keys.** `"k":"test"` marks keys minted with Stripe test keys or in mock mode. App builds without
`DOLLYSCOPE_LICENSE_PUBKEY` embed the committed test public key (`keys/license-test.pub`). Release
builds should refuse `k = "test"`; `crates/licensing` currently accepts any kind.

## Configuration

Workers puts plain settings in `[vars]` in `service/wrangler.toml` and secrets in
`npx wrangler secret put`. Locally everything goes in `service/.dev.vars` (gitignored; template
`service/.dev.vars.example`).

| Variable | Required | Default | Purpose |
|---|---|---|---|
| `STRIPE_SECRET_KEY` | yes, unless mock | none | **Secret.** `sk_live_`/`sk_test_`, or a restricted key (`rk_live_`/`rk_test_`) with PaymentIntents: Write. A `_test_` key turns on test mode. |
| `STRIPE_PUBLISHABLE_KEY` | yes, unless mock | none | `pk_live_`/`pk_test_`, returned by `/api/config` for Stripe.js. Must be the same mode as the secret key. |
| `STRIPE_WEBHOOK_SECRET` | yes, unless mock | built-in value in mock mode | **Secret.** The `whsec_…` signing secret of the webhook endpoint. |
| `STRIPE_API_BASE` | no | `https://api.stripe.com` | Stripe API origin. The tests point it at stripe-mock (`http://127.0.0.1:4112`). |
| `LICENSE_PRIVATE_KEY` | yes | none | **Secret.** Base64 PKCS#8 DER Ed25519 key (a PEM block is accepted too). |
| `LAUNCH_PRICING` | no | `true` | `true` charges `PRICE_LAUNCH_CENTS`; `false` charges `PRICE_REGULAR_CENTS`. |
| `PRICE_LAUNCH_CENTS` | no | `5900` | Integer cents, at least 50. |
| `PRICE_REGULAR_CENTS` | no | `8900` | Integer cents, at least 50. |
| `SITE_ORIGIN` | no | `https://nearbycoder.github.io` | Origin(s) allowed by CORS, comma-separated. Scheme and host only; a path is ignored, so the default covers `/dollyscope-site/`. `http://localhost:4100` and `http://127.0.0.1:4100` are added in test and mock mode. |
| `EMAIL_PROVIDER` | no | `console` | `console` prints emails instead of sending them. `resend` sends through Resend. |
| `RESEND_API_KEY` | with `resend` | none | **Secret.** Resend API key. |
| `EMAIL_FROM` | with `resend` | `Dollyscope <licenses@example.com>` | Sender, e.g. `Dollyscope <licenses@yourdomain.com>`, on a domain verified in Resend. Replies (refund requests) go here. |
| `MOCK_PAYMENTS` | no | off | `1`: no Stripe. Checkouts are faked and finished with `POST /api/dev/simulate-payment`. **Never set on a deployed worker.** It is refused when a live Stripe key is configured. |
| `LICENSES` | yes when deployed | none | Workers KV namespace binding, set in `wrangler.toml`, not a variable. Without it, mock mode uses an in-memory store and real mode answers `503 not_configured`. |

When settings are missing or contradictory, `/api/checkout` refuses with `503 not_configured`, so no
payment can be taken that the service can't fulfil. The local server prints the problems at startup.

## Stripe setup (later, when you're ready)

1. **Account.** Create a Stripe account. Live mode needs activation: business details and a bank
   account. Test mode works right away.
2. **Product (optional).** Create a product "Dollyscope" with two one-time prices, $59 (launch) and
   $89 (regular). The service charges the amounts from `PRICE_LAUNCH_CENTS` / `PRICE_REGULAR_CENTS`
   on each PaymentIntent, so these Price objects are only for dashboard reporting. Switch prices with
   `LAUNCH_PRICING`.
3. **Payment methods.** Settings → Payment methods. PaymentIntents are created with
   `automatic_payment_methods[enabled]=true`, so whatever you enable (cards, Apple Pay, Google Pay,
   Link, …) appears in the Payment Element. Delayed methods such as bank debits leave the payment in
   `processing`; the key is issued and emailed when it succeeds.
4. **API keys.** Developers → API keys. Use the secret key, or better, a restricted key with
   PaymentIntents: Write (the only Stripe resource the service touches). Copy the publishable key too.
5. **Webhook.** Developers → Webhooks → add an endpoint (event destination) at
   `https://<worker host>/api/webhook` with the events `payment_intent.succeeded`, `charge.refunded`
   and `payment_intent.canceled`. Copy its signing secret (`whsec_…`) into `STRIPE_WEBHOOK_SECRET`.
   Test mode and live mode each need their own endpoint and secret. Any current API version works:
   the service reads only long-stable fields.
6. **Receipts.** The service sets `receipt_email`, so Stripe emails a receipt in live mode. You can
   customize it under Settings → Emails / Branding.
7. **Try test mode first.** Run a staging worker with `sk_test_`/`pk_test_` keys and the **dev**
   signing key, and pay with card `4242 4242 4242 4242`.

## Signing keys

**Development.** `keys/license-test.pub` (committed) and `.dev-keys/license-test.private.b64`
(gitignored) come from `node scripts/license-keygen.mjs --dev`. `npm run dev` signs with that private
key, and app builds without `DOLLYSCOPE_LICENSE_PUBKEY` embed that public key.

**Production.**

1. On a machine you trust, from the repo root, run `node scripts/license-keygen.mjs`. It writes the
   private key to `.dev-keys/license-private.b64` (mode 600, never printed; choose a location with
   `--out <file>`) and prints the public key (add `--pub-out <file>` to save it). It refuses to
   overwrite an existing key unless you pass `--force`.
2. Put the private key **only** into the host's secret store:
   `cd service && npx wrangler secret put LICENSE_PRIVATE_KEY < ../.dev-keys/license-private.b64`
3. Put the public key into the app build: set the CI variable `DOLLYSCOPE_LICENSE_PUBKEY` (read by
   `crates/licensing/build.rs`) to the printed base64 value.
4. Keep an offline backup (password manager or encrypted drive), then delete the local file. Never
   commit it. `.dev-keys/` is gitignored.
5. Never give the production private key to a test-mode or mock deployment. Those mint keys for free
   test payments, and they would verify in release builds. Staging uses the dev key.

**Rotation.** Keys signed by an old private key stop verifying in app builds that embed only the new
public key. To rotate without locking out existing customers, the app must embed and accept both
public keys (`crates/licensing` holds one today). Only rotate if the private key leaks. Even then,
every key minted with it stays valid in builds that still trust the old public key.

## Deploy (Cloudflare Workers)

You need a Cloudflare account; the free plan covers Workers and KV. Run `npx wrangler login` once (or
set `CLOUDFLARE_API_TOKEN`). Then, from `service/`:

```sh
npm ci
npx wrangler kv namespace create LICENSES        # paste the printed id into wrangler.toml
# edit [vars] in wrangler.toml if needed: SITE_ORIGIN, LAUNCH_PRICING, EMAIL_PROVIDER, EMAIL_FROM
npx wrangler secret put STRIPE_SECRET_KEY
npx wrangler secret put STRIPE_PUBLISHABLE_KEY
npx wrangler secret put LICENSE_PRIVATE_KEY < ../.dev-keys/license-private.b64
npx wrangler secret put RESEND_API_KEY           # if EMAIL_PROVIDER = "resend"
npx wrangler deploy                              # prints https://dollyscope-license.<subdomain>.workers.dev
# create the Stripe webhook for <that URL>/api/webhook, then:
npx wrangler secret put STRIPE_WEBHOOK_SECRET    # takes effect immediately
curl https://dollyscope-license.<subdomain>.workers.dev/api/config
```

Until every secret is in place, `/api/checkout` answers `503 not_configured`. After this,
redeploying is `npx wrangler deploy` (or `npm run deploy`). `npm run deploy:dry-run` bundles without
uploading and needs no login. Build the site with `PUBLIC_API_BASE=<worker URL>`.

To watch logs, run `npx wrangler tail` or open Workers Logs in the dashboard (`[observability]` is on).
A custom domain (for example `api.dollyscope.com`) can be added under the Worker's Settings → Domains &
Routes. If you add one, update the webhook URL and `PUBLIC_API_BASE`.

## Run locally

```sh
cd service
npm install
npm run dev    # http://localhost:4110, mock payments, in-memory store, emails printed to the terminal
```

`service/.dev.vars` (gitignored) already contains `MOCK_PAYMENTS=1` and the dev signing key. The whole
flow with curl:

```sh
curl -s localhost:4110/api/checkout -H 'Content-Type: application/json' -d '{"email":"ada@example.com","name":"Ada"}'
# {"clientSecret":"pi_mock_…_secret_…","paymentIntentId":"pi_mock_…","amount":5900}
curl -s localhost:4110/api/dev/simulate-payment -H 'Content-Type: application/json' \
  -d '{"paymentIntentId":"pi_mock_…","clientSecret":"pi_mock_…_secret_…"}'
curl -s 'localhost:4110/api/license?payment_intent=pi_mock_…&client_secret=pi_mock_…_secret_…'
# {"status":"issued","key":"DS1.…","deepLink":"dollyscope://activate?key=DS1.…","email":"ada@example.com"}
```

The site's dev server (port 4100) talks to `http://localhost:4110` by default, and CORS allows it in
mock and test mode. Use ports 4100–4199 only: 4110 for `npm run dev`, 4111 and 4119 for
`npx wrangler dev`, 4112 for stripe-mock and 4113 for the tests' own server.

**Real Stripe test mode, once you have an account.** In `.dev.vars`, set `MOCK_PAYMENTS=0` plus your
`sk_test_`/`pk_test_` keys. Run `stripe listen --forward-to localhost:4110/api/webhook` (Stripe CLI);
it prints a `whsec_…` value to use as `STRIPE_WEBHOOK_SECRET`. Pay with `4242 4242 4242 4242`.

`npx wrangler dev` also works. It runs the Worker in local workerd on :4111 with simulated KV and
reads the same `.dev.vars`.

## Tests

```sh
cd service
npm test            # vitest: downloads stripe-mock 0.206.0 into .tools/ on first run (SHA-256 pinned), runs it on :4112
npm run typecheck   # worker code against Web-only types (any Node API is a type error); tests against Node types
npm run build       # dist/worker.js via esbuild for workerd, failing on any Node built-in
npm run vectors     # regenerate crates/licensing/tests/vectors.json with a fresh throwaway key
```

The suite covers:

- **Webhook signature:** good, wrong secret, modified body, stale and future timestamps, several
  `v1`s, malformed headers, raw-body handling. Signatures are cross-checked with `node:crypto`.
- **Checkout:** against stripe-mock (which validates requests against Stripe's OpenAPI spec): form
  fields, `Idempotency-Key`, both prices, validation, Stripe errors, refusal when misconfigured.
- **Webhook flow:** issue, store, email; idempotent redelivery; email retry; refunds (full, partial,
  and before the success event); cancellations; other products; unknown events.
- **`/api/license`:** auth by client-secret hash (good, wrong, expired checkout record), pending and
  processing, Stripe unreachable, the fallback issuing exactly the key the webhook issues.
- **Recovery:** always 202, refunded keys left out, 5/email/hour and 20/IP/hour limits.
- **Mock mode:** end to end; the dev endpoint is absent otherwise.
- **Key format:** byte-exact payload, signatures verified with `node:crypto`, vectors file,
  dev keypair consistency.
- **CORS and origin policy, routing, error shape.**
- **Portability:** the esbuild bundle has no Node built-ins; the bundled worker runs a full purchase
  in a sandbox with only Web APIs and a KV-shaped store; `wrangler deploy --dry-run` succeeds without
  a login.
- **Local server:** the Node adapter, over real HTTP.

## Email

- `console` (default) prints each message to the log and sends nothing. It suits local dev and tests,
  not production.
- `resend` sends through `POST https://api.resend.com/emails`. Verify your domain in Resend (SPF/DKIM)
  and set `EMAIL_FROM` to an address on it that you read: the license email tells customers to reply
  for a refund. License emails carry an `Idempotency-Key`, so a webhook retry can't send the same
  email twice within Resend's 24-hour window.
- To use something else (Postmark, SES, SendGrid, Mailgun; all have HTTPS APIs that work from
  Workers), implement `EmailProvider` (`send({ to, subject, text, html })`) in `service/src/email.ts`
  and select it in `service/src/app.ts`.

The templates are `licenseEmail` and `recoveryEmail` in `service/src/email.ts`. Each has a plain-text
and a simple HTML version. The license email contains the key, the deep link, the download link
(`https://nearbycoder.github.io/dollyscope-site/download/`) and the 14-day refund line. Many mail
clients strip `dollyscope://` links, so the key is always shown as text as well.

## Data kept

| KV key | Value | Lifetime |
|---|---|---|
| `checkout:<pi>` | Pending checkout: email, name, client-secret hash, amount | 30 days |
| `license:<pi>` | License record: key, id, email, name, status (`active`/`refunded`/`canceled`), email delivery state | Kept |
| `email:<sha256(email)>:<pi>` | Index for recovery | Kept |
| `void:<pi>` | Refund or cancellation that arrived before the license | 180 days |
| `rl:<scope>:<hash>:<hour>` | Rate-limit counter (hashed email or IP) | About 1 hour |

The personal data held is email and name. Card data never touches the service. Mention this in the
privacy policy. To look up a record for support:
`npx wrangler kv key get --binding LICENSES --remote "license:pi_…"`.

**Refunds.** Refund the payment in the Stripe Dashboard. `charge.refunded` marks the license
`refunded`, and recovery emails skip it from then on. The key keeps working offline; that's the
trade-off of offline licensing.

## Other hosts

The service is one handler, `createApp().fetch(request, env, ctx)` in `service/src/app.ts`. It is
written against standard `Request`/`Response`, `fetch` and WebCrypto, with no Node APIs, so it fits any
fetch-style platform. Supply the settings as `env` and a `Store` (get, put, delete, list by prefix).

- **Deno Deploy:** `Deno.serve((req) => app.fetch(req, env, { waitUntil }))`, with a Deno KV `Store`.
- **Vercel Edge Functions / Netlify Edge Functions:** export a handler that calls `app.fetch`; back
  the `Store` with Upstash Redis, Vercel KV or Netlify Blobs over their HTTP APIs.
- **A Node server:** `service/scripts/serve-local.mjs` is already a `node:http` adapter. Swap
  `MemoryStore` for a persistent store.

## Going-live checklist

- [ ] Stripe account activated for live payments (business details, bank account).
- [ ] Payment methods chosen (Settings → Payment methods).
- [ ] Sales tax/VAT decided: the service charges a flat amount and calculates no tax (options: Stripe
      Tax, or a merchant of record).
- [ ] Production signing keypair generated with `scripts/license-keygen.mjs`; private key stored only
      as the Worker secret plus an offline backup; local copy deleted.
- [ ] Release builds embed it: `DOLLYSCOPE_LICENSE_PUBKEY` set in CI, and a release build refuses
      `k = "test"` keys.
- [ ] KV namespace created and its id in `wrangler.toml`.
- [ ] Secrets set: `STRIPE_SECRET_KEY` (`sk_live_`/`rk_live_`), `STRIPE_PUBLISHABLE_KEY`
      (`pk_live_`), `STRIPE_WEBHOOK_SECRET` (from the **live** endpoint), `LICENSE_PRIVATE_KEY`,
      `RESEND_API_KEY`.
- [ ] `EMAIL_PROVIDER = "resend"`, and `EMAIL_FROM` on a verified domain with an inbox someone reads.
- [ ] `SITE_ORIGIN` matches the site; `LAUNCH_PRICING` and the prices are what you want;
      `MOCK_PAYMENTS` not set.
- [ ] Live webhook endpoint subscribed to `payment_intent.succeeded`, `charge.refunded` and
      `payment_intent.canceled`.
- [ ] `curl https://<host>/api/config` shows `"testMode":false,"mockPayments":false` and the live
      publishable key.
- [ ] Site built with `PUBLIC_API_BASE=https://<host>`.
- [ ] One real purchase with your own card. The key shows on the success page, the email arrives, the
      deep link and the pasted key both activate a **release** build, and recovery resends it. Then
      refund it and check the record says `refunded`.
- [ ] During launch, watch `npx wrangler tail` and Stripe's webhook delivery page.
- [ ] Optional: a Cloudflare rate-limiting rule on `/api/checkout`, and Stripe Radar rules against
      card testing.
