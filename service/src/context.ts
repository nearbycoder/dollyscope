// Per-request context handed to every handler.

import type { Config } from './config.ts';
import type { EmailProvider } from './email.ts';
import { HttpError } from './http.ts';
import { createLicenseSigner, type LicenseSigner } from './license.ts';
import type { Logger } from './log.ts';
import type { Store } from './store.ts';
import type { StripeClient } from './stripe.ts';
import type { Env } from './types.ts';

export interface Context {
  request: Request;
  url: URL;
  env: Env;
  config: Config;
  store: Store;
  email: EmailProvider;
  /** null in mock mode (no Stripe calls at all). */
  stripe: StripeClient | null;
  /** Unix milliseconds. */
  now(): number;
  /** Runs work after the response is sent (Workers ctx.waitUntil). Errors are logged. */
  waitUntil(promise: Promise<unknown>): void;
  log: Logger;
  signer(): Promise<LicenseSigner>;
  /** Re-enters the app in-process; mock mode delivers its simulated webhook through this. */
  dispatch(request: Request): Promise<Response>;
}

const signerCache = new Map<string, Promise<LicenseSigner>>();

/** Imports LICENSE_PRIVATE_KEY once per isolate. */
export function signerFor(config: Config): Promise<LicenseSigner> {
  const value = config.licensePrivateKey;
  if (!value) return Promise.reject(new HttpError(503, 'not_configured', 'LICENSE_PRIVATE_KEY is not set.'));
  let pending = signerCache.get(value);
  if (!pending) {
    pending = createLicenseSigner(value);
    signerCache.set(value, pending);
    pending.catch(() => signerCache.delete(value));
  }
  return pending.catch(() => {
    throw new HttpError(503, 'not_configured', 'LICENSE_PRIVATE_KEY is not a base64 PKCS#8 Ed25519 private key.');
  });
}

/** Stands in when no KV binding is configured, so routes that need storage fail clearly. */
export const missingStore: Store = {
  get: () => Promise.reject(new HttpError(503, 'not_configured', 'The LICENSES KV binding is missing.')),
  put: () => Promise.reject(new HttpError(503, 'not_configured', 'The LICENSES KV binding is missing.')),
  delete: () => Promise.reject(new HttpError(503, 'not_configured', 'The LICENSES KV binding is missing.')),
  list: () => Promise.reject(new HttpError(503, 'not_configured', 'The LICENSES KV binding is missing.')),
};
