// TEMPORARY placeholder clips for the homepage, until real renders from the app replace them.
//   npm run media:placeholder        (needs ffmpeg on PATH or FFMPEG=/path/to/ffmpeg)
//
// Writes public/media/{hero,before,after}.mp4 and {hero,before,after}-poster.jpg.
// Replace them with real Dollyscope output using the SAME file names (see the header comment
// in public/media/*.vtt for the descriptions to update alongside).
//
// The "screen" here is deliberately abstract (grey blocks, no product UI) and every frame is
// stamped "PLACEHOLDER", so nothing here can be mistaken for a real recording.
import { mkdtemp, writeFile, rm, mkdir } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { execFileSync } from 'node:child_process';
import { Resvg } from '@resvg/resvg-js';
import { buildTtfInstances } from './lib/fonts.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, '..');
const out = path.join(site, 'public/media');
const ffmpeg = process.env.FFMPEG || 'ffmpeg';
const ttf = await buildTtfInstances(path.join(site, 'node_modules/.cache/dollyscope-assets'));
const fontFiles = [ttf['mono-500'], ttf['inter-600']];

const W = 1280;
const H = 720;
const FPS = 30;
const SECONDS = 8;
const FRAMES = FPS * SECONDS;

// ---------- the take: one raw pointer path with clicks and some typing ----------
const keys = [
  // [time s, x, y]
  [0.0, 250, 640],
  [0.6, 330, 600],
  [1.45, 560, 522],
  [2.0, 566, 518],
  [3.4, 572, 524],
  [4.5, 930, 520],
  [5.0, 936, 516],
  [6.1, 440, 335],
  [8.0, 452, 330],
];
const clicks = [
  { t: 1.5, x: 560, y: 521 },
  { t: 4.55, x: 930, y: 520 },
  { t: 6.15, x: 440, y: 335 },
];
const typing = { start: 1.9, end: 3.6, chars: 14 };
// Auto-zoom segments the way Dollyscope would derive them from clicks + typing.
const zooms = [
  { from: 1.35, to: 4.1, z: 1.9, x: 600, y: 520 },
  { from: 4.4, to: 5.7, z: 1.7, x: 930, y: 520 },
  { from: 6.0, to: 7.4, z: 1.6, x: 440, y: 335 },
];

let seed = 3;
const rand = () => ((seed = (seed * 16807) % 2147483647) / 2147483647) * 2 - 1;
const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
function rawPointer(t) {
  let i = 0;
  while (i < keys.length - 2 && keys[i + 1][0] <= t) i++;
  const [t0, x0, y0] = keys[i];
  const [t1, x1, y1] = keys[i + 1];
  const u = Math.min(1, Math.max(0, (t - t0) / (t1 - t0)));
  const e = ease(u);
  return [x0 + (x1 - x0) * e, y0 + (y1 - y0) * e];
}
// Raw = path + hand jitter; smooth = critically damped follow of the clean path.
const raw = [];
const smooth = [];
let sx = keys[0][1];
let sy = keys[0][2];
let vx = 0;
let vy = 0;
for (let f = 0; f < FRAMES; f++) {
  const t = f / FPS;
  const [x, y] = rawPointer(t);
  const moving = t < 6.3;
  raw.push([x + (moving ? rand() * 6 : rand() * 1.2), y + (moving ? rand() * 6 : rand() * 1.2)]);
  const k = 120;
  const c = 2 * Math.sqrt(k);
  const dt = 1 / FPS;
  for (let s = 0; s < 4; s++) {
    const ax = k * (x - sx) - c * vx;
    const ay = k * (y - sy) - c * vy;
    vx += (ax * dt) / 4;
    vy += (ay * dt) / 4;
    sx += (vx * dt) / 4;
    sy += (vy * dt) / 4;
  }
  smooth.push([sx, sy]);
}
// Camera: spring toward the active zoom segment (slightly under-damped = the "push-in").
const cam = [];
{
  let z = 1;
  let zx = W / 2;
  let zy = H / 2;
  let vz = 0;
  let vzx = 0;
  let vzy = 0;
  const k = 38;
  const c = 2 * 0.82 * Math.sqrt(k);
  for (let f = 0; f < FRAMES; f++) {
    const t = f / FPS;
    const seg = zooms.find((s) => t >= s.from && t < s.to);
    const tz = seg ? seg.z : 1;
    const tx = seg ? seg.x : W / 2;
    const ty = seg ? seg.y : H / 2;
    const dt = 1 / FPS / 6;
    for (let s = 0; s < 6; s++) {
      vz += (k * (tz - z) - c * vz) * dt;
      vzx += (k * (tx - zx) - c * vzx) * dt;
      vzy += (k * (ty - zy) - c * vzy) * dt;
      z += vz * dt;
      zx += vzx * dt;
      zy += vzy * dt;
    }
    cam.push([z, zx, zy]);
  }
}

// ---------- drawing ----------
const cursorPath = 'M0 0l15.5 9.1-6.8 1.4 4 7.3-3 1.6-4-7.3L0 16.4z';
function screen(t, pointer, { ripples, cursorScale }) {
  const typed = Math.max(0, Math.min(typing.chars, Math.floor(((t - typing.start) / (typing.end - typing.start)) * typing.chars)));
  const pressed = clicks.find((c) => t >= c.t && t < c.t + 0.18 && Math.abs(c.x - 930) < 2);
  let s = `
  <rect width="${W}" height="${H}" fill="#F6F4EF"/>
  <rect width="${W}" height="56" fill="#EBE8E1"/>
  <circle cx="30" cy="28" r="7" fill="#D2CDC3"/><circle cx="54" cy="28" r="7" fill="#D2CDC3"/><circle cx="78" cy="28" r="7" fill="#D2CDC3"/>
  <rect x="380" y="16" width="520" height="24" rx="12" fill="#F8F6F1"/>
  <rect y="56" width="240" height="${H - 56}" fill="#EFECE5"/>
  ${[0, 1, 2, 3, 4, 5].map((i) => `<rect x="30" y="${96 + i * 44}" width="${i === 0 ? 120 : 170 - (i % 3) * 30}" height="12" rx="6" fill="${i === 0 ? '#FFB13B' : '#D9D4CA'}"/>`).join('')}
  <rect x="300" y="104" width="420" height="34" rx="8" fill="#2A2730"/>
  <rect x="300" y="160" width="700" height="14" rx="7" fill="#CFCAC0"/>
  <rect x="300" y="186" width="560" height="14" rx="7" fill="#CFCAC0"/>
  ${[300, 580, 860]
    .map(
      (x, i) => `<rect x="${x}" y="246" width="260" height="176" rx="14" fill="#FFFFFF" stroke="#E4E0D7"/>
  <rect x="${x + 24}" y="270" width="${i === 1 ? 212 : 120}" height="${i === 1 ? 70 : 14}" rx="8" fill="${i === 1 ? '#FFD796' : '#D9D4CA'}"/>
  <rect x="${x + 24}" y="${i === 1 ? 356 : 300}" width="180" height="12" rx="6" fill="#E3DFD6"/>`,
    )
    .join('')}
  <rect x="300" y="490" width="540" height="62" rx="12" fill="#FFFFFF" stroke="#D4CFC5" stroke-width="2"/>
  ${Array.from({ length: typed }, (_, i) => `<rect x="${324 + i * 26}" y="512" width="18" height="18" rx="4" fill="#3A3640"/>`).join('')}
  ${t > 1.5 && t < 4.4 ? `<rect x="${326 + typed * 26}" y="506" width="3" height="30" fill="#3A3640" opacity="${Math.floor(t * 2) % 2 ? 1 : 0.2}"/>` : ''}
  <rect x="860" y="490" width="160" height="62" rx="12" fill="${pressed ? '#E89A22' : '#FFB13B'}"/>
  <rect x="900" y="515" width="80" height="12" rx="6" fill="#140D02" opacity="0.55"/>`;
  if (ripples) {
    for (const c of clicks) {
      const age = t - c.t;
      if (age >= 0 && age < 0.6) {
        const r = 10 + age * 90;
        s += `<circle cx="${c.x}" cy="${c.y}" r="${r}" fill="none" stroke="#FFB13B" stroke-width="${4 - age * 5}" opacity="${1 - age / 0.6}"/>`;
      }
    }
  }
  const [px, py] = pointer;
  s += `<g transform="translate(${px} ${py}) scale(${cursorScale})"><path d="${cursorPath}" fill="#111" stroke="#FFF" stroke-width="1.4" stroke-linejoin="round"/></g>`;
  return s;
}

function label(text, dark) {
  return `<g opacity="0.9"><rect x="22" y="${H - 50}" width="${text.length * 9.3 + 28}" height="30" rx="8" fill="${dark ? '#000' : '#08080A'}" opacity="0.72"/>
  <text x="36" y="${H - 30}" font-family="JetBrains Mono" font-size="13" letter-spacing="1.5" fill="#F4F1EA">${text}</text></g>`;
}

function rawFrame(f, name) {
  const t = f / FPS;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}">${screen(t, raw[f], { ripples: false, cursorScale: 1 })}${label(`PLACEHOLDER · ${name}`, true)}</svg>`;
}

function directedFrame(f, name, palette) {
  const t = f / FPS;
  const [z, zx, zy] = cam[f];
  const padX = 92;
  const iw = W - padX * 2;
  const ih = iw * (H / W);
  const ix = padX;
  const iy = (H - ih) / 2;
  const vw = W / z;
  const vh = H / z;
  const vx = Math.min(W - vw, Math.max(0, zx - vw / 2));
  const vy = Math.min(H - vh, Math.max(0, zy - vh / 2));
  const s = iw / vw;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="${palette[0]}"/><stop offset="0.55" stop-color="${palette[1]}"/><stop offset="1" stop-color="${palette[2]}"/>
    </linearGradient>
    <radialGradient id="glow" cx="0.15" cy="0.1" r="0.7"><stop offset="0" stop-color="#FFE0A8" stop-opacity="0.55"/><stop offset="1" stop-color="#FFE0A8" stop-opacity="0"/></radialGradient>
    <clipPath id="clip"><rect x="${ix}" y="${iy}" width="${iw}" height="${ih}" rx="20"/></clipPath>
    <filter id="shadow" x="-10%" y="-10%" width="120%" height="130%"><feDropShadow dx="0" dy="22" stdDeviation="26" flood-color="#1A0A20" flood-opacity="0.5"/></filter>
  </defs>
  <rect width="${W}" height="${H}" fill="url(#bg)"/>
  <rect width="${W}" height="${H}" fill="url(#glow)"/>
  <rect x="${ix}" y="${iy}" width="${iw}" height="${ih}" rx="20" fill="#F6F4EF" filter="url(#shadow)"/>
  <g clip-path="url(#clip)"><g transform="translate(${ix} ${iy}) scale(${s}) translate(${-vx} ${-vy})">${screen(t, smooth[f], { ripples: true, cursorScale: 1.45 })}</g></g>
  ${label(`PLACEHOLDER · ${name}`, false)}
</svg>`;
}

async function render(name, frameFn, posterAt) {
  const dir = await mkdtemp(path.join(tmpdir(), `ds-${name}-`));
  for (let f = 0; f < FRAMES; f++) {
    const png = new Resvg(frameFn(f), { font: { fontFiles, loadSystemFonts: false, defaultFontFamily: 'JetBrains Mono' } })
      .render()
      .asPng();
    await writeFile(path.join(dir, `f${String(f).padStart(4, '0')}.png`), png);
  }
  const mp4 = path.join(out, `${name}.mp4`);
  execFileSync(ffmpeg, [
    '-loglevel', 'error', '-y', '-framerate', String(FPS), '-i', path.join(dir, 'f%04d.png'),
    '-c:v', 'libx264', '-preset', 'slow', '-crf', '27', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', '-an', mp4,
  ]);
  const posterFrame = path.join(dir, `f${String(Math.round(posterAt * FPS)).padStart(4, '0')}.png`);
  execFileSync(ffmpeg, ['-loglevel', 'error', '-y', '-i', posterFrame, '-q:v', '5', path.join(out, `${name}-poster.jpg`)]);
  await rm(dir, { recursive: true, force: true });
  console.log(`media ${name}.mp4 + ${name}-poster.jpg`);
}

await mkdir(out, { recursive: true });
await render('before', (f) => rawFrame(f, 'before.mp4'), 2.6);
await render('after', (f) => directedFrame(f, 'after.mp4', ['#FFA646', '#FF5E62', '#8F4DFF']), 2.6);
await render('hero', (f) => directedFrame(f, 'hero.mp4', ['#FFB547', '#F0634F', '#5B3BD6']), 2.6);
