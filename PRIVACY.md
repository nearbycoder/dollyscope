# Privacy

Dollyscope is local-first. This file describes what the app and its services do with data, for
developers and reviewers; the user-facing policy is the site's
[privacy page](https://nearbycoder.github.io/dollyscope-site/privacy/) (a draft pending review; its
placeholders such as the seller's name, support address, email provider, hosting provider and
retention period must be filled in before launch).

## The app

- **No account, no telemetry, no analytics, no crash reporting.** The core (record, edit, export,
  activate a license) works fully offline.
- **Recordings stay on the computer**, in the library folder the person chooses (default
  `~/Movies/Dollyscope`, `%USERPROFILE%\Videos\Dollyscope`, `~/Videos/Dollyscope`). Nothing is
  uploaded. Captions are transcribed on the device.
- **Keystrokes:** by default only shortcuts (keys pressed with ⌘/Ctrl/Alt) are kept in the input log,
  so typed text, including passwords, is never stored. "Show all typing" is an explicit per-person
  setting; the keystroke overlay can be turned off per project.
- **Camera and microphone** are only opened while recording with them turned on. Onboarding explains
  each OS permission before the OS asks.
- **Local state:** settings (`settings.json`), license (`license.json`) and the trial start
  (`trial.json`, also mirrored in the OS credential store so the trial can't be reset by deleting a
  file) in the config folder; caption models and the optional codec in the data folder.
- **License keys** contain the buyer's email address, optional name, license ID and issue date,
  signed with Ed25519. They are verified offline; activation contacts no server.

### Network requests (all optional)

| When | To | What is sent | Turn off |
|---|---|---|---|
| Update check at launch | `api.github.com`, `github.com` (public `nearbycoder/dollyscope-site` releases) | a standard HTTPS request (IP address, user agent `Dollyscope/<version>`) | Settings → Updates |
| First use of captions | `huggingface.co` (Whisper model in ggml format) | a standard HTTPS download; the file is verified against a SHA-256 compiled into the app | don't use captions |
| Only on computers without a hardware H.264 encoder, after the person agrees | `ciscobinary.openh264.org` (Cisco's OpenH264 binary) | a standard download, verified against a pinned SHA-256 | decline / remove in Settings |
| The person clicks Buy, a help link or the website | opens the default browser | nothing from the app | — |

Nothing about recordings, usage or the computer is ever sent.

## The website

Static pages on GitHub Pages, with no analytics, cookies or third-party scripts — except the buy page,
which loads Stripe.js for the payment form. A content-security policy blocks third-party requests on
every other page. The theme choice is stored in the browser's local storage.

## The license service (`service/`)

Stores, per purchase: email, optional name, Stripe PaymentIntent ID, amount, currency, date, the issued
key and its status, and a hash of the success-page token. Unfinished checkouts expire after 30 days;
key-recovery rate-limit counters after about an hour. Card details go directly to Stripe and never reach
the service. License emails go through a pluggable email provider. See [PAYMENTS.md](PAYMENTS.md)
("Data kept").
