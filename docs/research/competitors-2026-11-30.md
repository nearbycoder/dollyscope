# Competitive landscape — auto-zoom screen recorders (checked 2026-11-30)

All facts below come from vendor pages and repos fetched on 2026-11-30. They were not tested hands-on. "Not stated" means the vendor didn't say. Re-check everything before quoting it on the site, and never quote Black Friday prices.

## Native desktop apps on Windows and/or Linux

| Product | Platforms | Pricing | Auto-zoom on clicks | Source |
|---|---|---|---|---|
| Cap | macOS 13.1+, Windows 10 1903+/11, Linux (deb/rpm/AppImage, glibc 2.39+) | AGPLv3. Free for personal use. Desktop License $29/yr or **$58 lifetime**. Pro $12/user/mo | Yes. On Linux/Wayland no clicks are captured, so no auto zooms (fix in PR #4493, open) | cap.so/pricing, cap.so/download, github.com/CapSoftware/Cap |
| OpenScreen | Windows, macOS 13+, Linux (Wayland via PipeWire) | Free, MIT (community continuation) | Yes | getopenscreen.com |
| Recordly | macOS 14+, Windows 10, Linux (can't hide the OS cursor) | Free, AGPLv3 | Suggests zooms from cursor activity | recordly.dev |
| ScreenForge | macOS, Windows, Linux | Free, AGPL-3.0 | Zooms from cursor-movement hotspots | screenforge.co |
| ScreenArc | Windows, macOS, Linux (X11 only) | GPL-3.0 | Yes | github.com/tamnguyenvan/screenarc |
| Recast | Windows (stable); macOS and Linux (beta) | Free app; optional cloud | Yes | recast.li |
| Screenix | Linux only | $39/yr or **$59 lifetime** | Yes | screenix.studio |
| Hosaka Studio | Linux only | **$39** (1 yr of updates) / **$79** (lifetime updates) | Yes | hosaka.studio |
| FocuSee | Windows, macOS | $49.99–$79.99/yr; **$199.99 one-time** (Advanced, 2.x only) | Yes (clicks and typing) | focusee.ai/pricing.htm |
| Canvid | Windows, macOS | $7/mo billed yearly; **$75 desktop lifetime** | Yes (sign-in required) | canvid.com/pricing |
| Rapidemo | Windows only | $9–19/mo; **$199 one-time** (1 yr of updates) | Yes | getrapidemo.com/pricing |
| AutoZoom | Windows, macOS | **$69 lifetime** or $7.99/mo | Yes | autozoom.app |
| KlipKap Pro | Windows, macOS | **$39.99 one-time** | Yes | klipkap.pro |
| Bandicam | Windows | $33.26/yr or **$77 perpetual** | "Smart Zoom" | bandicam.com |
| Tella | macOS, Windows, Chrome | Subscription only ($13–24/mo) | Yes | tella.com/pricing |
| Camtasia | Windows, macOS | Subscription only ($179.88–$599/yr) | Manual zoom and pan | techsmith.com |
| OBS / Kooha / GPU Screen Recorder / SimpleScreenRecorder | Various | Free (GPL) | No | — |

## macOS only

| Product | Pricing | Notes |
|---|---|---|
| Screen Studio | $9/mo billed yearly or $29/mo. One-time licenses "no longer available for new purchases" | FAQ: "Currently, Screen Studio only supports macOS." (screen.studio, screen.studio/pricing) |
| Screen Charm | **$79 one-time**, 3 Macs | screencharm.com |
| ScreenKite | **$49.99** Pro / **$139.99** Founders | screenkite.com |
| ScreenFlow | **$199** (v10) | telestream.net |

Browser-based tools (Cursorful, ScreenSmooth, ScreenCursor, Screentell, Screenity) also run in Chromium on Linux, but their auto-zoom generally works only inside the browser.

## Gap analysis

- **Windows is crowded.** About fifteen native apps offer click-driven auto-zoom.
- **Linux has options:** Cap, OpenScreen, Recordly, ScreenForge, ScreenArc (X11), Recast (beta), Screenix, Hosaka. Free open-source options exist on all three OSes.
- **One-time pricing is common** among smaller tools. The big names (Screen Studio, Tella, Camtasia) are subscription-only for new buyers.
- **Our real gap is narrow.** It's a polished, paid one-time app that runs natively on all three OSes, has auto-zoom that works on Wayland (pointer from PipeWire cursor metadata), no account and no cloud. Don't build headline copy on "the only".

## Comparison statements safe to use (date-stamp "as of Nov 30, 2026")

1. "Screen Studio currently supports macOS only." (screen.studio FAQ)
2. "Screen Studio is sold by subscription ($9/month billed yearly or $29/month billed monthly); one-time licenses are no longer available for new purchases." (screen.studio/pricing)
3. "Ours is a one-time $89 ($59 at launch); Screen Studio's yearly plan is $108 a year." (screen.studio/pricing)
4. "FocuSee's one-time plan is $199.99; Rapidemo's is $199 with one year of updates." (focusee.ai/pricing.htm, getrapidemo.com/pricing)

**Avoid:**
- Claiming "the only" cross-platform, Linux or one-time tool.
- Calling Cap "free" without "for personal use".
- Generalizing Cap's Wayland limitation to all of Linux.
