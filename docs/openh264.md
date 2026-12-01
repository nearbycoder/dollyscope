# Video encoding without a hardware H.264 encoder: Motion JPEG and OpenH264

Dollyscope ships no H.264 or HEVC encoder of its own. H.264 comes from the operating system or
the GPU (VideoToolbox, Media Foundation, NVENC, AMF, VA-API), so the app carries no GPL code
(x264/x265) and no patent-encumbered software encoder. Some computers have none of those encoders,
though: Linux with Fedora's patent-stripped Mesa or without VA-API H.264 encoding, Windows N
editions without the Media Feature Pack, virtual machines, CI runners. On those computers:

- **Recording falls back to Motion JPEG** automatically. Nothing to install.
- **MP4 export needs Cisco's OpenH264**, which Dollyscope downloads from Cisco only when the person
  asks for it. GIF export always works.

This document covers why it's done this way, what people see, and how to remove the codec. It isn't
legal advice; have counsel review the licensing section before relying on it.

## How the encoder is chosen

`media::encode` keeps one list of candidates per codec, most preferred first:

| Codec | Candidates |
| --- | --- |
| H.264 | the OS/GPU encoders for the platform, then `openh264` (only usable while installed and turned on) |
| HEVC | the OS/GPU encoders only |
| Motion JPEG | FFmpeg's `mjpeg` |

OS/GPU encoders and `mjpeg` are probed once per run (opened and fed a test frame);
`working_encoders` returns the ones that work. `openh264` counts while the library is active.

- **Recording** (`media::encode::recording_codec`, used by the screen and camera tracks): an OS/GPU
  H.264 encoder if there is one; otherwise OpenH264 if it is installed and the video is at most
  2560×1440 at 30 fps (it runs on the CPU and has to keep up live); otherwise Motion JPEG.
- **Export**: the best working H.264 encoder, which on these computers is OpenH264. Without it the
  export dialog shows the download card instead of the MP4 settings (GIF stays available).

The recording's `recording.json` stores what was actually used, e.g. `"codec": "mjpeg (mjpeg)"`,
`"h264 (openh264)"` or `"h264 (h264_videotoolbox)"` (`VideoTrackMeta::codec_id()` reads the first
part).

For testing, `DOLLYSCOPE_FORCE_ENCODER` overrides the choice (read once at start-up):

- `none`: behave as if there were no OS/GPU encoder (recording uses Motion JPEG; export needs
  OpenH264). This is how the whole fallback can be exercised on a Mac, which always has VideoToolbox.
- `openh264`: OpenH264 is the only H.264 encoder (none for HEVC).
- `mjpeg`: recordings use Motion JPEG; exports keep their usual encoder.

## Motion JPEG recordings

FFmpeg's `mjpeg` encoder is part of the LGPL libavcodec we already ship (enabled in
`scripts/ffmpeg/build-ffmpeg.sh`). It writes baseline JPEG (ISO/IEC 10918-1), which is
royalty-free. Details:

- Container: the same fragmented MP4 as H.264 recordings (MJPEG is a standard MP4 video codec), cut
  into roughly one-second fragments, then remuxed to a regular MP4 when recording stops. Timestamps
  are the capture's variable frame rate and every packet gets the nominal frame duration, exactly as
  on the H.264 path, so the last frame lasts one frame.
- Colour: frames are standard JFIF, full-range BT.601, tagged as such. The decoder converts them to
  the BT.709 limited-range NV12 the compositor samples (`media::color`, one exact affine transform
  per pixel, no trip through 8-bit RGB), so a Motion JPEG recording composites to the same colours
  as a VideoToolbox one; `crates/media/tests/mjpeg.rs` checks this against the hardware encoder.
- Quality: fixed quantizer scale 3. On deliberately dense, worst-case "text" content at 1080p that is
  about 42 dB luma PSNR and ~500 KB per changed frame; ordinary screens are far smaller, and screen
  capture only delivers frames when something changes. Encoding takes ~2 ms per 1080p frame
  (frame-threaded), decoding plus colour conversion ~6–7 ms.
- Every frame is a keyframe, so seeking in the editor is exact and instant.

## OpenH264

### What's pinned

OpenH264 **2.7.0** (released 2026-10-22), the version the `openh264` crate 0.9.10 was generated
from (its bundled upstream is commit `1bca623`, the `v2.7.0` tag). Cisco's files, downloaded and
hashed 2026-11-30; the library hashes match Cisco's `.signed.sha256.txt` files and the list
`openh264-sys2` checks before it loads anything:

| Platform | Download (`.bz2`) | Size | SHA-256 of the download | Library SHA-256 |
| --- | --- | --- | --- | --- |
| Linux x86-64 | https://ciscobinary.openh264.org/libopenh264-2.7.0-linux64.8.so.bz2 | 628,667 B | `44ad0dd2c5af2bac84d26f89f2eb4e268708b8739323d15d33837f7221ce4980` | `1522f873a482923c5ec018a4415e1866898197528828c50f90fd300c94620df3` (1,701,040 B) |
| Windows x64 | https://ciscobinary.openh264.org/openh264-2.7.0-win64.dll.bz2 | 456,237 B | `7073fda55e904ac515f787d9728c4bcf9965ec7c91c9f84eae3f260ef9b9b37c` | `0ef5e7f3b38753b15c13afa0418d4d7805fa228e6adfd3e425bbf758cff1c288` (975,352 B) |
| macOS arm64 | https://ciscobinary.openh264.org/libopenh264-2.7.0-mac-arm64.dylib.bz2 | 467,536 B | `c9f2338359093a3e0628e01717be373c6948994a6070a706d303f052013e2b5f` | `2e1ae3cd10c08328ca03a1f304fd2a1a2a7e5658c6d5a8582101a963f7995ef0` (1,208,304 B) |
| macOS x86-64 | https://ciscobinary.openh264.org/libopenh264-2.7.0-mac-x64.dylib.bz2 | 545,598 B | `ad0da308841f532c14eaf6aee7c2284761862c834561ad2b7af1bfaae13b9130` | `31d38bcbe9348e9b44ca38dd08fa1e2af79ffce6521276449ef05e3cd39136f4` (1,398,128 B) |

macOS always has VideoToolbox; the Mac entries exist for testing. Other platforms (Linux ARM,
Windows ARM) have no pinned entry, so the card says the codec isn't available there.

### How it's installed and used

1. Only when the person clicks **Download OpenH264** (export dialog) or **Download** (Settings →
   Recording) does the app fetch the `.bz2` for its platform from `ciscobinary.openh264.org` over
   HTTPS. Nothing is downloaded on its own, and there's no mirror.
2. The download must have the pinned size and SHA-256. Only then is it unpacked (pure-Rust bzip2,
   size-capped) and the library must also match its pinned size and SHA-256. Nothing is written
   until both match; the file takes its final name only once complete (`.part`, fsync, rename).
3. It's stored in the app's data folder (`codecs/`, see "Removing it" for the paths) with a
   `.sha256` marker.
4. Loading re-hashes the whole file every time (at start-up and after a download), loads it through
   the `openh264` crate's `libloading` API (which checks it against its own list of Cisco hashes),
   encodes a test picture, and only then turns it on. A copy that fails any of this is deleted and
   the person can download it again.
5. Export (and, up to 1440p30, recording) feed it I420 frames; its Annex B output is muxed into the
   same MP4 writer as the hardware encoders: the first picture's SPS/PPS become the `avcC`, packets
   are length-prefixed (FFmpeg's `mov` muxer converts them), keyframes are flagged, repeated
   parameter sets are left out, and every packet gets the nominal frame duration, so the last frame
   has its full length. The output is Constrained Baseline H.264, BT.709, which plays everywhere;
   QuickTime/AVFoundation opens it with the exact duration.

The app never builds OpenH264 from source: the `openh264` crate is used with
`default-features = false, features = ["libloading"]` (the root `Cargo.toml` says why), and
`openh264-sys2`'s build script compiles nothing without its `source` feature.

### Licensing reasoning

- **Why not x264/x265, or FFmpeg's `libopenh264` wrapper?** x264/x265 are GPL, which the app can't
  ship. Any H.264 software encoder we compile and distribute ourselves, OpenH264 from source
  included, would leave us responsible for the H.264 patent royalties. Cisco pays the MPEG LA AVC
  royalties only for its own prebuilt binary.
- **Cisco's conditions.** Cisco's binary license (https://www.openh264.org/BINARY_LICENSE.txt) grants
  the BSD license plus coverage under Cisco's MPEG LA AVC/H.264 patent portfolio license, provided:
  1. *"The Cisco-provided binary is separately downloaded to an end user's device, and not integrated
     into or combined with third party software prior to being downloaded."* The person's computer
     downloads Cisco's unmodified file straight from Cisco, separately from Dollyscope's own
     installer and updates. We never bundle, mirror, repackage or patch it.
  2. *"The end user must have the ability to control (e.g., to enable, disable, or re-enable) the use
     of the Cisco-provided binary."* It's only downloaded when the person asks; Settings → Recording
     → **Remove** turns it off (and deletes it), **Download** turns it back on.
  3. *"Third party software, in the location where end users can control the use of the
     Cisco-provided binary, must display the following text: 'OpenH264 Video Codec provided by
     Cisco Systems, Inc.'"* That text is on the export dialog's download card, in the OpenH264 row of
     Settings → Recording (where it's turned off and on), in the export dialog when an export will
     use it, in the success notification, and in Settings → About.
  4. *"Any third-party software that makes use of the Cisco-provided binary must reproduce all of the
     above text, as well as this last condition, in the EULA and/or in another location where
     licensing information is to be presented to the end user."* The full license text goes into
     THIRD_PARTY_NOTICES.md (entry below); Cisco's FAQ names an "about" or "licenses" file as the
     place when there's no EULA clause. It would be good to point to it from EULA.md as well.
- **Timing.** Cisco's FAQ says products using the binary *"must download it at the time the product
  or project is installed"*. The license conditions above only require a separate download by the
  end user; Dollyscope downloads on the person's request after installation, as Firefox and
  GStreamer-based distributions do. Counsel should confirm this reading.
- **Scope.** Cisco covers only the royalties under MPEG LA's AVC patent pool for its binary, and the
  pool's notice limits the license to personal, non-remunerated use (content providers and
  broadcasters may need their own license). Cisco guarantees nothing about other patent holders.
- **Motion JPEG** uses only baseline JPEG, which is royalty-free, and FFmpeg's LGPL encoder that is
  already part of the dynamically linked FFmpeg build.

## What people see

- **Recording:** nothing different. Settings → Recording → Video encoder says "No hardware H.264
  encoder: new recordings use Motion JPEG (the same picture, in larger files)".
- **Export dialog**, MP4 preset: a card, "This computer has no H.264 encoder", explaining that
  Dollyscope can download Cisco's free OpenH264 codec (about 0.5–0.6 MB) once, straight from Cisco,
  that it can be removed in Settings, and that GIF works without it; the attribution line; a
  **Download OpenH264 (0.6 MB)** button (0.5 MB on Windows and macOS) and a **Cisco's license**
  link. The Export button is
  unavailable until a codec is there. While downloading: a progress bar ("Downloading and
  verifying… 42%"). On failure: the reason (no connection, checksum mismatch, didn't load) and
  **Try Again**. Afterwards: a notification ("H.264 export is ready", with the attribution) and the
  usual MP4 settings, plus a line "H.264 by OpenH264 · OpenH264 Video Codec provided by Cisco
  Systems, Inc.".
- **Settings → Recording → Video encoder:** the H.264 encoder in use (or "No hardware H.264
  encoder"), and on computers without one an OpenH264 row: version, attribution, status (Not
  installed, Downloading, Installed, Failed), the license link and **Download**, **Try Again** or
  **Remove**.
- **Settings → About:** the attribution and whether it's installed.

## Removing it

Settings → Recording → **Remove**. It's turned off at once and its files are deleted (an export in
progress keeps its loaded copy until it finishes; on Windows the file can only be deleted after
that, and Dollyscope says so). Exports then need it again (or a hardware encoder); recordings keep
working with Motion JPEG.

To remove it by hand, quit Dollyscope and delete the `codecs` folder in the app's data folder:

- macOS: `~/Library/Application Support/Dollyscope/codecs/`
- Windows: `%LOCALAPPDATA%\Dollyscope\codecs\`
- Linux: `$XDG_DATA_HOME/Dollyscope/codecs/` (usually `~/.local/share/Dollyscope/codecs/`)

## Platform notes

- **Windows:** Cisco's DLL imports only `KERNEL32.dll` (static C runtime), so it loads on N editions
  without extra runtimes.
- **Linux:** the library needs `libstdc++.so.6`, `libgcc_s`, `libm`, `libpthread` and glibc, present
  on any desktop distribution.
- **macOS:** Cisco's dylibs are signed with Cisco's Developer ID (team `DE8Y96K9QP`). A notarized
  app with the hardened runtime only loads libraries signed by its own team unless it has the
  `com.apple.security.cs.disable-library-validation` entitlement. Since Macs always have
  VideoToolbox this only matters for testing the fallback in a signed build.

## Updating the pinned release

1. Check https://github.com/cisco/openh264/releases and that the `openh264` crate supports the new
   version (its `openh264-sys2/upstream/VERSION` and `src/blobs/hashes-*.txt`); bump the crate.
2. Download each platform's `.bz2` and `.signed.sha256.txt` from `ciscobinary.openh264.org`, hash the
   `.bz2` and the unpacked library, and check the latter against Cisco's file.
3. Update `VERSION` and the `Binary` constants in `crates/media/src/openh264.rs` and the table above.
4. Run the tests below with the new Mac library.

## Tests

- `crates/media/tests/mjpeg.rs`: Motion JPEG recorded like the recorder does, remuxed, decoded:
  variable-frame-rate timestamps, last-frame duration, exact seeking, colours against the source and
  against the hardware H.264 encoder, BGRA input, thumbnails. Runs everywhere.
- `crates/media/tests/openh264.rs`: OpenH264 export (avcC, length-prefixed packets, keyframes,
  duration, colours, audio) and fragmented recording. Runs when `DOLLYSCOPE_OPENH264` points at
  Cisco's library for the platform, e.g.
  `DOLLYSCOPE_OPENH264=/path/to/libopenh264-2.7.0-mac-arm64.dylib cargo test -p dollyscope-media --test openh264`;
  otherwise it prints why and skips.
- `crates/media/src/openh264.rs` and `app/src/codecs.rs` unit tests: hash verification (corrupt,
  truncated, oversized and mismatched downloads, tampered libraries) and the download state machine,
  with local files only.
- `crates/pipeline/tests/export.rs` (`exports_a_motion_jpeg_recording`) and the headless UI test
  `no_h264_encoder_offers_the_openh264_download` in `app/src/tests.rs`.

## THIRD_PARTY_NOTICES.md entry

`THIRD_PARTY_NOTICES.md` is generated by `scripts/notices.sh`, so this belongs in
`packaging/notices/header.md` (replacing the short OpenH264 bullet under "Downloaded on request").
Cisco's condition 4 requires the license text in full. The Rust crates added with this change
(`openh264`, `openh264-sys2` BSD-2-Clause; `libloading` ISC; `wide`, `safe_arch` Zlib/Apache-2.0/MIT;
`bzip2` MIT/Apache-2.0; `libbz2-rs-sys` bzip2-1.0.6) are picked up by cargo-about automatically.

```markdown
## OpenH264 (BSD 2-Clause, with Cisco's AVC/H.264 patent license) — downloaded on request, not shipped

On computers without a hardware H.264 encoder, and only when you ask for it, Dollyscope downloads
Cisco's prebuilt OpenH264 library (version 2.7.0) directly from Cisco (ciscobinary.openh264.org),
checks it against a SHA-256 built into the app, and uses it to encode H.264. You can remove it, and
download it again, in Settings → Recording.

OpenH264 Video Codec provided by Cisco Systems, Inc.

Cisco's license for the binary (http://www.openh264.org/BINARY_LICENSE.txt), reproduced in full:

    About The Cisco-Provided Binary of OpenH264 Video Codec

    Cisco provides this program under the terms of the BSD license.

    Additionally, this binary is licensed under Cisco's AVC/H.264 Patent Portfolio License from MPEG LA,
    at no cost to you, provided that the requirements and conditions shown below in the AVC/H.264
    Patent Portfolio sections are met.

    As with all AVC/H.264 codecs, you may also obtain your own patent license from MPEG LA or from the
    individual patent owners, or proceed at your own risk. Your rights from Cisco under the BSD license
    are not affected by this choice.

    For more information on the OpenH264 binary licensing, please see the OpenH264 FAQ found at
    http://www.openh264.org/faq.html#binary

    A corresponding source code to this binary program is available under the same BSD terms, which can
    be found at http://www.openh264.org

    BSD License

    Copyright © 2014 Cisco Systems, Inc.

    All rights reserved.

    Redistribution and use in source and binary forms, with or without modification, are permitted
    provided that the following conditions are met:

    1. Redistributions of source code must retain the above copyright notice, this list of conditions
    and the following disclaimer.

    2. Redistributions in binary form must reproduce the above copyright notice, this list of conditions
    and the following disclaimer in the documentation and/or other materials provided with the
    distribution.

    THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR
    IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND
    FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
    CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
    DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
    DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER
    IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF
    THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

    AVC/H.264 Patent Portfolio License Notice

    The binary form of this Software is distributed by Cisco under the AVC/H.264 Patent Portfolio
    License from MPEG LA, and is subject to the following requirements, which may or may not be
    applicable to your use of this software:

    THIS PRODUCT IS LICENSED UNDER THE AVC PATENT PORTFOLIO LICENSE FOR THE PERSONAL USE OF A CONSUMER
    OR OTHER USES IN WHICH IT DOES NOT RECEIVE REMUNERATION TO (i) ENCODE VIDEO IN COMPLIANCE WITH THE
    AVC STANDARD ("AVC VIDEO") AND/OR (ii) DECODE AVC VIDEO THAT WAS ENCODED BY A CONSUMER ENGAGED IN A
    PERSONAL ACTIVITY AND/OR WAS OBTAINED FROM A VIDEO PROVIDER LICENSED TO PROVIDE AVC VIDEO. NO
    LICENSE IS GRANTED OR SHALL BE IMPLIED FOR ANY OTHER USE. ADDITIONAL INFORMATION MAY BE OBTAINED
    FROM MPEG LA, L.L.C. SEE HTTP://WWW.MPEGLA.COM

    Accordingly, please be advised that content providers and broadcasters using AVC/H.264 in their
    service may be required to obtain a separate use license from MPEG LA, referred to as "(b)
    sublicenses" in the SUMMARY OF AVC/H.264 LICENSE TERMS from MPEG LA found at
    http://www.openh264.org/mpegla

    AVC/H.264 Patent Portfolio License Conditions

    In addition, the Cisco-provided binary of this Software is licensed under Cisco's license from MPEG
    LA only if the following conditions are met:

    1. The Cisco-provided binary is separately downloaded to an end user's device, and not integrated
    into or combined with third party software prior to being downloaded to the end user's device;

    2. The end user must have the ability to control (e.g., to enable, disable, or re-enable) the use
    of the Cisco-provided binary;

    3. Third party software, in the location where end users can control the use of the Cisco-provided
    binary, must display the following text:

           "OpenH264 Video Codec provided by Cisco Systems, Inc."

    4. Any third-party software that makes use of the Cisco-provided binary must reproduce all of the
    above text, as well as this last condition, in the EULA and/or in another location where licensing
    information is to be presented to the end user.

                              v1.0
```
