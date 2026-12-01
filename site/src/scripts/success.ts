// Success page: poll GET /api/license until the key is issued, then show it.
import { api, ApiError } from './api';

interface LicenseResponse {
  status: string;
  key?: string;
  deepLink?: string;
  email?: string;
}

const root = document.querySelector<HTMLElement>('[data-success]');
if (root) init(root);

function init(root: HTMLElement) {
  const API = root.dataset.api ?? '';
  const title = document.querySelector<HTMLElement>('[data-title]')!;
  const lede = document.querySelector<HTMLElement>('[data-lede]')!;
  const announce = root.querySelector<HTMLElement>('[data-announce]')!;
  const pendingText = root.querySelector<HTMLElement>('[data-pending-text]')!;
  const params = new URLSearchParams(location.search);
  const pi = params.get('payment_intent') ?? '';
  const secret = params.get('payment_intent_client_secret') ?? '';
  const redirectStatus = params.get('redirect_status');

  const copy: Record<string, [string, string]> = {
    pending: ['Developing your print…', 'Confirming your payment and cutting your license key. This usually takes a few seconds.'],
    issued: ['That’s a wrap.', 'Thanks for buying Dollyscope. Here’s your license key.'],
    processing: ['Payment processing.', 'Almost there.'],
    failed: ['Payment didn’t go through.', 'No license was issued for this attempt.'],
    invalid: ['Purchase not found.', 'We couldn’t match this link to a purchase.'],
    unreachable: ['Can’t reach the box office.', 'The license server didn’t answer.'],
  };

  function show(state: keyof typeof copy) {
    root.querySelectorAll<HTMLElement>('[data-state]').forEach((el) => (el.hidden = el.dataset.state !== state));
    title.textContent = copy[state][0];
    lede.textContent = copy[state][1];
    announce.textContent = `${copy[state][0]} ${copy[state][1]}`;
  }

  function issued(data: LicenseResponse) {
    const key = data.key ?? '';
    root.querySelector<HTMLElement>('[data-key]')!.textContent = key;
    root.querySelector<HTMLElement>('[data-email]')!.textContent = data.email ?? 'your email address';
    const activate = root.querySelector<HTMLAnchorElement>('[data-activate]')!;
    activate.href = data.deepLink || `dollyscope://activate?key=${encodeURIComponent(key)}`;
    const copyBtn = root.querySelector<HTMLButtonElement>('[data-copy]')!;
    const copyLabel = root.querySelector<HTMLElement>('[data-copy-label]')!;
    copyBtn.addEventListener('click', async () => {
      let ok = false;
      try {
        await navigator.clipboard.writeText(key);
        ok = true;
      } catch {
        const range = document.createRange();
        range.selectNodeContents(root.querySelector('[data-key]')!);
        const sel = window.getSelection();
        sel?.removeAllRanges();
        sel?.addRange(range);
        ok = document.execCommand?.('copy') ?? false;
      }
      copyLabel.textContent = ok ? 'Copied' : 'Press Ctrl+C / ⌘C';
      announce.textContent = ok ? 'License key copied to the clipboard.' : 'Key selected. Press Control C or Command C to copy.';
      window.setTimeout(() => (copyLabel.textContent = 'Copy key'), 2400);
    });
    show('issued');
  }

  if (!API) {
    show('unreachable');
    return;
  }
  if (!/^pi_/.test(pi) || !secret) {
    show('invalid');
    return;
  }

  const started = Date.now();
  let timer = 0;
  let networkFailures = 0;

  async function poll() {
    window.clearTimeout(timer);
    try {
      const { data } = await api<LicenseResponse>(
        API,
        `/api/license?payment_intent=${encodeURIComponent(pi)}&client_secret=${encodeURIComponent(secret)}`,
      );
      networkFailures = 0;
      switch (data.status) {
        case 'issued':
          issued(data);
          return;
        case 'processing':
          show('processing');
          return;
        case 'pending':
          break;
        default:
          // requires_payment_method, requires_action, requires_confirmation, requires_capture, canceled
          show('failed');
          return;
      }
    } catch (err) {
      if (err instanceof ApiError && (err.status === 403 || err.status === 404 || err.status === 400)) {
        show('invalid');
        return;
      }
      if (++networkFailures >= 4) {
        show('unreachable');
        return;
      }
    }
    const elapsed = Date.now() - started;
    if (elapsed > 60000) {
      pendingText.textContent =
        'This is taking longer than usual. Your key will also arrive by email, so it’s safe to close this page.';
    }
    if (elapsed < 5 * 60000) timer = window.setTimeout(poll, elapsed > 60000 ? 5000 : 2000);
  }

  if (redirectStatus === 'failed') {
    show('failed');
    return;
  }
  show('pending');
  poll();
  root.querySelector('[data-retry]')?.addEventListener('click', () => {
    networkFailures = 0;
    show('pending');
    poll();
  });
}
