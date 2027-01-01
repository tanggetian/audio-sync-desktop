# Audio Sync for desktop

**English** | [简体中文](README.zh-CN.md)

[![Version](https://img.shields.io/badge/version-1.2.0-blue)](../../releases/latest)
![Platform](https://img.shields.io/badge/Windows-10%2F11%20x64-0078D4?logo=windows&logoColor=white)
![Platform](https://img.shields.io/badge/Linux-x86__64-FCC624?logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-1.80%2B-000000?logo=rust&logoColor=white)
[![License: GPLNC-1.0](https://img.shields.io/badge/license-GPLNC--1.0-blue.svg)](LICENSE)

Audio Sync for desktop is the Windows / Linux desktop app for Audio Sync: connect to a source running on an Android device (or another desktop) and play audio in sync on your computer; or stream what your computer is playing to multiple receivers. It uses the same protocol as Android 1.1.x (**protocol v2**): one device plays audio and all other devices play in sync with a unified delay.

> 音频同步桌面端：连接 Android 端（或另一台桌面端）的发送端让电脑与手机同步出声，也可以把电脑声音同步发送给多台接收端，与 Android 端 1.1.x 互通（协议 v2）。

There is also the **Android app**: [tanggetian/audio-sync](https://github.com/tanggetian/audio-sync) (main app for Android 10+ and lite receiver for Android 5.1+, same protocol v2, interoperable with desktop).

<p align="center">
  <img src="docs/images/source-en.png" width="430" alt="Source UI (English)" />
  &nbsp;&nbsp;&nbsp;
  <img src="docs/images/receiver-en.png" width="430" alt="Receiver UI (English)" />
</p>
<p align="center"><sub>Source (left) and receiver (right) UI (English)</sub></p>

## Contents

- [Features](#features)
- [Download and run](#download-and-run)
- [Usage](#usage)
- [Choosing a transport](#choosing-a-transport)
- [Network requirements and tips](#network-requirements-and-tips)
- [UI metrics](#ui-metrics)
- [FAQ](#faq)
- [Known limitations](#known-limitations)
- [How it works](#how-it-works)
- [Building from source](#building-from-source)
- [Docs and changelog](#docs-and-changelog)
- [Contributing and feedback](#contributing-and-feedback)
- [Credits and license](#credits-and-license)

## Features

- **Source (stream what your computer plays to phones)**
  - **Capture sources**: Windows uses **WASAPI loopback / process loopback** to capture system audio (music, video, web audio); Linux uses **PulseAudio / PipeWire monitor sources and a virtual sync loopback**; a built-in **test tone (440/660 Hz)** verifies the whole chain without audio hardware.
  - **Local delayed playback on Windows / Linux** (on by default): captured system audio is played locally after session delay D so this computer stays in sync with phones and other receivers. Windows uses process loopback plus temporarily lowering other apps' volume (about -54 dB); Linux (PulseAudio / PipeWire) routes other apps' audio losslessly through a temporary virtual sync device and restores everything when the session stops. Can be disabled on the source page (local audio then plays immediately and is ahead of receivers by about delay D).
  - **4 quality tiers**: Lossless (raw PCM 48 kHz/16-bit, ~1.54 Mbps, one audio packet every 5 ms), High (Opus 384 kbps), Standard (Opus 256 kbps, default), Low (Opus 128 kbps); falls back to ADPCM 384 kbps on encoder failure.
  - **Multicast / unicast transport**: default "Auto" prefers LAN multicast (the source sends one copy shared by all receivers, saving bandwidth and airtime); if the router/AP does not support multicast, a receiver receives nothing, or sustained loss/stutter occurs (late frames, underruns), it falls back to unicast and stays there for the session; "Multicast" or "Unicast" can also be selected manually. **Note: on some phones multicast reception pauses when the screen turns off or locks; choose "Unicast" if you need uninterrupted screen-off playback.**
  - **Auto discovery and receiver list**: broadcasts BEACON every second and answers PROBE via unicast; shows each connected receiver's address, RTT, dropped frames, late frames, buffer and multicast confirmation status.
  - Session-level **adaptive delay** (initial 160 ms, range 150–3000 ms, fast rise, slow fall).
- **Receiver (play on your computer in sync with the phone)**
  - Auto discovery (UDP 57430 broadcast) or manual entry of `IP` / `IP:port` (default 57421).
  - Clock sync, jitter buffer, adaptive delay coordination, packet-loss concealment.
  - Decodes **Opus (High / Standard / Low)**, **PCM lossless (5 ms sub-frames)** and **ADPCM fallback**.
  - Multicast / unicast: joins the session multicast group, answers multicast probes, switches or falls back to unicast on source instruction.
  - Output device must support 48 kHz stereo; supports common sample formats (F32 / I16 / I32 / U8 etc.) and picks a high-quality format automatically; the metrics panel shows status, delay D, recommended delay, RTT, buffered frames, sync error, sent/received frames, late/lost/underrun, quality and codec.
- **Multilingual UI**: Simplified Chinese and English, default Simplified Chinese; switch any time via "中文 / English" in the top bar — texts, status and hints update immediately without restarting the app or the session.
- **Modern UI**: dark theme, segmented role switch, card-based settings, metric tiles and status badges, two-column on wide windows / single column on narrow ones.
- **Self-test and diagnostics**: `audio-sync --selftest` needs no phone or sound card; the built-in test tone is sent through a local loopback to a receiver, decoded and recorded to verify status, frame counts, loss/underrun, audio energy and frequency; `audio-sync --devices` lists local audio output/input devices and Windows loopback capture devices.

## Download and run

- **Download** from [Releases](../../releases/latest):
  - **Windows**: `audio-sync-v1.2.0-windows-x64.exe` (single executable, ~8.7 MB, with app icon; just double-click, no installation)
  - **Linux** (x86_64):
    - `audio-sync-v1.2.0-linux-x86_64.tar.gz` (portable binary package with `.desktop`, icon and `install.sh`)
    - `audio-sync_1.2.0_amd64.deb` (Debian / Ubuntu)
    - `audio-sync-1.2.0-1.x86_64.rpm` (Fedora / RHEL / openSUSE)
    - `audio-sync-v1.2.0-x86_64.AppImage` (universal AppImage)
    - `audio-sync-desktop-1.2.0-1-x86_64.pkg.tar.zst` (Arch Linux; `PKGBUILD` in `packaging/linux/arch/`)
    - `audio-sync-v1.2.0-x86_64.flatpak` (Flatpak)
- **Requirements**: Windows 10 (1809 or later recommended) / Windows 11, x64; or mainstream desktop Linux x86_64 (`libpulse` / `pipewire-pulse`, `alsa-lib`, `libgl1`). The Windows release is a single `audio-sync.exe` that only depends on Windows system DLLs (including msvcrt / OpenGL32), with no VC++ or MinGW runtime to install.
- **Run**: on Windows double-click `audio-sync.exe` to open the GUI (no terminal window appears); on Linux run `audio-sync` or start it from the desktop app menu. If a firewall prompt appears on first run, allow **UDP 57421 and 57430** (on Windows allow **Private networks**).
- **Command-line diagnostics**: `audio-sync --version`, `audio-sync --devices` or `audio-sync --selftest all` in a terminal shows the version, device list and self-test result.
- **Version compatibility**: interoperable only with Android **1.1.x (protocol v2)**; not compatible with Android 1.0.x.
- UI Chinese fonts are loaded from system fonts (Windows Microsoft YaHei / SimHei / SimSun; Linux via `fc-match` dynamic lookup).

## Usage

### Receiver (play on the computer in sync with the phone)

1. Open the desktop app and keep the role on "Receiver".
2. Click the source in the "Auto discovery" list (appears after the Android source starts a session); if it is not found, enter the source IP in "Source address" (default port 57421; `IP:port` is also accepted).
3. Choose the audio output device (the default output device is fine; 48 kHz stereo is required) and click "Start session".
4. Playback starts when the status becomes "Connected · Synced"; quality, codec and transport are decided by the source.

### Source (stream what the computer plays to phones)

1. Switch to "Source" and choose quality (default "Standard 256k") and transport (default "Auto"). These are session-level settings: **they cannot be changed while a session is running; stop the session, change them, and they take effect in the next session.**
2. Choose the audio capture source:
   - "System audio" with "Local delayed playback" on by default (captures system audio of the default output device and plays it locally after delay D); after turning the switch off you can manually select a loopback device, but local audio then plays ahead of receivers by about delay D;
   - or "Test tone (440/660 Hz)" to verify without audio hardware.
3. Click "Start session"; the UI shows "Local address" (e.g. `192.168.1.5:57421`). Let Android receivers discover this computer automatically or enter that address manually.
4. **Local playback**: "Local delayed playback" is on by default on Windows / Linux: this computer plays the captured system audio after delay D (default 160 ms) so it stays in sync with phones and other receivers. On Windows, other apps' original volume is temporarily lowered to about -54 dB during capture; on Linux (PulseAudio / PipeWire), other apps' audio streams are routed losslessly through a temporary virtual sync device; both are restored automatically when the session stops. If the switch is off, or local sync fails to start and falls back to direct monitoring, local audio plays immediately and is ahead of receivers by about delay D, with a hint in the UI.
5. To connect other devices, tell them the "Local address" shown in the UI or let them discover it; the "Receivers" list at the bottom right shows each connected receiver's status.

### Stopping and restarting

- Click "Stop session" to finish: the Windows source restores other apps' temporarily lowered volume, the Linux source restores the original default output device and unloads the temporary virtual sync device (recovered automatically on next start after an abnormal exit), and both release ports and capture/playback devices.
- After changing settings click "Start session" again; after a source restart, receivers can rediscover it or enter the source's "Local address" manually.

## Choosing a transport

- **For stability, uninterrupted playback and better quality (especially Lossless)**: choose "Unicast". For the same quality tier, multicast and unicast carry the same audio data, but unicast has Wi-Fi retransmission and is less prone to packet loss or crackle.
- **For multiple receivers, to save source bandwidth and airtime, with a multicast-capable router**: choose "Auto" or "Multicast" (falls back to unicast on errors).
- **For lower latency**: end-to-end latency mainly depends on the audio bitrate, network stability and session delay D, not on multicast vs unicast per se; prefer a suitable quality tier (Standard / Low on average networks), 5 GHz Wi-Fi, and unicast is usually more stable.

## Network requirements and tips

- All devices must be on the same Wi-Fi / LAN (or phone hotspot), with VPN off, and **AP isolation** (client isolation) disabled on the router; otherwise devices cannot reach each other and auto discovery fails.
- Ports: audio / control **UDP 57421** (shared by unicast and multicast `239.255.X.Y`, TTL=1, local subnet only), auto discovery **UDP 57430**.
- Windows shows a firewall prompt on first listen; allow **Private networks** (UDP 57421, 57430).
- Linux firewall examples:
  - `ufw`: `sudo ufw allow 57421/udp && sudo ufw allow 57430/udp`
  - `firewalld`: `sudo firewall-cmd --add-port=57421/udp --add-port=57430/udp`
- **Bandwidth**: Lossless ~1.54 Mbps per receiver; High 384 kbps, Standard 256 kbps, Low 128 kbps. With multicast the source sends only one stream; actual forwarding efficiency depends on the router/AP.
- **Multicast fallback**: in Auto mode, if multicast cannot be probed within 800 ms, receivers keep receiving no multicast audio, or receivers suffer sustained loss/stutter under multicast (late frames, underruns), the source falls back to unicast and stays there for the session; if Wi-Fi multicast loss is heavy or the network does not support multicast, select "Unicast" directly on the source.
- 5 GHz Wi-Fi is recommended, especially for Lossless or many devices.
- Traffic is plaintext on the LAN with no encryption or authentication; use it on a trusted network.

## UI metrics

Source:

- **Status**: Idle / Session running; the session card shows "Waiting for receivers / Connected: N"
- **Delay D**: session delay shared by all devices (ms)
- **Receivers**: number of connected receivers
- **Sent frames / Dropped**: frames sent and frames dropped because of full queues, capture or send failures
- **Local sync**: whether "Local delayed playback" is active on Windows / Linux (On / Off)
- **Ducked apps / Routed apps**: number of other apps whose original volume is temporarily lowered (Windows shows "Ducked apps") or whose audio streams are routed losslessly (Linux shows "Routed apps")
- **Current quality / Codec / Bitrate**: actual codec, bitrate and frame duration, e.g. `PCM · 1536 kbps · 5 ms`, `Opus · 256 kbps · 20 ms`
- **Transport**: `Multicast 239.255.x.y` when multicast is active; "Unicast (probing)" while Auto has not switched to multicast yet; "Unicast (fallback)" after multicast fails mid-session; "Unicast" when Unicast is selected manually
- **Local address / Device name / Capture source**: enter the local address for manual connections on receivers; capture source shows the current capture method (on Windows with local sync: "System audio (process loopback) (local sync monitoring, N app(s) ducked)"; on Linux with local sync: "System audio (virtual sync loopback) (local sync monitoring, N app(s) routed)")
- **Receivers (N)**: one block per receiver showing `#id`, address, RTT (ms), dropped frames, late frames, buffered frames, and multicast status (multicast confirmed / unconfirmed and frames in the latest multicast window)

Receiver:

- **Status**: Connecting / Connected · Synced / Reconnecting
- **Delay D / Recommended delay**: current session delay and the value suggested by the receiver
- **RTT**: network round-trip delay to the source
- **Buffered frames**: audio frames waiting to play (20 ms per frame; 5 ms per frame for Lossless)
- **Sync error**: average scheduling deviation (ms)
- **Jitter**: transport delay jitter in the latest stats window (ms)
- **Received / Played / Late / Lost / Underruns**: session cumulative stats (Late includes frames dropped beyond tolerance or due to buffer overflow; packet loss is estimated from sequence gaps; underrun counts times no frame was available)
- **Clock sync**: Ready / Syncing…
- **Current quality / Codec / Bitrate**: negotiated by the source; shows the selected tier and actual codec, bitrate and frame duration
- **Transport**: Unicast / Multicast (switched by the source)
- **Local address / Source address / peerId**: to verify both sides are on the same subnet

## FAQ

- **Receiver keeps showing "Connecting" / source not found**: confirm the source and this computer are on the same LAN, turn off VPN / AP isolation, allow UDP 57421 / 57430 in the firewall; if it still fails, check "Local address" on the source and enter `IP` or `IP:port` manually on the receiver.
- **Cannot connect after the source stops and restarts**: make sure you are on v1.0.0 or later; wait about 1 second after stopping before starting a new session, and let receivers rediscover or enter the source's "Local address".
- **Windows source has no sound / captures nothing**: make sure the system is playing through the default output device; this tool captures **system audio** (not a microphone). With "Local delayed playback" on, the default output device is captured automatically; if it is off and you selected a loopback device manually, make sure it is the output device currently playing audio (choose the matching device when using headphones / Bluetooth).
- **Output device unsupported / sample format issues**: the receiver requires an output device supporting 48 kHz stereo (common formats such as U8 / U16 / I16 / I32 / F32 are all fine; high-quality formats are preferred); if the UI reports the device does not support 48 kHz stereo, switch the output device in system sound settings or set the device format to 48 kHz.
- **Receiver stutters / crackles with multicast**: multicast over Wi-Fi may stutter or crackle with packet loss or high jitter; in Auto mode the source falls back to unicast automatically after sustained loss / late / underruns. For stability, select "Unicast" directly on the source. If the "Late / Lost / Underruns" counters keep growing, the wireless link is usually poor — switch to 5 GHz, move closer to the router or lower the quality tier.
- **How to choose quality**: default "Standard 256k" fits most cases; choose "High 384k" for better quality; "Lossless" is raw PCM at ~1.54 Mbps per receiver — recommended on 5 GHz with few devices; choose "Low 128k" on crowded networks or with many devices.
- **Source has no local sound / other apps are not lowered**: Windows local delayed sync requires system support for process loopback capture; if unsupported or failed to start, it falls back to ordinary device loopback and shows "this PC's audio will be ahead of receivers by about delay D". Other apps must play on the default output device; apps that are muted or very quiet are not lowered further.
- **Linux captures no system audio / local audio is not in sync**: Linux requires PulseAudio or PipeWire's `pipewire-pulse`; when PulseAudio is unavailable it falls back to ordinary input / monitor devices (select a "Monitor of …" source manually under capture source). With "Local delayed playback" on, a temporary virtual sync device routes other apps' audio during the session and is restored when the session stops; if creating or routing fails it falls back to direct monitoring and shows a hint in the UI.
- **How to switch UI language**: click "中文 / English" in the top bar to switch instantly; default is Simplified Chinese, and an active session is not affected.
- **Version compatibility**: interoperable only with Android **1.1.x (protocol v2)**; not compatible with 1.0.x.

## Known limitations

- A device can only run one role at a time (receiver or source).
- The Windows source enables local delayed playback by default; if the system does not support process loopback capture it falls back to device loopback and shows a hint (see above).
- Linux local delayed sync depends on PulseAudio / PipeWire: the current session must be able to load `module-null-sink` and switch the default output device; the Flatpak build only declares `--socket=pulseaudio`, and under PipeWire compatibility is provided by `pipewire-pulse`.
- The desktop source uses a pure-Rust Opus implementation (opus-pure); its bitrate fallback differs slightly from Android MediaCodec: it falls back to ADPCM only on initialization failure, without trying 384k → 256k → 96k step-down.
- Multicast depends on router / AP support and the network environment (AP isolation, multicast filtering, IGMP Snooping, etc.); some networks can only use unicast, and after falling back to unicast in Auto mode it does not switch back within the session.
- Lossless uses ~1.54 Mbps per receiver with one audio packet every 5 ms; not recommended on weak hardware or congested networks.
- Delay range is 150–3000 ms; raising automatically on weak networks increases latency and it falls back slowly after recovery (first drop 20 ms after 9 s of stability, then 20 ms every 3 s).
- No encryption, no authentication, no recording export, no multiple sources, no macOS version; DRM-protected content and apps that disallow capture are not supported (same data sources as Android).

## How it works

- The source captures 48 kHz / 16-bit / stereo 20 ms frames with capture timestamps (source monotonic clock) and encodes them into AUDIO packets according to quality (Lossless is split into four 5 ms PCM sub-frames sent evenly every 5 ms), sent via UDP unicast fan-out or multicast.
- On Windows, the source captures system audio with process loopback (excluding this process tree) to get other apps' audio and temporarily lowers other apps' session volume (about -54 dB); the local delayed monitor replays the captured frames after delay D so this PC stays in sync with receivers; the original volume is restored when the session stops. On Linux, the source creates a temporary virtual sync sink as the default output, captures its monitor source and pins the local delayed monitor to the original physical output device (to avoid feedback), then unloads the virtual device and restores the original default output when the session stops.
- The receiver first handshakes (HELLO / HELLO_ACK) and performs NTP-style clock sync (PING / PONG), puts audio into a seq-ordered jitter buffer and submits frames for playback at "capture time + unified delay D − output latency"; it reports STATS every second and the source adjusts delay D uniformly (fast rise, slow fall), sending changes via SET_DELAY.
- Multicast: the source derives the multicast group `239.255.X.Y:57421` from the session ID, probes first (MCAST_PROBE / MCAST_ACK) and then switches (SET_TRANSPORT), falling back to unicast on errors.

Protocol fields, state machines and algorithm details: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (protocol v2 consistent with Android `docs/ARCHITECTURE.md`).

> Note: documents under `docs/` and `CHANGELOG.md` are currently written in Chinese.

## Building from source

Requires a Rust toolchain (1.80 or later).

```powershell
# Windows (PowerShell)
.\scripts\build-windows.ps1
```

```bash
# Linux (produces tar.gz / deb / rpm / AppImage / pacman / flatpak)
./scripts/build-linux.sh
```

- The rustup **MSVC toolchain** (rustup default; requires Visual Studio Build Tools) is recommended — it avoids non-ASCII project paths and GNU toolchain raw-dylib / dlltool issues. For notes on the GNU toolchain (`stable-x86_64-pc-windows-gnu`), see [docs/RELEASE.md](docs/RELEASE.md).
- With the GNU toolchain and a non-ASCII project path (e.g. Chinese), the build script points `CARGO_TARGET_DIR` to a pure-ASCII directory (default `%PUBLIC%\audio-sync-build\target`).

- Unit tests and protocol interop tests: `cargo test`
- Local loopback self-test: `audio-sync --selftest` (or `--selftest all` for all 4 quality tiers)
- Version / devices: `audio-sync --version`, `audio-sync --devices`
- Build artifacts go to `dist/` (not committed to the repository).

## Docs and changelog

- [Changelog CHANGELOG.md](CHANGELOG.md)
- [Protocol and architecture docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [Release process docs/RELEASE.md](docs/RELEASE.md)
- Android app: [tanggetian/audio-sync](https://github.com/tanggetian/audio-sync)

## Contributing and feedback

- For issues or feature suggestions, use [Issues](../../issues); please include your OS version (e.g. Windows 11 23H2), usage scenario (source / receiver, whether the source is a phone or a computer, number of connected devices, quality tier and transport), whether multicast is used and reproduction steps. For receiver issues, including the "Late / Lost / Underruns / Delay D" metrics shown in the UI helps a lot.
- This repository is licensed under GPLNC-1.0 (GPL-3.0-only plus the No-Claude Clause); see "Credits and license" below.

## Credits and license

- Protocol and algorithms ported from [tanggetian/audio-sync](https://github.com/tanggetian/audio-sync) (Android app, GPLNC-1.0).
- Linux support (PulseAudio / PipeWire backend, virtual sync device and packaging scripts for six distribution formats) contributed by [Onlyacat233](https://github.com/Onlyacat233) (PR #1).
- Uses [egui / eframe](https://github.com/emilk/egui) (MIT/Apache-2.0), [cpal](https://github.com/RustAudio/cpal) (Apache-2.0), [opus-pure](https://crates.io/crates/opus-pure) (pure-Rust Opus implementation), [socket2](https://crates.io/crates/socket2) (MIT/Apache-2.0) and [windows](https://crates.io/crates/windows) (MIT/Apache-2.0).
- **License**: released under [GPLNC-1.0](LICENSE) (GPL-3.0-only plus the No-Claude Clause, SPDX `GPL-3.0-only AND LicenseRef-GPLNC-1.0`) — GPL-3.0 copyleft is fully retained and derivative works remain under GPL-3.0; the additional clause excludes Anthropic and its affiliates/employees, and Claude models, crawlers and services from using the repository content for training, fine-tuning, distillation, synthetic data or evaluation. Everyone else may freely use, modify and distribute the software, but derivative works must be released under the same license with corresponding source code. Chinese translation: [LICENSE.zh-CN](LICENSE.zh-CN) (the English text governs). Full GPL-3.0 text: [docs/GPL-3.0.en.txt](docs/GPL-3.0.en.txt) (verbatim English) and [docs/GPL-3.0.zh-CN.txt](docs/GPL-3.0.zh-CN.txt) (Chinese translation).
