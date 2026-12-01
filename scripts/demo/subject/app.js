// Fernwork demo timeline. Everything on screen is a pure function of the time t passed to
// window.seek(t): no timers, no CSS transitions, no wall clock. The same file also defines the
// pointer path, clicks and key presses (window.inputLog), so the hover states drawn into the
// frames and the input track Dollyscope receives come from one source.
//
// Story (about 9.5 s): the pointer rests, travels to "New task" and clicks; the dialog opens; the
// title "Draft launch email" is typed and Enter creates the card at the bottom of Backlog; the
// pointer clicks the card's "Assign" chip, picks Priya Nair from the popover, and drifts back to
// where it started (so a loop of the export can cross-fade cleanly).

(() => {
  const W = 1600;
  const H = 900;
  const FPS = 60;
  const DURATION = 9.5;
  const TITLE = 'Draft launch email';

  // ---------- helpers ----------
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const lerp = (a, b, k) => a + (b - a) * k;
  const prog = (t, t0, d) => clamp((t - t0) / d, 0, 1);
  const easeOut = (u) => 1 - Math.pow(1 - clamp(u, 0, 1), 3);
  const easeIn = (u) => Math.pow(clamp(u, 0, 1), 2);
  const easeOutBack = (u) => {
    const s = 1.7;
    const x = clamp(u, 0, 1) - 1;
    return 1 + x * x * ((s + 1) * x + s);
  };
  // Minimum-jerk profile: the bell-shaped velocity of a practised hand movement.
  const minJerk = (u) => {
    const x = clamp(u, 0, 1);
    return x * x * x * (10 + x * (-15 + 6 * x));
  };
  const minJerkSpeed = (u) => {
    const x = clamp(u, 0, 1);
    return (30 * x * x * (1 - x) * (1 - x)) / 1.875; // 0..1
  };
  function rng(seed) {
    let a = seed >>> 0;
    return () => {
      a = (a + 0x6d2b79f5) >>> 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  // ---------- the script (times in seconds) ----------
  const S = {};
  S.move1 = [0.55, 1.3];
  S.click1 = 1.4;
  S.up1 = 1.49;
  S.open = S.up1; // the dialog opens on release
  S.move2 = [1.74, 2.16];
  S.type0 = 2.26;

  // Typing rhythm: 55–100 ms between keys, a beat longer around spaces.
  const keys = [];
  {
    const r = rng(11);
    let t = S.type0;
    for (let i = 0; i < TITLE.length; i++) {
      const ch = TITLE[i];
      keys.push({ t, ch });
      let dt = 0.055 + r() * 0.045;
      if (ch === ' ') dt += 0.03;
      if (TITLE[i + 1] === ' ') dt += 0.025;
      t += dt;
    }
  }
  S.typeEnd = keys[keys.length - 1].t;
  S.enter = Math.round((S.typeEnd + 0.32) * 1000) / 1000;
  S.close = S.enter + 0.06;
  S.insert = S.enter + 0.12;
  S.move3 = [S.enter + 0.42, S.enter + 1.14];
  S.click2 = S.move3[1] + 0.12;
  S.up2 = S.click2 + 0.085;
  S.popOpen = S.up2;
  S.move4 = [S.up2 + 0.3, S.up2 + 0.74];
  S.click3 = S.move4[1] + 0.13;
  S.up3 = S.click3 + 0.09;
  S.popClose = S.up3 + 0.04;
  S.assigned = S.up3 + 0.06;
  S.move5 = [S.up3 + 0.55, S.up3 + 1.4];

  // ---------- DOM ----------
  const $ = (id) => document.getElementById(id);
  const el = {
    scrim: $('scrim'),
    dialog: $('dialog'),
    typed: $('typed'),
    caret: $('caret'),
    ph: $('ph'),
    slot: $('new-slot'),
    card: $('new-card'),
    glow: $('new-glow'),
    count: $('backlog-count'),
    taskCount: $('task-count'),
    assign: $('assign'),
    assigned: $('assigned'),
    assignedAv: $('assigned-av'),
    pop: $('pop'),
    pick: $('pick'),
    newTask: $('new-task'),
  };
  let slotHeight = 0;

  // ---------- UI state at time t (everything except hover) ----------
  function applyState(t) {
    // Dialog and scrim.
    const dlgOn = t >= S.open && t < S.close + 0.13;
    el.dialog.style.display = dlgOn ? 'block' : 'none';
    el.scrim.style.display = t >= S.open && t < S.close + 0.18 ? 'block' : 'none';
    if (dlgOn) {
      const po = easeOut(prog(t, S.open, 0.22));
      const pc = easeIn(prog(t, S.close, 0.13));
      el.dialog.style.opacity = String(po * (1 - pc));
      const scale = (0.965 + 0.035 * po) * (1 - 0.025 * pc);
      el.dialog.style.transform = `translateY(${(8 * (1 - po) + 6 * pc).toFixed(2)}px) scale(${scale.toFixed(4)})`;
    }
    el.scrim.style.opacity = String(easeOut(prog(t, S.open, 0.2)) * (1 - prog(t, S.close, 0.18)));

    // Title field: typed text, placeholder and a caret that is solid while typing and blinks
    // (530 ms on / 530 ms off) once typing pauses.
    const n = keys.filter((k) => k.t <= t).length;
    el.typed.textContent = TITLE.slice(0, n);
    el.ph.style.display = n === 0 ? 'inline' : 'none';
    const lastInput = Math.max(S.open + 0.22, n > 0 ? keys[n - 1].t : -1);
    const idle = t - lastInput;
    const caretOn = idle < 0.5 || Math.floor((idle - 0.5) / 0.53) % 2 === 1;
    el.caret.style.visibility = caretOn && t < S.enter ? 'visible' : 'hidden';

    // The new card grows into the bottom of Backlog.
    const pi = easeOut(prog(t, S.insert, 0.42));
    el.slot.style.height = `${(slotHeight * pi).toFixed(2)}px`;
    el.card.style.opacity = String(prog(t, S.insert + 0.06, 0.24));
    el.card.style.transform = `translateY(${(-6 * (1 - pi)).toFixed(2)}px)`;
    el.count.textContent = t >= S.insert ? '3' : '2';
    el.taskCount.textContent = t >= S.insert ? '13' : '12';
    const glow = t >= S.insert ? 1 - prog(t, S.insert + 0.7, 1.5) : 0;
    el.glow.style.boxShadow = glow > 0 ? `0 0 0 2px rgb(29 154 105 / ${(0.9 * glow).toFixed(3)}), 0 0 0 6px rgb(29 154 105 / ${(0.16 * glow).toFixed(3)})` : 'none';

    // Assignee popover.
    const popOn = t >= S.popOpen && t < S.popClose + 0.12;
    el.pop.style.display = popOn ? 'block' : 'none';
    if (popOn) {
      const po = easeOut(prog(t, S.popOpen, 0.15));
      const pc = prog(t, S.popClose, 0.12);
      el.pop.style.opacity = String(po * (1 - pc));
      el.pop.style.transform = `translateY(${(-5 * (1 - po)).toFixed(2)}px) scale(${(0.98 + 0.02 * po).toFixed(4)})`;
    }

    // Assigned: the chip gives way to Priya's avatar.
    const done = t >= S.assigned;
    el.assign.style.display = done ? 'none' : 'inline-flex';
    el.assigned.style.display = done ? 'inline-flex' : 'none';
    if (done) {
      const pa = prog(t, S.assigned, 0.32);
      el.assignedAv.style.transform = `scale(${(0.45 + 0.55 * easeOutBack(pa)).toFixed(4)})`;
      el.assignedAv.style.opacity = String(prog(t, S.assigned, 0.1));
    }
  }

  // ---------- the pointer ----------
  // Targets are measured from the laid-out page, so clicks land on the real buttons.
  const P0 = { x: 1134, y: 612 };
  let moves = [];
  let clicks = [];

  function center(node, fx = 0.5, fy = 0.5) {
    const r = node.getBoundingClientRect();
    return { x: r.left + r.width * fx, y: r.top + r.height * fy };
  }

  function measure() {
    // Natural height of the new card's slot (card + its bottom margin).
    el.slot.style.height = 'auto';
    slotHeight = el.slot.getBoundingClientRect().height;

    const nt = center(el.newTask, 0.56, 0.56);
    applyState(S.open + 1);
    const d = el.dialog.getBoundingClientRect();
    const rest = { x: d.left + 470, y: d.top + 251 };
    applyState(S.insert + 1);
    const a = el.assign.getBoundingClientRect();
    const as = { x: a.left + a.width * 0.44, y: a.top + a.height * 0.52 };
    // The popover hangs under the chip, right-aligned, or above it when there's no room.
    el.pop.style.display = 'block';
    el.pop.style.opacity = '0';
    const ph = el.pop.getBoundingClientRect().height;
    const below = a.bottom + 8;
    el.pop.style.left = `${Math.round(a.right - 252 + 10)}px`;
    el.pop.style.top = `${Math.round(below + ph < H - 8 ? below : a.top - 8 - ph)}px`;
    el.pop.style.transformOrigin = below + ph < H - 8 ? '80% 0' : '80% 100%';
    const pr = center(el.pick, 0.36, 0.52);
    el.pop.style.display = 'none';

    moves = [
      { t0: S.move1[0], t1: S.move1[1], to: nt, over: 11, curve: 0.075, seed: 1 },
      { t0: S.move2[0], t1: S.move2[1], to: rest, over: 4, curve: -0.06, seed: 2 },
      { t0: S.move3[0], t1: S.move3[1], to: as, over: 9, curve: 0.08, seed: 3 },
      { t0: S.move4[0], t1: S.move4[1], to: pr, over: 3, curve: -0.07, seed: 4 },
      { t0: S.move5[0], t1: S.move5[1], to: P0, over: 6, curve: 0.06, seed: 5 },
    ];
    let from = P0;
    for (const m of moves) {
      m.from = from;
      from = m.to;
      const r = rng(100 + m.seed);
      m.phase = [r(), r(), r(), r(), r(), r()].map((v) => v * Math.PI * 2);
    }
    clicks = [
      { t: S.click1, up: S.up1, button: 0 },
      { t: S.click2, up: S.up2, button: 0 },
      { t: S.click3, up: S.up3, button: 0 },
    ];
    for (const c of clicks) {
      const p = pointerAt(c.t);
      c.x = p.x;
      c.y = p.y;
    }
  }

  // One aimed movement: a slightly bowed primary stroke that overshoots the target, then a short
  // corrective stroke back onto it, plus hand tremor that only shows while moving.
  function moveAt(m, t) {
    const D = m.t1 - m.t0;
    const u = clamp((t - m.t0) / D, 0, 1);
    const dx = m.to.x - m.from.x;
    const dy = m.to.y - m.from.y;
    const dist = Math.hypot(dx, dy) || 1;
    const ux = dx / dist;
    const uy = dy / dist;
    const split = 0.8;
    const ox = m.to.x + ux * m.over;
    const oy = m.to.y + uy * m.over;
    let x;
    let y;
    let speed;
    if (u < split) {
      // Peak speed a little before the middle, as in real reaches.
      const w = Math.pow(u / split, 0.88);
      const s = minJerk(w);
      const bow = m.curve * dist * Math.sin(Math.PI * s);
      x = lerp(m.from.x, ox, s) - uy * bow;
      y = lerp(m.from.y, oy, s) + ux * bow;
      speed = minJerkSpeed(w);
    } else {
      const s = minJerk((u - split) / (1 - split));
      x = lerp(ox, m.to.x, s);
      y = lerp(oy, m.to.y, s);
      speed = 0.25 * minJerkSpeed((u - split) / (1 - split));
    }
    const p = m.phase;
    const amp = 1.1 * speed;
    x += amp * (0.6 * Math.sin(2 * Math.PI * 8.7 * t + p[0]) + 0.4 * Math.sin(2 * Math.PI * 13.1 * t + p[1]) + 0.3 * Math.sin(2 * Math.PI * 4.3 * t + p[2]));
    y += amp * (0.6 * Math.sin(2 * Math.PI * 9.4 * t + p[3]) + 0.4 * Math.sin(2 * Math.PI * 12.3 * t + p[4]) + 0.3 * Math.sin(2 * Math.PI * 5.1 * t + p[5]));
    return { x, y };
  }

  // The pointer in page pixels (CSS px), at whole-pixel resolution like a mouse reports it.
  function pointerAt(t) {
    let p = P0;
    for (const m of moves) {
      if (t < m.t0) break;
      if (t >= m.t1) {
        p = m.to;
        continue;
      }
      p = moveAt(m, t);
      break;
    }
    return { x: Math.round(p.x), y: Math.round(p.y) };
  }

  // ---------- hover, press and the pointer's shape ----------
  let hovered = [];
  function applyHover(t) {
    for (const n of hovered) n.classList.remove('is-hover', 'is-active');
    hovered = [];
    const p = pointerAt(t);
    const hit = document.elementFromPoint(clamp(p.x, 0, W - 1), clamp(p.y, 0, H - 1));
    if (!hit) return 0;
    const pressed = clicks.some((c) => t >= c.t && t < c.up);
    const target = hit.closest('[data-hover]');
    if (target) {
      target.classList.add('is-hover');
      if (pressed) target.classList.add('is-active');
      hovered.push(target);
    }
    const card = hit.closest('[data-hover-card]');
    if (card) {
      card.classList.add('is-hover');
      hovered.push(card);
    }
    const c = getComputedStyle(hit).cursor;
    return c === 'pointer' ? 1 : c === 'text' ? 2 : 0;
  }

  /** Renders the exact UI state at time t; returns the pointer shape (0 arrow, 1 hand, 2 I-beam). */
  function seek(t) {
    applyState(t);
    return applyHover(t);
  }

  /**
   * The input log as Dollyscope's recorder would capture it: the pointer polled at 240 Hz and
   * logged when it moves (or every 100 ms when still), mouse buttons, and key presses with labels.
   */
  function inputLog() {
    const cursor = [];
    let last = null;
    let lastT = -1;
    for (let i = 0; i <= Math.round(DURATION * 240); i++) {
      const t = i / 240;
      const p = pointerAt(t);
      const moved = !last || p.x !== last.x || p.y !== last.y;
      if (moved || t - lastT >= 0.1 - 1e-9) {
        cursor.push([Number(t.toFixed(6)), p.x, p.y]);
        last = p;
        lastT = t;
      }
    }
    const keyLog = keys.map((k) => ({
      t: Number(k.t.toFixed(6)),
      key: k.ch === ' ' ? 'Space' : k.ch,
      shift: k.ch !== k.ch.toLowerCase(),
    }));
    keyLog.push({ t: S.enter, key: 'Enter', shift: false });
    return {
      cursor,
      clicks: clicks.map((c) => ({ t: c.t, up: c.up, x: c.x, y: c.y, button: c.button })),
      keys: keyLog,
    };
  }

  window.demo = {
    width: W,
    height: H,
    fps: FPS,
    duration: DURATION,
    script: S,
    title: TITLE,
    // Layout (and so every measured target) depends on the font: load it before measuring.
    ready: document.fonts
      .load('600 16px "Fernwork Sans"')
      .then(() => document.fonts.ready)
      .then(() => {
        measure();
        seek(0);
        return true;
      }),
    pointerAt,
    inputLog,
  };
  window.seek = seek;
})();
