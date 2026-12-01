// Runs stripe-mock (github.com/stripe/stripe-mock, MIT) on port 4112 for the whole run.

import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';

import { ensureStripeMock } from '../scripts/fetch-stripe-mock.mjs';

export const STRIPE_MOCK_PORT = 4112;
const url = `http://127.0.0.1:${STRIPE_MOCK_PORT}`;

async function stripeMockIsUp(): Promise<boolean> {
  try {
    const res = await fetch(`${url}/v1/payment_intents/pi_probe`, {
      headers: { Authorization: 'Bearer sk_test_123' },
      signal: AbortSignal.timeout(1000),
    });
    return res.headers.has('stripe-mock-version');
  } catch {
    return false;
  }
}

export default async function setup(): Promise<(() => Promise<void>) | void> {
  // Reuse one that is already running (e.g. started by hand in another terminal).
  if (await stripeMockIsUp()) return;

  const bin = await ensureStripeMock({ quiet: true });
  const child: ChildProcess = spawn(bin, ['-http-port', String(STRIPE_MOCK_PORT)], { stdio: ['ignore', 'pipe', 'pipe'] });
  let output = '';
  child.stdout?.on('data', (d) => (output += d));
  child.stderr?.on('data', (d) => (output += d));

  const deadline = Date.now() + 20_000;
  while (!(await stripeMockIsUp())) {
    if (child.exitCode !== null || Date.now() > deadline) {
      child.kill();
      throw new Error(`stripe-mock did not start on port ${STRIPE_MOCK_PORT}:\n${output}`);
    }
    await new Promise((r) => setTimeout(r, 100));
  }

  return async () => {
    if (child.exitCode === null) {
      child.kill('SIGTERM');
      await once(child, 'exit');
    }
  };
}
