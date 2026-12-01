// Lost-key form: POST /api/recover always answers 202, so the page always shows the same message.
import { api, ApiError } from './api';

const root = document.querySelector<HTMLElement>('[data-recover]');
if (root) {
  const API = root.dataset.api ?? '';
  const form = root.querySelector<HTMLFormElement>('[data-recover-form]')!;
  const email = form.querySelector<HTMLInputElement>('#rec-email')!;
  const error = form.querySelector<HTMLElement>('[data-rec-error]')!;
  const submit = form.querySelector<HTMLButtonElement>('[data-rec-submit]')!;
  const done = root.querySelector<HTMLElement>('[data-rec-done]')!;

  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    error.hidden = true;
    email.removeAttribute('aria-invalid');
    const address = email.value.trim();
    if (!address || !email.checkValidity() || !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(address)) {
      error.textContent = 'Enter the email address you bought Dollyscope with.';
      error.hidden = false;
      email.setAttribute('aria-invalid', 'true');
      email.focus();
      return;
    }
    if (!API) {
      error.textContent = 'Key recovery opens at launch, together with checkout.';
      error.hidden = false;
      return;
    }
    submit.disabled = true;
    submit.textContent = 'Sending…';
    try {
      await api(API, '/api/recover', { method: 'POST', body: JSON.stringify({ email: address }) });
      form.hidden = true;
      done.hidden = false;
    } catch (err) {
      error.textContent =
        err instanceof ApiError && err.code !== 'network'
          ? 'Something went wrong on our side. Please try again in a minute.'
          : 'We couldn’t reach the license server. Check your connection and try again.';
      error.hidden = false;
    } finally {
      submit.disabled = false;
      submit.textContent = 'Email my key';
    }
  });
}
