// Pay-once vs subscriptions. Facts as of the date below, from the vendors' own pages.
// Re-check before changing prices or claims; never quote promotional prices.

export const CHECKED = '2026-11-30';
export const CHECKED_LABEL = 'Nov 30, 2026';

export const SOURCES = {
  screenStudioFaq: { label: 'screen.studio (FAQ)', href: 'https://screen.studio/' },
  screenStudioPricing: { label: 'screen.studio/pricing', href: 'https://screen.studio/pricing' },
  tella: { label: 'tella.com/pricing', href: 'https://www.tella.com/pricing' },
  camtasia: { label: 'techsmith.com/store/camtasia', href: 'https://www.techsmith.com/store/camtasia' },
} as const;

/** Cumulative cost in USD after 1, 2 and 3 years. */
export const YEARS = [1, 2, 3] as const;
export const SCREEN_STUDIO_YEARLY = 108; // $9/month billed yearly
export const SCREEN_STUDIO_MONTHLY = 29; // per month, billed monthly
