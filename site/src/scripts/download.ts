// Detect the visitor's OS to highlight the matching platform card and point the hero/download CTA
// directly at the stable latest installer URL while keeping all platforms one click away.

type OS = 'macos' | 'windows' | 'linux' | 'mobile' | 'unknown';

function detect(): OS {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string; mobile?: boolean } };
  const ua = navigator.userAgent;
  const hint = nav.userAgentData?.platform ?? '';
  if (nav.userAgentData?.mobile || /Android|iPhone|iPad|iPod/i.test(ua)) return 'mobile';
  if (/^mac/i.test(hint) || /Macintosh|Mac OS X/i.test(ua)) {
    return navigator.maxTouchPoints > 1 && !hint ? 'mobile' : 'macos';
  }
  if (/^win/i.test(hint) || /Windows/i.test(ua)) return 'windows';
  if (/^linux$/i.test(hint)) return 'linux';
  if (/chrom(e|ium) ?os/i.test(hint) || /CrOS/.test(ua)) return 'unknown';
  if (/Linux|X11/i.test(ua)) return 'linux';
  return 'unknown';
}

const names: Record<string, string> = { macos: 'macOS', windows: 'Windows', linux: 'Linux' };

{
  const os = detect();

  // Download page cards + hero button
  const primary = document.querySelector<HTMLAnchorElement>('[data-primary]');
  const label = document.querySelector<HTMLElement>('[data-primary-label]');
  const card = os in names ? document.querySelector<HTMLElement>(`[data-platform="${os}"]`) : null;
  if (os === 'mobile') document.querySelector<HTMLElement>('[data-mobile-note]')?.removeAttribute('hidden');
  card?.classList.add('is-detected');
  card?.querySelector<HTMLElement>('[data-detected]')?.removeAttribute('hidden');
  const file = card?.querySelector<HTMLAnchorElement>('a[data-file]');
  if (primary && label && file) {
    primary.href = file.href;
    label.textContent = `Download for ${names[os]}`;
  }

  // Home page hero & closing wrap CTA buttons
  if (os in names) {
    document.querySelectorAll<HTMLElement>('[data-os-cta]').forEach((box) => {
      const targetUrl = box.dataset[os];
      const link = box.querySelector<HTMLAnchorElement>('[data-os-download]');
      const text = box.querySelector<HTMLElement>('[data-os-label]');
      if (targetUrl && link && text) {
        link.href = targetUrl;
        text.textContent = `Download for ${names[os]}`;
      }
    });
  }
}
