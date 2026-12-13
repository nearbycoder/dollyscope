// Demo clips: lazy loading, polite autoplay, off-screen pausing, Pause/Play buttons, and the
// before/after split. A "group" is one or more videos that play as one (the split has two).

const reduceMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
const saveData = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData === true;

interface Group {
  root: HTMLElement;
  videos: HTMLVideoElement[];
  buttons: HTMLButtonElement[];
  eager: boolean;
  userPaused: boolean;
  visible: boolean;
  loaded: boolean;
  syncTimer?: number;
}

const groups: Group[] = [];
const byRoot = new WeakMap<Element, Group>();
const hasIO = 'IntersectionObserver' in window;

function setButtons(g: Group) {
  const playing = g.videos.some((v) => !v.paused);
  for (const b of g.buttons) {
    b.dataset.state = playing ? 'playing' : 'paused';
    const label = b.querySelector('[data-label]');
    if (label) label.textContent = playing ? 'Pause' : 'Play';
  }
}

function startSync(g: Group) {
  if (g.videos.length <= 1 || g.syncTimer !== undefined) return;
  const [lead, ...rest] = g.videos;
  // Two clips in a group drift apart over many loops; nudge the second back in line while playing.
  g.syncTimer = window.setInterval(() => {
    if (document.hidden || !g.visible || lead.paused) return;
    for (const v of rest) {
      if (Math.abs(v.currentTime - lead.currentTime) > 0.12) v.currentTime = lead.currentTime;
    }
  }, 1500);
}

function stopSync(g: Group) {
  if (g.syncTimer !== undefined) {
    window.clearInterval(g.syncTimer);
    g.syncTimer = undefined;
  }
}

function load(g: Group) {
  if (g.loaded) return;
  g.loaded = true;
  for (const v of g.videos) {
    const src = v.dataset.src;
    if (src && !v.getAttribute('src')) {
      v.src = src;
      v.load();
    }
  }
}

function play(g: Group) {
  load(g);
  startSync(g);
  for (const v of g.videos) {
    v.play().catch((err) => {
      // Interrupted by a pause/scroll transition; do not treat as an autoplay refusal.
      if (err?.name === 'AbortError') return;
      // Autoplay was refused (e.g. low-power mode): leave it paused with a Play button.
      g.userPaused = true;
      stopSync(g);
      setButtons(g);
    });
  }
}

function pause(g: Group) {
  stopSync(g);
  for (const v of g.videos) v.pause();
}

function wantsAutoplay() {
  return !reduceMotion.matches && !saveData;
}

document.querySelectorAll<HTMLElement>('[data-video-group]').forEach((root) => {
  const videos = Array.from(root.querySelectorAll<HTMLVideoElement>('video[data-src]'));
  if (!videos.length) return;
  const eager = videos.some((v) => v.dataset.eager !== undefined);
  const g: Group = {
    root,
    videos,
    buttons: Array.from(root.querySelectorAll<HTMLButtonElement>('[data-video-toggle]')),
    eager,
    userPaused: !wantsAutoplay(),
    visible: !hasIO,
    loaded: false,
  };
  groups.push(g);
  byRoot.set(root, g);
  if (g.userPaused) for (const v of videos) v.autoplay = false;

  for (const v of videos) {
    v.addEventListener('play', () => {
      startSync(g);
      setButtons(g);
    });
    v.addEventListener('pause', () => {
      if (g.videos.every((el) => el.paused)) stopSync(g);
      setButtons(g);
    });
  }
  for (const b of g.buttons) {
    b.addEventListener('click', () => {
      const playing = g.videos.some((v) => !v.paused);
      if (playing) {
        g.userPaused = true;
        pause(g);
      } else {
        g.userPaused = false;
        play(g);
      }
      setButtons(g);
    });
  }
  setButtons(g);
});

// Pause all clips when the tab is hidden to save battery and decoder work, and resume visible ones on return.
document.addEventListener('visibilitychange', () => {
  if (document.hidden) {
    for (const g of groups) {
      if (g.loaded) pause(g);
    }
  } else {
    for (const g of groups) {
      if (g.visible && !g.userPaused && (g.loaded || g.eager)) play(g);
    }
  }
});

reduceMotion.addEventListener('change', () => {
  if (reduceMotion.matches) {
    for (const g of groups) {
      g.userPaused = true;
      if (g.loaded) pause(g);
      setButtons(g);
    }
  } else if (!saveData && !document.hidden) {
    for (const g of groups) {
      g.userPaused = false;
      if (g.visible && (g.loaded || g.eager)) play(g);
      setButtons(g);
    }
  }
});

function startEager() {
  if (document.hidden) return;
  for (const g of groups) {
    if (g.eager && g.visible && !g.userPaused) play(g);
  }
}

// Hero clip: after the page has finished loading, so it never competes with first paint.
if (document.readyState === 'complete') {
  setTimeout(startEager, 200);
} else {
  window.addEventListener('load', () => setTimeout(startEager, 200), { once: true });
}

if (hasIO) {
  const near = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        const g = byRoot.get(entry.target);
        if (!g) continue;
        near.unobserve(entry.target);
        if (!g.userPaused && !document.hidden) play(g);
      }
    },
    { rootMargin: '300px 0px' },
  );
  const onScreen = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      const g = byRoot.get(entry.target);
      if (!g) continue;
      g.visible = entry.isIntersecting;
      if (!g.loaded) continue;
      if (!g.visible || document.hidden) pause(g);
      else if (!g.userPaused) play(g);
    }
  });
  for (const g of groups) {
    if (!g.eager) near.observe(g.root);
    onScreen.observe(g.root);
  }
}

// Before/after split: the range input drives --pos; the clip-path does the rest.
document.querySelectorAll<HTMLElement>('[data-compare]').forEach((root) => {
  const range = root.querySelector<HTMLInputElement>('[data-compare-range]');
  if (!range) return;
  const update = () => {
    root.style.setProperty('--pos', `${range.value}%`);
    range.setAttribute('aria-valuetext', `${range.value}% raw, ${100 - Number(range.value)}% Dollyscope`);
  };
  range.addEventListener('input', update);
  update();
});
