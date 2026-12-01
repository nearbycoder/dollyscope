// Site-wide behaviour: theme toggle, mobile menu, scroll reveals, pausing off-screen animation.

const root = document.documentElement;
const STORAGE_KEY = 'ds-theme';
const prefersLight = window.matchMedia('(prefers-color-scheme: light)');

function effectiveTheme(): 'light' | 'dark' {
  const explicit = root.getAttribute('data-theme');
  if (explicit === 'light' || explicit === 'dark') return explicit;
  return prefersLight.matches ? 'light' : 'dark';
}

function syncToggles() {
  const light = effectiveTheme() === 'light';
  document.querySelectorAll<HTMLButtonElement>('[data-theme-toggle]').forEach((b) => {
    b.setAttribute('aria-pressed', String(light));
  });
  document.dispatchEvent(new CustomEvent('ds:theme', { detail: effectiveTheme() }));
}

document.querySelectorAll<HTMLButtonElement>('[data-theme-toggle]').forEach((button) => {
  button.addEventListener('click', () => {
    const next = effectiveTheme() === 'light' ? 'dark' : 'light';
    root.setAttribute('data-theme', next);
    try {
      localStorage.setItem(STORAGE_KEY, next);
    } catch {
      /* private mode: the choice lasts for this page only */
    }
    syncToggles();
  });
});
prefersLight.addEventListener('change', syncToggles);
syncToggles();

// Mobile menu (<details>): close on navigation, Escape and outside clicks.
document.querySelectorAll<HTMLDetailsElement>('[data-menu]').forEach((menu) => {
  menu.addEventListener('click', (e) => {
    if ((e.target as HTMLElement).closest('a')) menu.open = false;
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && menu.open) {
      menu.open = false;
      menu.querySelector('summary')?.focus();
    }
  });
  document.addEventListener('click', (e) => {
    if (menu.open && !menu.contains(e.target as Node)) menu.open = false;
  });
});

// Reveal on scroll. Elements are visible by default; the `.js` class (set in <head>) opts into
// the animated entrance, and this observer plays it once.
const revealables = document.querySelectorAll<HTMLElement>('.reveal, .lines, .push, [data-inview]');
if ('IntersectionObserver' in window) {
  const once = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (entry.isIntersecting) {
          entry.target.classList.add('is-in');
          once.unobserve(entry.target);
        }
      }
    },
    { rootMargin: '0px 0px -8% 0px', threshold: 0.12 },
  );
  revealables.forEach((el) => once.observe(el));

  // Looping illustrations only animate while on screen.
  const loops = new IntersectionObserver((entries) => {
    for (const entry of entries) entry.target.classList.toggle('paused', !entry.isIntersecting);
  });
  document.querySelectorAll<HTMLElement>('[data-loop]').forEach((el) => {
    el.classList.add('paused');
    loops.observe(el);
  });
} else {
  revealables.forEach((el) => el.classList.add('is-in'));
}
