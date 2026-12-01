// Checkout: GET /api/config → details → POST /api/checkout → Stripe Payment Element (or the mock
// form when the service runs without Stripe) → confirmPayment → /buy/success/.
import { api, ApiError, formatMoney } from './api';

interface Config {
  publishableKey: string;
  currency: string;
  launchPriceCents: number;
  regularPriceCents: number;
  launchPricing: boolean;
  testMode: boolean;
  mockPayments: boolean;
}
interface Checkout {
  clientSecret: string;
  paymentIntentId: string;
  amount: number;
}

// Minimal Stripe.js typings for what we use.
interface StripeElement {
  mount(el: HTMLElement): void;
  unmount(): void;
  destroy(): void;
  on(event: 'ready' | 'change' | 'loaderror', cb: (e: { complete?: boolean; error?: { message?: string } }) => void): void;
}
interface StripeElements {
  create(type: 'payment', opts: Record<string, unknown>): StripeElement;
  update(opts: Record<string, unknown>): void;
}
interface StripeInstance {
  elements(opts: Record<string, unknown>): StripeElements;
  confirmPayment(opts: Record<string, unknown>): Promise<{ error?: { type?: string; message?: string } }>;
}
declare global {
  interface Window {
    Stripe?: (key: string) => StripeInstance;
  }
}

const root = document.querySelector<HTMLElement>('[data-buy]');
if (root) init(root);

function init(root: HTMLElement) {
  const API = root.dataset.api ?? '';
  if (!API) return; // rendered as "Checkout opens at launch"; never touch the network

  const base = (root.dataset.base ?? '/').replace(/\/?$/, '/');
  const successUrl = new URL(`${base}buy/success/`, location.origin).toString();
  const $ = <T extends HTMLElement>(sel: string) => root.querySelector<T>(sel)!;
  const page = document;

  const banner = $<HTMLElement>('[data-banner]');
  const form = $<HTMLFormElement>('[data-details]');
  const email = $<HTMLInputElement>('#buy-email');
  const name = $<HTMLInputElement>('#buy-name');
  const emailError = $<HTMLElement>('[data-email-error]');
  const continueBtn = $<HTMLButtonElement>('[data-continue]');
  const payStep = $<HTMLElement>('[data-pay]');
  const who = $<HTMLElement>('[data-who]');
  const stripeMount = $<HTMLElement>('[data-stripe-mount]');
  const paymentEl = $<HTMLElement>('[data-payment-element]');
  const mockBox = $<HTMLElement>('[data-mock]');
  const payBtn = $<HTMLButtonElement>('[data-pay-button]');
  const backBtn = $<HTMLButtonElement>('[data-back]');
  const errorBox = $<HTMLElement>('[data-error]');

  let config: Config | null = null;
  let checkout: Checkout | null = null;
  let stripe: StripeInstance | null = null;
  let elements: StripeElements | null = null;
  let element: StripeElement | null = null;
  let busy = false;

  const setFormEnabled = (on: boolean) => {
    email.disabled = !on;
    name.disabled = !on;
    continueBtn.disabled = !on;
  };
  setFormEnabled(false);

  function setBanner(kind: 'test' | 'live' | 'down', html: string) {
    banner.classList.toggle('banner--tally', kind !== 'live');
    const label = kind === 'live' ? 'Secure checkout' : 'Test mode';
    banner.innerHTML = `<strong>${label}</strong><span>${html}</span>`;
  }
  function showError(message: string) {
    errorBox.textContent = message;
    errorBox.hidden = false;
  }
  function clearError() {
    errorBox.hidden = true;
    errorBox.textContent = '';
    emailError.hidden = true;
    email.removeAttribute('aria-invalid');
  }
  function setBusy(btn: HTMLButtonElement, on: boolean, label?: string) {
    busy = on;
    btn.disabled = on;
    btn.setAttribute('aria-busy', String(on));
    if (label) btn.dataset.label = btn.innerHTML;
    if (on && label) btn.textContent = label;
    if (!on && btn.dataset.label) {
      btn.innerHTML = btn.dataset.label;
      delete btn.dataset.label;
    }
  }

  function unavailable() {
    setBanner(
      'down',
      `Checkout isn’t reachable right now, so no payment can be taken. <b>Checkout opens at launch.</b> You can <a href="${base}download/">try Dollyscope free</a> meanwhile.`,
    );
    continueBtn.textContent = 'Checkout opens at launch';
    setFormEnabled(false);
  }

  function priceCents(c: Config) {
    return c.launchPricing ? c.launchPriceCents : c.regularPriceCents;
  }

  function applyPrices(c: Config) {
    const now = formatMoney(priceCents(c), c.currency);
    page.querySelectorAll('[data-price-now]').forEach((el) => (el.textContent = now));
    page.querySelectorAll('[data-pay-amount]').forEach((el) => (el.textContent = now));
    page.querySelectorAll('[data-price-was]').forEach((el) => (el.textContent = formatMoney(c.regularPriceCents, c.currency)));
    page.querySelectorAll<HTMLElement>('[data-price-was-wrap]').forEach((el) => (el.hidden = !c.launchPricing));
  }

  // ---------- Stripe ----------
  function isLight() {
    const t = document.documentElement.getAttribute('data-theme');
    return t ? t === 'light' : window.matchMedia('(prefers-color-scheme: light)').matches;
  }
  function appearance() {
    const light = isLight();
    return {
      theme: light ? 'stripe' : 'night',
      variables: {
        colorPrimary: light ? '#c27400' : '#ffb13b',
        colorBackground: light ? '#fffdf8' : '#08080a',
        colorText: light ? '#141217' : '#f4f1ea',
        colorTextSecondary: light ? '#48423a' : '#bdb6aa',
        colorTextPlaceholder: light ? '#635c52' : '#948d82',
        colorDanger: light ? '#b42318' : '#ff6a5f',
        fontFamily: '"DS Sans", Inter, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif',
        fontSizeBase: '16px',
        borderRadius: '12px',
        spacingUnit: '4px',
      },
      rules: {
        '.Input': {
          border: `1px solid ${light ? 'rgba(20,18,23,.28)' : 'rgba(244,241,234,.26)'}`,
          boxShadow: 'none',
          padding: '13px 14px',
        },
        '.Input:focus': {
          borderColor: light ? '#c27400' : '#ffb13b',
          boxShadow: light ? '0 0 0 3px rgba(255,177,59,.3)' : '0 0 0 3px rgba(255,177,59,.22)',
        },
        '.Label': { fontWeight: '600' },
        '.Tab': { border: `1px solid ${light ? 'rgba(20,18,23,.2)' : 'rgba(244,241,234,.18)'}`, boxShadow: 'none' },
        '.Tab--selected': { borderColor: light ? '#c27400' : '#ffb13b' },
      },
    };
  }
  let stripeLoading: Promise<void> | null = null;
  function loadStripe(): Promise<void> {
    if (window.Stripe) return Promise.resolve();
    stripeLoading ??= new Promise<void>((resolve, reject) => {
      const s = document.createElement('script');
      s.src = 'https://js.stripe.com/v3/';
      s.async = true;
      s.onload = () => resolve();
      s.onerror = () => {
        s.remove();
        stripeLoading = null;
        reject(new Error('stripe'));
      };
      document.head.append(s);
    });
    return stripeLoading;
  }
  async function mountStripe(c: Config, co: Checkout) {
    await loadStripe();
    if (!window.Stripe) throw new Error('stripe');
    stripe ??= window.Stripe(c.publishableKey);
    const fonts =
      location.protocol === 'https:' && root.dataset.font
        ? [{ family: 'DS Sans', src: `url(${new URL(root.dataset.font, location.origin)})`, weight: '400 700' }]
        : [];
    elements = stripe.elements({ clientSecret: co.clientSecret, appearance: appearance(), fonts });
    element = elements.create('payment', {
      layout: 'tabs',
      defaultValues: { billingDetails: { email: email.value.trim(), name: name.value.trim() || undefined } },
    });
    stripeMount.hidden = false;
    element.on('change', (e) => {
      if (!busy) payBtn.disabled = !e.complete;
    });
    element.on('loaderror', () => {
      payBtn.disabled = true;
      showError('The payment form couldn’t load. Check your connection or content blockers, then try again.');
    });
    element.mount(paymentEl);
  }
  document.addEventListener('ds:theme', () => elements?.update({ appearance: appearance() }));

  // ---------- flow ----------
  async function start() {
    try {
      const { data } = await api<Config>(API, '/api/config', {}, 8000);
      config = data;
    } catch {
      unavailable();
      return;
    }
    applyPrices(config);
    if (config.mockPayments) {
      setBanner('test', 'Mock payments: this server has no Stripe account configured, so nothing is charged.');
    } else if (config.testMode) {
      setBanner(
        'test',
        'Stripe test mode: no real charges. Use card 4242 4242 4242 4242, any future date and any CVC.',
      );
    } else {
      setBanner('live', 'Payments are processed by Stripe over an encrypted connection.');
    }
    setFormEnabled(true);
    // Warm up Stripe.js while the visitor types their email (this page only, never in mock mode).
    if (!config.mockPayments) loadStripe().catch(() => {});
  }

  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (busy || !config) return;
    clearError();
    const address = email.value.trim();
    if (!address || !email.checkValidity() || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(address)) {
      emailError.textContent = 'Enter the email address your license should go to.';
      emailError.hidden = false;
      email.setAttribute('aria-invalid', 'true');
      email.focus();
      return;
    }
    setBusy(continueBtn, true, 'Preparing payment…');
    try {
      const { data } = await api<Checkout>(API, '/api/checkout', {
        method: 'POST',
        body: JSON.stringify({ email: address, name: name.value.trim() || null }),
      });
      checkout = data;
      if (data.amount) {
        page.querySelectorAll('[data-pay-amount]').forEach((el) => (el.textContent = formatMoney(data.amount, config!.currency)));
      }
      who.textContent = `Licensed to ${name.value.trim() ? `${name.value.trim()} · ` : ''}${address}`;
      form.hidden = true;
      payStep.hidden = false;
      if (config.mockPayments) {
        mockBox.hidden = false;
        stripeMount.hidden = true;
        payBtn.disabled = false;
      } else {
        mockBox.hidden = true;
        payBtn.disabled = true;
        await mountStripe(config, data);
      }
      payStep.setAttribute('tabindex', '-1');
      payStep.focus();
    } catch (err) {
      form.hidden = false;
      payStep.hidden = true;
      if (err instanceof ApiError && err.code === 'invalid_email') {
        emailError.textContent = err.message;
        emailError.hidden = false;
        email.setAttribute('aria-invalid', 'true');
        email.focus();
      } else if (err instanceof ApiError) {
        showError(err.code === 'not_configured' ? 'Checkout isn’t available right now. Please try again later.' : err.message);
      } else {
        showError('The payment form couldn’t load. Check your connection or content blockers, then try again.');
      }
    } finally {
      setBusy(continueBtn, false);
    }
  });

  payBtn.addEventListener('click', async () => {
    if (busy || !config || !checkout) return;
    clearError();
    if (config.mockPayments) {
      setBusy(payBtn, true, 'Completing mock payment…');
      try {
        await api(API, '/api/dev/simulate-payment', {
          method: 'POST',
          body: JSON.stringify({ paymentIntentId: checkout.paymentIntentId, clientSecret: checkout.clientSecret }),
        });
        const next = new URL(successUrl);
        next.searchParams.set('payment_intent', checkout.paymentIntentId);
        next.searchParams.set('payment_intent_client_secret', checkout.clientSecret);
        location.assign(next.toString());
      } catch (err) {
        setBusy(payBtn, false);
        showError(err instanceof ApiError ? err.message : 'The mock payment failed. Try again.');
      }
      return;
    }
    if (!stripe || !elements) return;
    setBusy(payBtn, true, 'Processing…');
    const { error } = await stripe.confirmPayment({ elements, confirmParams: { return_url: successUrl } });
    // Only reached when the payment can't proceed (otherwise Stripe redirects to return_url).
    setBusy(payBtn, false);
    if (error) {
      showError(
        error.type === 'card_error' || error.type === 'validation_error'
          ? error.message ?? 'Your payment didn’t go through.'
          : 'Something went wrong with the payment. You haven’t been charged; please try again.',
      );
    }
  });

  backBtn.addEventListener('click', () => {
    clearError();
    element?.destroy();
    element = null;
    elements = null;
    checkout = null;
    payStep.hidden = true;
    form.hidden = false;
    email.focus();
  });

  start();
}
