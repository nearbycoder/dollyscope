// The host-agnostic request handler: routing, CORS, errors and dependency wiring.
// Workers use it via src/index.ts; the local Node server and tests call createApp().

import { loadConfig, type Config } from './config.ts';
import { missingStore, signerFor, type Context } from './context.ts';
import { ConsoleEmailProvider, ResendEmailProvider, type EmailProvider } from './email.ts';
import { handleCheckout } from './handlers/checkout.ts';
import { handleSimulatePayment } from './handlers/dev.ts';
import { handleLicense } from './handlers/license.ts';
import { handleConfig, handleHealth } from './handlers/meta.ts';
import { handleRecover } from './handlers/recover.ts';
import { handleWebhook } from './handlers/webhook.ts';
import { corsHeaders, errorResponse, HttpError, isAllowedOrigin, PREFLIGHT_HEADERS, withHeaders } from './http.ts';
import { consoleLogger, errorMessage, type Logger } from './log.ts';
import { KvStore, MemoryStore, type Store } from './store.ts';
import { createStripeClient } from './stripe.ts';
import type { Env, ExecutionContextLike, FetchLike } from './types.ts';

export interface AppOptions {
  /** Default: Workers KV from the LICENSES binding; in mock mode without KV, an in-memory store. */
  store?: Store;
  /** Default: chosen by EMAIL_PROVIDER. */
  email?: EmailProvider;
  /** Used for Stripe and Resend calls. Default: global fetch. */
  fetch?: FetchLike;
  /** Unix ms clock. Default: Date.now. */
  now?: () => number;
  log?: Logger;
}

export interface App {
  fetch(request: Request, env: Env, ctx?: ExecutionContextLike): Promise<Response>;
}

type Handler = (c: Context) => Response | Promise<Response>;

interface Route {
  method: 'GET' | 'POST';
  handler: Handler;
  /** Exists only when MOCK_PAYMENTS=1; a plain 404 otherwise. */
  mockOnly?: boolean;
  /** Server-to-server: no Origin check. */
  skipOriginCheck?: boolean;
}

const ROUTES: Record<string, Route> = {
  '/api/health': { method: 'GET', handler: handleHealth },
  '/api/config': { method: 'GET', handler: handleConfig },
  '/api/checkout': { method: 'POST', handler: handleCheckout },
  '/api/webhook': { method: 'POST', handler: handleWebhook, skipOriginCheck: true },
  '/api/license': { method: 'GET', handler: handleLicense },
  '/api/recover': { method: 'POST', handler: handleRecover },
  '/api/dev/simulate-payment': { method: 'POST', handler: handleSimulatePayment, mockOnly: true },
};

class MisconfiguredEmailProvider implements EmailProvider {
  readonly name = 'misconfigured';
  async send(): Promise<void> {
    throw new Error('EMAIL_PROVIDER=resend needs RESEND_API_KEY and EMAIL_FROM');
  }
}

export function createApp(options: AppOptions = {}): App {
  const now = options.now ?? (() => Date.now());
  // Wrapped so Workers never sees a detached `fetch` (avoids "Illegal invocation").
  const fetchFn: FetchLike = options.fetch ?? ((input, init) => fetch(input, init));
  const log = options.log ?? consoleLogger;
  let isolateStore: MemoryStore | null = null;

  function storeFor(env: Env, config: Config): Store {
    if (options.store) return options.store;
    if (env.LICENSES) return new KvStore(env.LICENSES);
    if (config.mockPayments) return (isolateStore ??= new MemoryStore(now));
    return missingStore;
  }

  function emailFor(config: Config): EmailProvider {
    if (options.email) return options.email;
    if (config.emailProvider === 'resend') {
      if (!config.resendApiKey || config.emailFrom === '') return new MisconfiguredEmailProvider();
      return new ResendEmailProvider({ apiKey: config.resendApiKey, from: config.emailFrom, fetch: fetchFn });
    }
    return new ConsoleEmailProvider({ from: config.emailFrom });
  }

  async function handle(request: Request, env: Env, ctx: ExecutionContextLike): Promise<Response> {
    const config = loadConfig(env);
    const url = new URL(request.url);
    const origin = request.headers.get('Origin');
    const cors = corsHeaders(origin, config);
    try {
      const route = Object.hasOwn(ROUTES, url.pathname) ? ROUTES[url.pathname] : undefined;
      if (!route || (route.mockOnly && !config.mockPayments)) throw new HttpError(404, 'not_found', 'Not found.');

      if (request.method === 'OPTIONS') {
        if (!isAllowedOrigin(origin, config)) throw new HttpError(403, 'origin_not_allowed', 'This origin may not call the license API.');
        return new Response(null, { status: 204, headers: { ...cors, ...PREFLIGHT_HEADERS } });
      }
      // Browsers always send Origin on cross-origin requests and POSTs; refusing unknown
      // origins outright (not just withholding CORS headers) stops cross-site form posts.
      if (origin !== null && !route.skipOriginCheck && !isAllowedOrigin(origin, config)) {
        throw new HttpError(403, 'origin_not_allowed', 'This origin may not call the license API.');
      }
      if (request.method !== route.method) {
        return errorResponse(405, 'method_not_allowed', `Use ${route.method}.`, { ...cors, Allow: `${route.method}, OPTIONS` });
      }

      const c: Context = {
        request,
        url,
        env,
        config,
        store: storeFor(env, config),
        email: emailFor(config),
        stripe:
          config.mockPayments || !config.stripeSecretKey
            ? null
            : createStripeClient({ secretKey: config.stripeSecretKey, apiBase: config.stripeApiBase, fetch: fetchFn }),
        now,
        waitUntil: (promise) =>
          ctx.waitUntil(promise.catch((err) => log.error('background_task_failed', { path: url.pathname, error: errorMessage(err) }))),
        log,
        signer: () => signerFor(config),
        dispatch: (inner) => handle(inner, env, ctx),
      };
      return withHeaders(await route.handler(c), cors);
    } catch (err) {
      if (err instanceof HttpError) return errorResponse(err.status, err.code, err.message, cors);
      log.error('unhandled_error', { path: url.pathname, error: err instanceof Error ? (err.stack ?? err.message) : String(err) });
      return errorResponse(500, 'internal_error', 'Something went wrong. Please try again.', cors);
    }
  }

  return {
    fetch(request, env, ctx) {
      return handle(request, env, ctx ?? { waitUntil: () => {} });
    },
  };
}
