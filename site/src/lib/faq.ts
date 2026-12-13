import { REQUIREMENTS } from './site';

export interface FaqEntry {
  no: string;
  question: string;
  /** Plain-text answer emitted in FAQPage JSON-LD structured data. */
  plainAnswer: string;
}

export const FAQ_ENTRIES: readonly FaqEntry[] = [
  {
    no: '01',
    question: 'Is Dollyscope really free and open source?',
    plainAnswer:
      'Yes. Dollyscope is 100% free and released under the MIT License. There is no account, no watermark, no recording time limit and no paid tier. You can browse the full source code or build it yourself on GitHub.',
  },
  {
    no: '02',
    question: 'Does Dollyscope collect any data?',
    plainAnswer:
      'No. There is no sign-in and no telemetry, nothing is uploaded and the app works completely offline. It only connects to the internet for an optional update check (which you can switch off), a one-time Whisper model download if you generate captions, or Cisco’s OpenH264 codec if your system lacks a hardware H.264 encoder.',
  },
  {
    no: '03',
    question: 'What do I need to run it?',
    plainAnswer: `macOS: ${REQUIREMENTS.macos}. Windows: ${REQUIREMENTS.windows}. Linux: ${REQUIREMENTS.linux}.`,
  },
  {
    no: '04',
    question: 'Why does macOS or Windows warn me on first launch?',
    plainAnswer:
      'Release installers are currently unsigned, so macOS Gatekeeper and Windows SmartScreen ask you to confirm once. On macOS, open System Settings -> Privacy & Security -> Open Anyway. On Windows, click More info -> Run anyway. Every release is built in public CI with published SHA-256 checksums.',
  },
  {
    no: '05',
    question: 'How do updates work?',
    plainAnswer:
      'Dollyscope checks GitHub Releases once a day (optional — you can turn it off in Settings -> About). Every release manifest is Ed25519-signed and every downloaded installer is SHA-256 verified before opening.',
  },
  {
    no: '06',
    question: 'Does auto-zoom work on Linux and Wayland?',
    plainAnswer:
      'Yes — on both X11 and Wayland with PipeWire. Because Wayland prevents apps from observing global clicks, Dollyscope reads cursor coordinates from PipeWire metadata and infers clicks automatically from pointer pauses near on-screen changes. You can also add or edit any zoom segment manually on the timeline.',
  },
  {
    no: '07',
    question: 'Is it an Electron app?',
    plainAnswer:
      'No. Dollyscope is a native Rust desktop application built on Rune and wgpu — small download, instant startup and hardware-accelerated compositing on Metal, Direct3D 12 and Vulkan.',
  },
  {
    no: '08',
    question: 'Can I build Dollyscope from source?',
    plainAnswer:
      'Yes. Clone the repository on GitHub and follow the step-by-step instructions for macOS, Windows and Linux in docs/BUILDING.md.',
  },
];
