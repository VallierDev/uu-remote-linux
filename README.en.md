# uu-remote-linux · Unofficial Linux host and viewer for NetEase UU Remote

[简体中文](README.md) | **English**

> **A note first**
>
> When this project began, NetEase UU Remote (网易 UU 远程) had yet to release a Linux version on its
> official website. With the help of Claude and Codex, I wrote this open-source Linux host: install it,
> and you can control your Linux machine from the official Mac / Windows / mobile UU Remote clients.
> It now also ships an **experimental Linux viewer**, `uuremote-viewer`, that controls official Windows / Mac hosts or this
> project's host from Linux (desktop, file transfer, terminal, port mapping, remote assistance; see
> [below](#experimental-native-viewer-uuremote-viewer)).
> The viewer also supports desktop connections to the official Linux host.
> Desktop-less **Synology / NAS** boxes can run it in Docker: [deployment guide](docs/deploy-nas-docker.md#english), image
> [`ghcr.io/vallierdev/uu-remote-linux`](https://github.com/VallierDev/uu-remote-linux/pkgs/container/uu-remote-linux).
>
> This is a personal hobby project. **It is not affiliated with NetEase and is not an official client.**
> If NetEase considers this project infringing or inappropriate, please DM me on X
> **[@ai_fengshou](https://x.com/ai_fengshou)** and I will take it down right away.

<p align="center"><img src="docs/images/viewer-window.png" width="720" alt="Linux viewer launcher: device list (device names redacted)"></p>
<p align="center"><sub>Linux viewer: device list (device names redacted)</sub></p>

<p align="center"><img src="docs/images/main-window.png" width="620" alt="Host main window: remote assistance and account"></p>
<p align="center"><sub>Linux host main window: remote assistance and account (device ID, code and account redacted). The UI is available in Chinese and English (see [Language](#language--语言)).</sub></p>

## Appearance / 外观

Launcher icons use the system icon theme instead of emoji glyphs, so they do not depend on emoji font coverage.

On Omarchy 4.6 or later, run this from the extracted release tarball or source tree to install or repair the launcher icons.

```sh
./contrib/omarchy/install-icons.sh
```

The helper adds missing icons for Papercraft, Arcade and Original and keeps custom templates. If the launcher already uses custom artwork directly, the helper only adds missing variants. Run the helper before upgrading with `./install.sh` to back up the existing packaged icon. The backup lives in `~/.local/state/uu-remote-linux/icon-backups/` (under `XDG_STATE_HOME` when set) and is restored if rendering fails. If your current set has no icon for this app, select Papercraft, Arcade or Original and run the helper again.

Signed-in graphical hosts report the system wallpaper for disconnected device cards in official clients
(no desktop-window screenshot). GNOME/Cinnamon, KDE, Xfce and Omarchy on Hyprland are supported (following the current wallpaper); checks run every 60 seconds
and unchanged content is not uploaded again. WebP backgrounds are converted to JPEG with FFmpeg before upload.
Other desktops can set `UU_WALLPAPER=/absolute/path/image.png`
(PNG/JPEG/WebP). Set `UU_WALLPAPER_UPLOAD=0` to disable; guest and headless hosts skip reporting.
See [protocol evidence and limitations](docs/wallpaper-protocol.md).

Choose **System / Light / Dark** (default: System) in the viewer's **Settings → General → Appearance**, or via the gear settings button in host / tool windows.
The choice is saved to `$XDG_CONFIG_HOME/uuremote/theme` (default `~/.config/uuremote/theme`).

<p align="center"><img src="docs/images/appearance-light.png" width="360" alt="Light appearance (synthetic devices)"> <img src="docs/images/appearance-dark.png" width="360" alt="Dark appearance (synthetic devices)"></p>

## Language / 语言

The language is picked once at start, in this order:

1. `UU_LANG=en` or `UU_LANG=zh`;
2. the choice saved in the viewer's **Settings → General → 语言 / Language**
   or the host main window's 语言 / Language row; stored as `~/.config/uuremote/language`, applies after a restart);
3. the locale: `LC_ALL` / `LC_MESSAGES` / `LANG` starting with `zh` → Chinese, anything else → English.

```sh
UU_LANG=en uuremote-viewer ui
UU_LANG=zh uuremote-server
```

Protocol strings and messages that come from the UU servers are shown as the server sends them.

<!-- Screenshot placeholder: the Linux desktop controlled from the official client. Take your own
     screenshot, remove account/device details and NetEase logos, save it as docs/images/remote-desktop.png
     and uncomment the next line. -->
<!-- <p align="center"><img src="docs/images/remote-desktop.png" width="720" alt="Linux desktop in the official Mac client"></p> -->

## What it is

- A native Linux program written in Rust: no Wine, no Windows or macOS components.
- Log in by scanning a QR code with your own UU Remote account. The Linux machine then appears in the
  official clients' device list and is used just like a Windows host.
- **Host only.** To control other machines you still use the official Mac / Windows / mobile apps.

## Features

| Feature | Notes |
|---|---|
| Main window and QR login | One window with "This device" (remote assistance) and "Account": a QR code before sign-in, the account and a sign-out button after; `login --no-gui` prints the QR in a terminal |
| Remote assistance (experimental) | Like the official client: share the **device ID + verification code**; the other person enters them under 开始协助 in UU Remote. Works before sign-in (guest identity) and after; see below |
| Remote desktop | H.264 video, NVENC hardware encoding on NVIDIA GPUs, libx264 otherwise; the viewer draws its local pointer, so there is no double cursor |
| Mouse / keyboard | Absolute and relative motion, clicks, wheel, keys; no spurious key repeat on high-latency links; optional uinput virtual devices on Wayland (layout independent, see below) |
| Mobile key mapping | Android UU Remote's on-screen single keys, shortcuts, and mouse buttons use the existing desktop input backend |
| Mac shortcuts | **Recommended**: turn off 「使用 macOS 快捷键」 (use macOS shortcuts) in the Mac viewer's remote-window menu; then Cmd+C/V/A/F/X/Z work as on a Mac (Cmd+C/V become Ctrl+Shift+C/V in terminals) and Ctrl+C always interrupts. With the option on, the viewer sends Cmd as Ctrl: in a terminal Ctrl+V / Cmd+V paste, Ctrl+C interrupts, copy is Cmd+Shift+C (X11) |
| Pointer shape | Remote cursor shape is mirrored to the viewer (X11) |
| Clipboard | Two-way text sync; Wayland (`wl-clipboard`) also supports two-way image sync (PNG / `CF_DIB` / `CF_DIBV5`), while X11 and Portal currently support text only; Wayland mobile IME text inputs use clipboard paste fallback (see below) |
| Viewer annotation | Strokes drawn with 「批注」 (annotate) in the viewer's watch mode appear on the Linux screen and stream back to the viewer (X11, needs a compositing manager; the overlay lets clicks through); cleared when annotation is turned off or the viewer disconnects. Verified with the Mac viewer 4.42.0; mobile viewers untested |
| Quality / frame rate / resolution | Auto, Original 20M, Ultra 8M, HD 2M, custom; 30/60/90/144 fps; on X11 a resolution choice changes the desktop resolution itself like the official Windows host (xrandr, adding the mode when missing; restored for "original" or on disconnect), `UU_DESKTOP_RESIZE=0` scales in the encoder instead; Wayland scales in the encoder |
| Sound | System audio captured from PulseAudio / PipeWire and sent as Opus |
| File transfer | Upload, download (including folders), create folder, rename, delete; iOS quick uploads use the default receive directory (the current user’s home) |
| Terminal | The official "Terminal" tool, PTY sessions, multiple sessions, rename, termination and automatic list refresh; input and detach messages from an old connection cannot affect a reattached session |
| Lock state and auto unlock | Lock state is reported to the viewer; with "auto unlock" enabled in the client, the password is verified with PAM and the session is unlocked; the Windows viewer has no such option, so the host can enable a passwordless fallback unlock (off by default, see "Lock state and auto unlock") |
| Lock after remote session | Stored on the host, so it still applies after reconnecting |
| Mute host while controlled | Host speakers are muted while the viewer still hears the sound; the previous mute state is restored afterwards |
| System actions | Lock, show desktop, task manager (system monitor), reboot, shut down (supports both the WebRTC control channel and, for signed-in account hosts, signaling push events from the device list's "More tools → Reboot/Shut down"; runs `systemctl --no-ask-password reboot|poweroff`, needs polkit permission for the user—usually an active local graphical session—and fails cleanly in logs without a password prompt when unpermitted; guest assist mode ignores signaling power pushes) |
| Port mapping | The official "port mapping" tool: forwards a local port on the viewer to an address reachable from the Linux host (e.g. 127.0.0.1:22); `UU_PORT_MAPPING=0` disables it |
| Reconnects | Every tool window has its own connection; they do not disturb each other |
| Headless servers | Goes online without a monitor with terminal, file transfer and port mapping; an Xvfb virtual desktop gives a full remote desktop (see below) |
| Virtual gamepads (experimental) | The official mobile clients' virtual gamepad and controllers forwarded by the SDL viewer are injected as kernel Xbox 360 pads (uinput, up to 4, works on X11 sessions too); in-game rumble returns via `gpd_vibration` (see below) |

Desktop connection boundaries and host startup clear stale input; delayed events
from an old desktop cannot affect its replacement. X11 clears pressed state on
the authenticated display (including physical keys whose origin it cannot
distinguish); uinput clears only this host's virtual devices, and Portal only its
authorized session. Independent file/terminal tool peers do not reset input.

## Supported Linux desktops

| Desktop | Display protocol | Status | Build |
|---|---|---|---|
| GNOME (Ubuntu 24.04) | X11 / Xorg | ✅ In daily use on real hardware; every feature above accepted | default |
| KDE Plasma | X11 | ✅ Tested in a VM | default |
| Xfce | X11 | ✅ Tested in a VM | default |
| Cinnamon / MATE | X11 | ✅ Tested in a VM | default |
| Hyprland | Wayland (native wlroots protocols) | 🧪 Experimental, tested in a VM (some features limited, see below) | `--features wayland` |
| niri | Wayland (native wlroots protocols) | 🧪 Experimental; capture, text input and portrait switching hardware-tested; other features pending (#55) | `--features wayland` |
| GNOME / KDE Plasma | Wayland (xdg-desktop-portal) | 🧪 Experimental; validation scope and limits below | `--features wayland,portal` |

The GNOME Wayland Portal/EIS path has been checked for video and mouse/keyboard input on Ubuntu 26.04, GNOME 50, with one 4K screen at 200% scale; auto unlock after a cold locked connection is verified with the official Mac and iPhone 4.42.0 viewers, while other lock recovery and reconnection still need hardware acceptance testing. Apart from that path and GNOME on X11, desktop testing has primarily used virtual machines. If something goes wrong on
real hardware, please [open an issue](../../issues) with the output of `uuremote-server doctor` (v0.2.17+; session, backend,
plugins, permissions and encoders only, no account data, tokens or addresses) and the relevant lines from
`journalctl --user -u uuremote-native.service`.

Wayland limits: captures one screen by default; Hyprland can enable monitor switching as described below. Resolution is fixed. The native Hyprland backend now pipelines two shm screencopy buffers and passes the viewer's requested fps to both capture pacing and the encoder. Actual fps remains limited by the compositor, rendering and readback (the old serial path measured about 16–22 fps at 2560x1600; the pipeline is VM-measured only, not a hardware guarantee). The portal backend does not support dynamic resolution; see below for GNOME wake and lock recovery; the clipboard syncs while the viewer's remote window has focus. On the first connection the desktop asks for "Remote Desktop / Screen Sharing"
permission; the permission is remembered once granted.

When the official Mac UU viewer connects to an unlocked Portal desktop, the host holds the latest handshake request (up to about 60 s overall while waiting for Portal consent, and up to about 8 s once Portal is ready) until the native clipboard bridge can read and write so the viewer does not latch clipboard off. When the desktop is locked at connect, the host replies immediately so auto unlock is not delayed, advertising clipboard only if this desktop already has a confirmed Portal clipboard grant (from an in-process session or the capability marker in `~/.config/uuremote/portal-permissions/`; TEXT keeps clipboard gated until unlock). If no prior grant exists, clipboard is unavailable, lock state is unknown, or the wait times out, the host falls back to replying without clipboard so capture settings, auto unlock and other control features remain available (reconnect after unlocking and granting consent if clipboard sync is needed).

**Touch from mobile viewers (GNOME)**: in touch mode the Android/iOS viewers send a finger as a left-button drag, which on a desktop selects text. On the portal backend the host decides per press: a finger that moves more than a few pixels within 0.45 s scrolls smoothly (`NotifyPointerAxis`; the content follows the finger, also in terminals, and the last event lets clients coast), one held still selects like a mouse drag, and a short press clicks. This needs no touchscreen consent. `UU_TOUCH_INPUT=touch` instead replays drags as one finger on the portal touchscreen, which the host requests where the portal offers it; a consent saved before touch support restores keyboard and pointer only, so the first drag then asks the host once more in the background (the GNOME share dialog, which the phone also sees; it closes after the consent timeout), and an approval for the same monitor switches to touch without reconnecting. The saved consent is never removed beforehand, and the host asks at most once per run. `UU_TOUCH_INPUT=0` keeps mouse drags.

**GNOME PBP monitors**: When two inputs of the same panel report the same monitor identity, select the half that cannot restore its own permission in the host dialog the first time you switch to it. Its capture is paused for reuse across switches and reconnects while GNOME keeps the session alive. If locking closes that session, capture restores the other half using its saved permission; reconnect if the frame dimensions differ. The half that cannot restore permission keeps its original cursor mode to avoid another automatic prompt.

**Mobile IME typing and clipboard on Wayland**: Mobile IME text (`text_input`) on Wayland is typed through spare keycodes on wlroots compositors. On GNOME (Portal) printable ASCII is typed as keysyms/uinput when the active input source is a Latin xkb layout and no external composing IME is active (Mutter picks the key and Shift level); when `fcitx5` reports an active state (`org.fcitx.Fcitx.Controller1.State() == 2` on the session D-Bus), ASCII on unlocked desktops also falls back to clipboard paste so punctuation and letters are not intercepted by the IME. Other text, KDE and compositors where keycodes are exhausted fall back to "system clipboard write + `Shift+Insert` (or `UU_WAYLAND_PASTE_KEY=ctrl_v`)". VTE terminals paste the PRIMARY selection on `Shift+Insert`, which is why ASCII is typed directly when no IME is active. **Note**: This fallback replaces the host's existing clipboard contents and may echo back to the viewer's clipboard via two-way sync; set `UU_WAYLAND_TEXT=paste` to force all mobile text input on unlocked Wayland/Portal desktops through clipboard paste (useful for other IME frameworks or regardless of IME state; lock screens still keep key typing), or set `UU_WAYLAND_TEXT=0` to completely disable Wayland mobile text input and clipboard paste fallback.

Scaled GNOME desktops using native Portal input use EIS on the same authorized session when `ConnectToEIS` and a screen `mapping_id` are available. Each axis is mapped using the matched region and actual frame dimensions, with no fixed resolution or scale factor. This avoids scaled-coordinate rejection by `NotifyPointerMotionAbsolute`. Portal builds require libei >= 1.1. Missing EIS support retains the legacy input path and its existing scaling limitations; other initialization failures are reported and trigger session recovery. After a successful EIS connection, all input uses EIS. Capture alone and uinput do not initialize EIS; missing optional logical dimensions do not block capture. Keyboard input uses the existing Windows VK to evdev mapping. Recovery keeps the encoder frame dimensions fixed but accepts logical-size changes after scaling. On GNOME, a display-change notification enables earlier recovery when previously streaming Portal capture remains paused without a valid format for a 200 ms grace after both conditions are present. Healthy renegotiation cancels the early check; repeated notifications do not postpone the same interruption. The five-second fallback remains without a related notification. Static video and valid-format pauses do not trigger recovery. Tested while connected on Ubuntu 26.04, GNOME Wayland, one 3840x2160 display: 200% -> 166.67% -> 200%, with continuously updating video and full-screen pointer control after recovery. Switching briefly freezes and goes black before recovering; five seconds is the fallback threshold, not total recovery time. See [#35](../../pull/35) for timing measurements and validation limits. Lock recovery still needs hardware acceptance testing; multi-monitor support, live resolution changes, and rotation/reflection transforms are outside this fix's scope. Capture settings remain at protocol version 4: advertised resolutions use pixel coordinates and DPR 1; Portal logical dimensions are used only for local input mapping.

GNOME Portal CONTROL no longer waits for a consent dialog or the first video frame. It announces the selected desktop before reporting secure-desktop state and receiving the official viewer's “auto unlock host” request. The official Android viewer requires this desktop selection before entering its auto-unlock flow, so the notification must precede capture readiness; actual screen dimensions, codec information and capture permissions still follow their real readiness state. Enable auto unlock in the viewer and use the current Linux user's login password. The host verifies it with PAM, unlocks the existing GNOME session, requests display wake, and restores capture, input and clipboard through the shared Portal session. Initial consent or revoked permissions still require local approval. Reconnect if physical or logical dimensions change.

The host also accepts a desktop connection while GNOME is locked with no Portal session yet (a cold connection): it reports lock state and accepts auto unlock, then restores picture, input and clipboard after unlock. While Portal is pending, the host sends generated black video once per second on the negotiated track by default, allowing the official iPhone viewer to enter its auto-unlock flow without extra configuration. Verified on Ubuntu GNOME Wayland with the official Mac viewer; iPhone 4.42.0 with H.265 completed a same-executable control experiment: black video ON succeeded, OFF failed, and ON succeeded again ([#29](../../issues/29)). **Limitation**: this is synthetic black video, not the GNOME lock screen, and it does not enable native mouse/keyboard input while locked. Enable 「自动解锁被控端」 in the UU client under 控制中心 → 安全 and enter the password. Without saved Portal permission, local consent is still required after unlock before the real desktop can appear.

**Fallback unlock for Windows viewers**: the official auto-unlock feature only works when the viewer is macOS / iOS / Android — the Windows viewer never sends an unlock request, so a locked desktop stays on black video. `uuremote-server set-unlock on` enables the host-side fallback: after each desktop connection it waits 4 s and re-checks the lock state (an Android / Mac auto unlock that already succeeded, an unknown state, or a connection that already sent its own unlock request all skip it); if still locked it clears the session lock directly with `loginctl unlock-session`, no password check, then restores picture, input and clipboard in the same session. Only the result is logged (`Local unlock on connect: result=…`). The `local_unlock` value in `host_settings.json` is read on every desktop connection, so the next connection already sees a change and no service restart is needed; `set-unlock off` (the default) restores the previous behavior. Per NetEase's own help pages, saved-password auto unlock is not supported when the controller is Windows. **Security note**: once enabled, any device logged in to the same UU account unlocks the screen without a password just by opening the desktop — enable it only if you accept that.

On KDE Plasma (KWin), the Portal screencast stays alive after the session locks. The host now opens capture while locked by default, so a cold connection shows the real lock screen and the password can be entered with the remote keyboard instead of receiving black video ([#227](../../issues/227), [#229](../../pull/229)). Set `UU_LOCKED_CAPTURE=0` to disable this and return to the black-video and auto-unlock path. Detection requires `XDG_CURRENT_DESKTOP` or `XDG_SESSION_DESKTOP` in the systemd user environment. Without either the host falls back to black video, and `UU_LOCKED_CAPTURE=1` forces the new behavior. Portal pointer input remains blocked while locked, and the keyboard uses uinput and can enter the password. This does not apply to GNOME: Mutter closes the Portal session on lock, so the black-video and auto-unlock behavior above is unchanged.

**Prerequisite**: a cold connection while locked shows a picture only if a saved Portal grant is still valid or the caller is permanently authorized in KDE. Otherwise the Portal consent dialog opens behind the lock screen, nobody can click it, and the viewer gets black video ([#266](../../issues/266)). xdg-desktop-portal derives the caller app id only from `app-<id>.service` unit names, so the default `uuremote-native.service` gets an empty id. Verified workaround: run the host as `app-uu\x2dremote\x2dlinux.service` (app id `uu-remote-linux`) and run `flatpak permission-set kde-authorized remote-desktop uu-remote-linux yes`. Alternatively try `UU_PORTAL_APP_ID=uu-remote-linux`, which registers that id through the Portal Registry (xdg-desktop-portal ≥ 1.19); this path has not been tested on hardware yet. Changing the app id invalidates previously saved Portal grants, so consent is needed once more on the machine.

**Unattended / SSH first-time Portal consent**: the Portal consent dialog must be confirmed on the local desktop once before a restore grant is saved (check `portal consent cache` in `uuremote-server doctor`, which reports only the grant count and never reads token contents). On KDE Plasma the host runs `kscreen-doctor --dpms on` before opening or recovering Portal capture so the dialog is not hidden on a powered-off display; the default wait is 120 s (adjustable via `UU_PORTAL_CONSENT_TIMEOUT_SECONDS`, 30–900 s), after which the host reports `Reject` in `SystemMetrics` and logs guidance to confirm the local dialog or wake the display. While an independent terminal, file-transfer or port-mapping tool connection is open, the viewer can also promote it directly into the Portal desktop via `SimpleAction 4` (`capture_desktop`) without closing the tool window first; if Portal authorization times out or is denied during promotion, only the desktop promotion reverts and the tool connection stays alive.

Existing screen-off and lock settings remain unchanged. A live desktop session holds the GNOME idle inhibitor for its whole lifetime: an idle lock would end the Portal session and stop frames and input, so the inhibitor is released only on lock, disconnect, an initialization failure, or a capture interruption whose reopen fails (health is judged by whether frames actually arrive, not by whether the Portal session object is still alive). Without a desktop session the normal screen-off and lock timeouts still apply, and manual lock remains effective. Portal input is blocked while locked. KDE keeps sending the real lock screen, while GNOME hides real video and uses black video. Independent terminal, file-transfer and port-mapping peers do not wait for video initialization and survive desktop reconnection. Automated protocol and lifecycle regression tests cover this path; auto unlock and capture recovery after a cold locked connection are verified on GNOME hardware with the official Mac and iPhone 4.42.0 viewers, while screen-off and the other scenarios still need acceptance testing. Waking a fully suspended or hibernating machine is outside this CONTROL path.

Lock monitoring reads logind `LockedHint` over the system D-Bus and subscribes to changes instead of spawning `loginctl` every second. Without a graphical session it stays subscribed with unknown state, so login signals trigger a fresh read. It reconciles the session over D-Bus every 30 seconds; if D-Bus fails, it retries with a bounded `loginctl` fallback every 30 seconds, resolving the executable path once. Notifications may be delayed during fallback; unreadable state remains unknown. The locker must still report its state to logind. Suspend, locking and remote connection policies are unchanged.

Locked black video requires FFmpeg's libx264/libx265 encoder for the negotiated H.264/H.265 codec; hardware encoding support alone does not satisfy this dependency. Encoder failures are logged explicitly. Synthetic video does not change capture permissions or advertised monitor dimensions. It pauses on unlock or unknown lock state, ends when capture is ready/rejected or the connection closes, and then hands the same video track to real capture. See [#29](../../issues/29) and [#34](../../pull/34) for the controlled experiment and validation scope.

The native Wayland backend needs `wlr-output-power-management` from the compositor to wake a turned-off screen; without it only wake is unavailable — capture and encoding are unaffected. Display-wake failures at video startup or during streaming are logged and retried at the next interval without ending the video stream; capture, encoder and send errors retain their existing handling.

Native Wayland experiments: `UU_WAYLAND_PIPELINE=0` disables pipelining for comparison.
`UU_WAYLAND_DMABUF=1` enables optional DMA-BUF capture with runtime libgbm.
`UU_WAYLAND_DMABUF_DEVICE` overrides `/dev/dri/renderD128`. The capture supports
single-plane 8-bit RGB with an advertised linear modifier and falls back to SHM
on failure. The FFmpeg pipeline maps captured DMA-BUFs through GBM. The optional
[in-process VAAPI path](docs/wayland-vaapi.md) imports them directly. H.264 encoding
and fallback were verified on a Radeon 680M using Sway and a Hyprland virtual output.

### Monitor switching (experimental)

Native Wayland absolute pointer motion now targets the captured output by default, fixing multi-monitor click offsets. uinput may still handle keyboard, buttons and relative motion.

Set `UU_WAYLAND_MULTISCREEN=1` to select physical monitors from the phone client. `UU_WAYLAND_OUTPUT` chooses the initial output. Capture and absolute pointer targeting switch together across different resolutions, scales and desktop positions.

X11 sessions send all monitors as one combined picture by default. With `UU_X11_MULTISCREEN=1` the host lists the monitors from `xrandr --listmonitors`; the viewer selects one, only that region is captured, and absolute pointer positions are offset to that monitor. The primary monitor is the default; `UU_X11_OUTPUT` picks another (e.g. `HDMI-1`). The layout is read when the host starts; restart the service after changing it. In this mode the viewer's resolution setting scales the stream instead of changing the display mode. Experimental: unit tests and Xvfb virtual monitors only, not yet accepted with the official clients.

Switching reuses one video track and pauses input until the new source sends a frame. Capture/encoder failure or a first-frame timeout requests restoration of the previous source. On Hyprland the host reads the output list at each connection and checks for hotplug, resolution, scale, position and rotation changes during the session. If the current output disappears, it switches to an available one. If no output is available, video and input pause until one returns. Non-square 90° and 270° portrait outputs use the rotated video size and matching absolute pointer coordinates. Upside-down, flipped and mirrored outputs are currently unsupported. Phone-side switching and clicks were tested on Omarchy / Hyprland with 2560×1440 at 125% and 1920×1080 at 133.33%.

On niri, when `NIRI_SOCKET` is present, the host queries enabled monitors over the IPC socket at each desktop connection and checks for hotplug, resolution, scale, position and 0/90/180/270-degree rotation changes during the session (switching to an available monitor if the current one disappears, or pausing video and input until one returns); reflected transforms are excluded. Three-output switching, 90-degree portrait capture/click alignment, and mobile Chinese input into Codex were hardware-tested on CachyOS + niri. The temporary printable-key text keyboard is niri-only; the Hyprland fast path and pristine-keymap restoration are unchanged.

## Not implemented / not supported

| Feature | Status |
|---|---|
| Switching between multiple monitors | Experimental on native niri / Hyprland Wayland and on X11 (`UU_X11_MULTISCREEN=1`); see above |
| True color (4:4:4) | Supported (v0.1.15): the default FFmpeg pipeline with NVENC / libx264 encodes H.264 High 4:4:4; `inproc-av` native NVENC encodes H.264 High 4:4:4 / HEVC FRExt; VAAPI stays 4:2:0 and reports that to the client |
| HDR | Not implemented |
| Super screen / virtual display | Not implemented |
| Privacy screen on the host | Experimental: KDE Plasma Wayland (portal) supports picture and screen-off, and Mac 4.43.0 was verified for the off, picture and screen-off labels; `UU_PRIVACY_AUTO=picture` / `screen-off` enables it automatically on desktop connect. GNOME Wayland (portal) supports Mutter screen-off only and turns the display off again after local or remote input wakes it; full remote-control behavior is unverified. X11 sessions support screen-off (`xrandr` zeroes each output's gamma, the physical screens go black while the captured picture is unchanged), screen-off only with no picture mode, overriding custom gamma such as night light, without disabling local input. The host remembers the viewer's last mode and replays it on the next desktop connect only with `UU_PRIVACY_REMEMBER=1`; see [docs/privacy-screen.md](docs/privacy-screen.md) |
| Microphone (viewer audio played on the host) | Experimental: Opus to a virtual input with `UU_MICROPHONE=1`; supports PulseAudio / PipeWire-pulse, see [notes](docs/remote-microphone.md) |
| Plugins such as the WoW queue notifier | Not supported; the client is told that no plugins exist |
| Linux login screen | The system login screen (before anyone logs in to the Linux desktop) cannot be controlled yet; use headless mode or a virtual desktop (see below). This is about the Linux login: **without a UU account** the host can now be used through remote assistance |
| Relay connections on restrictive networks | Uses the ICE servers provided by the UU cloud; complex network setups are not thoroughly tested |
| Acting as a viewer (controlling other machines from Linux) | 🧪 Experimental `uuremote-viewer`, see [below](#experimental-native-viewer-uuremote-viewer) |

## Installation

### 0. Prebuilt release package (recommended, x86_64 / aarch64 / loongarch64)

**Ubuntu / Debian (v0.2.18+)**: download `uu-remote-linux_<version>_amd64.deb` (ARM64: `arm64`, LoongArch: `loong64`), then:

```sh
sudo apt install ./uu-remote-linux_<version>_amd64.deb
uuremote-server login                                   # scan the QR code with the UU Remote app
systemctl --user enable --now uuremote-native.service   # start with the graphical session
```

The deb installs the binaries, plugins, a systemd user unit and menu entries, and pulls in FFmpeg as a dependency; uinput access stays opt-in (step 5).
GNOME and KDE pass the display environment to the unit; on desktops that don't (e.g. Xfce) add `DISPLAY` as in step 4.

**Other distributions**: download `uu-remote-linux-<version>-x86_64-linux.tar.gz` (ARM64: `aarch64-linux`, LoongArch: `loongarch64-linux`) from [Releases](../../releases/latest), extract it, then run as your desktop user (not root):

```sh
cd uu-remote-linux-<version>-x86_64-linux
./install.sh          # --yes: don't ask; --no-ffmpeg: check only
```

The script installs the binaries and plugins under `~/.local`, writes the systemd user unit (an existing one is kept) and checks
FFmpeg with libx264 (without it the viewer stays on 正在传输画面). A missing FFmpeg is installed through sudo with apt or pacman;
Fedora needs RPM Fusion and openSUSE needs Packman first, and the script only prints the command instead of adding third-party repositories.
The installer reports the installed version, the version running in the default user service when known, and the process match for
opening the host window from **This device**. If the service is still running the previous executable, finish any remote sessions and
then run `systemctl --user restart uuremote-native.service`. Run `uuremote-server doctor --upgrade-status` to check again.
On Omarchy, upgrades preserve an existing theme-managed launcher icon link.
When an Omarchy tarball install or upgrade includes both the host and viewer, the app menu shows the viewer by default.
Open the host window from **This device → Open host window** in the viewer or run `uuremote-server show`.
Pass `--show-host-launcher` on install or upgrade to show both entries. Host-only tarballs and other desktops keep their usual menu entries.
The host also checks FFmpeg at startup and on every desktop connection: when it is not runnable it logs an error and shows a desktop notification (without a notification daemon it opens its window with a red hint), at most every 5 minutes. Install it and reconnect; no restart is needed.

One package covers X11, wlroots compositors (Hyprland, Sway, niri) and GNOME/KDE Wayland: the backend is chosen from the
running session at startup, and the matching `libuu-*.so` is loaded only on Wayland, so X11 hosts need no Wayland libraries.

| Session | Requirements |
|---|---|
| X11 | glibc >= 2.35 (Ubuntu 22.04, Debian 12 and newer) |
| wlroots (Hyprland / Sway / niri) | the same, plus `libwayland-client` and `libxkbcommon` (present on Wayland desktops) |
| GNOME / KDE Wayland | glibc >= 2.39 (Ubuntu 24.04, Fedora 40, Debian 13 and newer), libei >= 1.1 and PipeWire |

**Compat package for older systems (glibc >= 2.28)**: on Deepin/UOS V20, Debian 10 and other systems with glibc older than 2.35,
download `uu-remote-linux-<version>-<x86_64|aarch64>-linux-glibc2.28.tar.gz` and run `./install.sh` as usual. It is built on Debian 10 and
contains the X11 host only (no Wayland plugins, no experimental viewer); it is attached to the release about half an hour after the tag.

**LoongArch (LoongArch64)**: every release also publishes `uu-remote-linux_<version>_loong64.deb` and
`uu-remote-linux-<version>-loongarch64-linux.tar.gz`, used exactly like the packages above. They are linked against
glibc 2.38 and were verified on Deepin 23.1 on a 3A6000. Two caveats:

- **The architecture name is not portable**: Debian derivatives use `loong64`, AOSC and others use `loongarch64`. The deb
  here is always `loong64`; on non-Debian distributions use the tarball.
- **The GNOME/KDE portal backend is unavailable**: `libuu-portal.so` is built (against Deepin 25's libei-dev), but Deepin 23's
  repositories carry no `libei1`, so the plugin fails to load and GNOME/KDE Wayland sessions fall back to an X11 session on that
  system. X11 and wlroots (Hyprland etc.) are fully supported.

Plugins are found next to `uuremote-server`, in `../lib/uu-remote-linux/`, `~/.local/lib/uu-remote-linux/` or
`/usr/lib/uu-remote-linux/` (`UU_ENGINE_DIR` overrides); a missing library or too old glibc is reported in the log.
Continue with step 3 (login). Other architectures: build from source below.

### NixOS / Nix (Flake)

The repository includes a `flake.nix` providing the `uu-remote-linux` package and `nixosModules.default`. Both `uuremote-server` and `uuremote-viewer` are wrapped with a capture-capable `ffmpeg` on `PATH`.

**NixOS (recommended)**: add this flake as an input and import `nixosModules.default` (the module applies the overlay automatically):

```nix
# flake.nix
{
  inputs.uu-remote-linux.url = "github:VallierDev/uu-remote-linux";

  outputs = { nixpkgs, uu-remote-linux, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      modules = [
        uu-remote-linux.nixosModules.default
        {
          services.uu-remote-linux = {
            enable = true;
            # Optional (recommended on most Wayland sessions): grant the active seat user access to /dev/uinput.
            # Security note: this permission can inject input into the whole seat, including lock and greeter screens.
            uinput.enable = true;
            # Optional: enable inproc-av for in-process NVENC / VAAPI encoding
            # package = pkgs.uu-remote-linux.override { withInprocAv = true; };
            # Optional: environment variables passed to the uuremote-native user unit
            # settings.UU_DESKTOP_BACKEND = "wayland";
          };
        }
      ];
    };
  };
}
```

After rebuilding, sign in inside your graphical session and check the user service:

```sh
uuremote-server login
systemctl --user status uuremote-native.service
uuremote-server doctor
```

**Standalone package (without the NixOS module)**: run with `nix run github:VallierDev/uu-remote-linux` or install with `nix profile install github:VallierDev/uu-remote-linux`. After installing, log in inside your graphical session and create `~/.config/systemd/user/uuremote-native.service` from step 4 with `ExecStart=%h/.nix-profile/bin/uuremote-server`:

```sh
uuremote-server login
systemctl --user daemon-reload
systemctl --user enable --now uuremote-native.service
```

### 1. Dependencies (Ubuntu / Debian)

```sh
sudo apt install build-essential pkg-config \
    libx11-dev libxext-dev libxtst-dev libxfixes-dev \
    libgtk-3-dev ffmpeg
# optional: Wayland backend
sudo apt install libwayland-dev libxkbcommon-dev wl-clipboard
# optional: GNOME/KDE portal backend
sudo apt install libglib2.0-dev libpipewire-0.3-dev libei-dev
# optional: headers for the inproc-av VAAPI/DRI3 engines (libva itself is loaded at runtime)
sudo apt install libva-dev libgbm-dev libx11-xcb-dev libxcb-dri3-dev libxcb-damage0-dev libx264-dev
# In-process audio capture and Opus encoding for inproc-av
sudo apt install libpulse-dev libopus-dev
```

- A Rust toolchain is required (<https://rustup.rs>).
- `libgtk-3-dev` is optional. Without GTK, login works with a QR code in the terminal (`UU_NO_GTK=1` disables
  the login window explicitly).
- On NVIDIA GPUs use an FFmpeg build with `h264_nvenc`; otherwise the CPU encoder (libx264) is used.
- The NVENC API version FFmpeg requires comes from the nv-codec-headers it was built against. For example, Arch's FFmpeg 9 is built against nv-codec-headers 13.1 and needs driver 610 or newer; Pascal (GTX 10 series) tops out at driver 580 with NVENC API 13.0, so the log shows `Driver does not support the required nvenc API version` and encoding falls back to the CPU. Build a separate FFmpeg against nv-codec-headers 13.0 into its own prefix and point `ffmpeg_root` in `config.json` at it (#230).

### 2. Build

```sh
cargo build --release                             # X11
cargo build --release --features wayland          # + Hyprland
cargo build --release --features wayland,portal   # + GNOME/KDE on Wayland
```

The viewer's `viewer-ffmpeg` feature supports **FFmpeg 6.x only** (`pkg-config --modversion libavcodec` = 60.x); FFmpeg 7+ fails inside `ffmpeg-sys-next` with `avfft.h file not found` (#63).
The host's optional `--features inproc-av` provides in-process encoding on X11. It does not link FFmpeg development libraries; it loads the NVIDIA driver libraries (`libcuda.so.1`, `libnvidia-encode.so.1`) at runtime for NVENC (needs a driver with NVENC API 12.1, 530 or newer) and `libva.so.2`/`libva-drm.so.2` for VAAPI. When the capture and encoder sizes match, NVENC reads the XShm buffer directly, saving one host-to-device copy; VAAPI runs in process under the same feature (DRI3 DMA-BUF zero copy, or XShm upload without DRI3, then VPP to NV12 and VCN; H.264/HEVC). CPU H.264 encoding (except 4:4:4 and `UU_CAPTURE=grab`) also uses in-process libx264: building requires `libx264-dev`, libx264 is loaded with dlopen at runtime, and initialization failure falls back to the FFmpeg process. Other CPU encoding and `UU_CAPTURE=grab` keep the FFmpeg process; if the in-process hardware session fails it falls back to the matching FFmpeg process pipeline, then to the CPU. The default build and the release packages need neither feature.

CPU H.264 defaults to a 0.5-second GOP; `UU_VIDEO_GOP_SECONDS=2` selects 2 seconds to reduce keyframe overhead, with potentially slower packet-loss recovery. This variable overrides all encoder paths, accepts finite seconds greater than 0 and at most 10, and uses each path’s default for invalid values.

On GNOME/KDE Wayland, enable in-process encoding with `cargo build --release --features wayland,portal,inproc-av` and `set-encoder vaapi`; support is limited to Portal + VAAPI.
`UU_PORTAL_DMABUF=0` disables DMA-BUF in favor of in-process host upload; `UU_VIDEO_PIPELINE=process` restores external FFmpeg pipelines.

### 3. Log in

Run inside your graphical session:

```sh
./target/release/uuremote-server login
```

Scan the code with the **NetEase UU Remote mobile app** and confirm. Credentials are stored only on this
machine, in `~/.config/uuremote/config.json` (mode 0600).

A failed status query or the 60-second request timeout does not prove that the QR expired or that the phone confirmed login. The official-client refresh policy is unchanged: after a query error, click Refresh QR (Enter in a terminal; refresh after 60 seconds with neither a window nor a terminal). QR request diagnostics contain only the request phase, error category, elapsed time, HTTP/API status and last known scan state—not tickets, URLs or response content. A `connect` category alone does not identify a DNS, TLS or proxy cause.

The same file holds this machine's device identity (`device_id`, `client_id`, `system_id`), which reinstalls and new QR logins keep. **Do not copy `config.json` between machines or clone a second host from a snapshot/disk that includes the home directory**: two host instances with one identity, on the same or different machines, kick each other out of the room. The log then shows `Cloud room leave without peer identifier` every few seconds with reconnects, and viewers disconnect right after connecting. On a cloned or copied machine, stop the service, remove those three keys plus `token`, `csrf` and `user_id`, and run `uuremote-server login` to register a new device. A leftover instance on the same machine (for example an old `~/.local/bin/uuremote-server` started by hand) has the same effect; `uuremote-server doctor` warns when more than one host instance is running.

### 4. Run as a user service

`~/.config/systemd/user/uuremote-native.service`:

```ini
[Unit]
Description=UU Remote Linux host (unofficial)
After=graphical-session.target
PartOf=graphical-session.target

[Service]
Environment=RUST_LOG=info
# GNOME/KDE import DISPLAY / WAYLAND_DISPLAY into the user manager and start graphical-session.target
ExecStart=%h/.local/bin/uuremote-server
Restart=always
RestartSec=5

[Install]
WantedBy=graphical-session.target
```

```sh
install -Dm755 target/release/uuremote-server ~/.local/bin/uuremote-server
systemctl --user daemon-reload
systemctl --user enable --now uuremote-native.service
journalctl --user -u uuremote-native.service -f   # online once you see availability=Some("ready")
```

If you have not logged in yet, the service opens the QR login window on your desktop.

Desktops that never start `graphical-session.target` (e.g. Xfce, i3) will not autostart this unit: change `[Install]` to
`WantedBy=default.target`, add `Environment=DISPLAY=:0` (your actual display) and `enable` again. Headless mode and the
virtual desktop below also need `default.target`.

### 5. uinput virtual keyboard/mouse on Wayland (recommended)

On Wayland (especially GNOME/KDE via the portal) the default input path needs portal consent and some keyboard layouts
drop symbols such as the underscore. Once the logged-in user may access `/dev/uinput`, the host switches to kernel
virtual devices that send physical key codes:

```sh
echo 'KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", TAG+="uaccess"' | \
    sudo tee /etc/udev/rules.d/60-uu-remote-linux-uinput.rules
sudo udevadm control --reload && sudo udevadm trigger --name-match=uinput
```

`uaccess` grants access only to the user sitting at the machine. `UU_INPUT_BACKEND=uinput|native` forces a backend.
X11 keeps XTest by default because it handles held keys correctly on high-latency links.

ASCII text mapping through uinput requires X11/XWayland XKB; unmappable text keeps the existing text/clipboard path.

### Virtual gamepads (experimental)

The official mobile clients' virtual gamepad, and physical controllers forwarded by the SDL viewer (`UU_VIEWER_NATIVE_GAMEPAD=1`), arrive as `gpd_*` messages on the existing desktop CONTROL channel; the host injects them as kernel Xbox 360 pads (udev shows "Microsoft X-Box 360 pad"; SDL2/Steam recognize the built-in xpad mapping). Up to 4 pads, and it works on X11 sessions too — the keyboard/mouse backend stays as-is, gamepads go through the kernel independently. Two-motor in-game rumble returns to the client as official `gpd_vibration`. Requires the /dev/uinput access from step 5; `UU_GAMEPAD=0` disables the feature entirely, `UU_GAMEPAD_RUMBLE=0` disables rumble only. See [docs/deckpad-native-gamepad.md](docs/deckpad-native-gamepad.md) for protocol evidence.

## Remote assistance and the main window (experimental)

As in the official client, this host shows a **device ID** and a **verification code**; whoever you give them to can
connect from 开始协助 (remote assistance) in UU Remote.

- **Not signed in**: the main window opens at start, offers remote assistance as a guest and shows the sign-in QR code.
  Signing in switches to account mode automatically.
- **Signed in**: the host is in your device list and remote assistance keeps working (same device ID). A background
  service keeps the window hidden; open it with `uuremote-server show` or the "UU Remote Linux Host" launcher.
  Closing the window only hides it.
- **Tray icon**: a background host shows a tray icon with Open main window, the allow switch and Quit. GNOME needs
  the AppIndicator extension (bundled on Ubuntu); Xfce / Cinnamon / KDE work as is. Quit stops `uuremote-native.service`;
  the launcher starts it again.
- **Settings** (as in the official client): allow switch (off by default); verification by temporary code, custom code
  (8–16 letters and digits) or either; temporary code rotation after each session / hourly / 12 h / 24 h / never;
  copy buttons for the ID and the code. Stored in the 0600 config.
- The code is only shown in the local window, never logged. Without a desktop, `uuremote-server assist` shows it on the
  terminal (`allow` / `deny` / `reset` / `mode …` / `refresh …` / `off`).
- **Security**: the ID and code give full control (desktop, files, terminal). Share them only with people you trust.

Optional launcher icon:

```sh
install -Dm644 packaging/common/desktop/uu-remote-linux.svg ~/.local/share/icons/hicolor/scalable/apps/uu-remote-linux.svg
install -Dm644 packaging/common/desktop/uu-remote-linux.desktop ~/.local/share/applications/uu-remote-linux.desktop
install -Dm644 packaging/common/desktop/uu-remote-linux-viewer.desktop ~/.local/share/applications/uu-remote-linux-viewer.desktop
```

Verified with the official Mac viewer: guest connections, wrong-code rejection, code rotation, switching assistance off,
signing in and out. **Remote assistance while signed in has not yet been tested from a different account** (devices of
the same account cannot assist each other, an official restriction).

## Servers without a monitor

**Headless mode** (terminal, file transfer and port mapping only): add `Environment=UU_DESKTOP_BACKEND=none` to the
service, change `[Install]` to `WantedBy=default.target` (`graphical-session.target` never starts without a login), and run `loginctl enable-linger $USER`, so the systemd user manager (with `XDG_RUNTIME_DIR` and the user D-Bus)
starts at boot without a login. The viewer's remote desktop keeps showing "connecting" in this mode; that is expected.
Log in once with `uuremote-server login --no-gui` (QR in the terminal).

**Synology / NAS (Docker)**: run headless mode in a container on a desktop-less NAS (file transfer, terminal, port
mapping): image [`ghcr.io/vallierdev/uu-remote-linux`](https://github.com/VallierDev/uu-remote-linux/pkgs/container/uu-remote-linux),
see the [NAS deployment guide](docs/deploy-nas-docker.md#english). Verified on Synology DSM 7.3 (x86_64).

**Paste files from a Mac terminal**: when using Ghostty over UU's SSH port mapping,
the optional [Mac SSH paste companion](contrib/macos-ssh/README.md) uploads files
copied in Finder before inserting their remote paths. Text and mouse reports pass
through. Ghostty's title and progress bar show upload progress, transferred size,
speed and elapsed time. It does not change the official UU terminal; folders, drag-and-drop and
raw screenshot clipboard data are not supported.

**Virtual desktop**: for a full remote desktop, run a desktop session (Xfce recommended) on an Xvfb screen:

```sh
sudo apt install xvfb xauth x11-utils dbus-x11 dbus-user-session xfce4      # or another session, chosen with UU_VIRTUAL_SESSION
install -Dm755 contrib/virtual-desktop/uu-virtual-desktop ~/.local/bin/uu-virtual-desktop
install -Dm644 contrib/virtual-desktop/uu-virtual-desktop.service ~/.config/systemd/user/uu-virtual-desktop.service
install -Dm644 contrib/virtual-desktop/virtual-display.conf ~/.config/systemd/user/uuremote-native.service.d/virtual-display.conf
loginctl enable-linger $USER
systemctl --user daemon-reload && systemctl --user enable --now uu-virtual-desktop.service
systemctl --user restart uuremote-native.service
```

The virtual screen is `:99`, 1920x1080 by default. Xvfb has no GPU acceleration, so it is a little less smooth than a
real display; NVENC is still used for encoding when an NVIDIA GPU is present. The script exports `DISPLAY` to the
systemd user session so D-Bus-activated programs open on the virtual screen; on a machine that also runs a real desktop
session set `UU_VIRTUAL_BUS=private` so the real session is not affected.

To make a GPU drive a real (non-Xvfb) desktop without a monitor, use a dummy HDMI plug or load an EDID file with the
kernel parameter `drm.edid_firmware=`, then install as for a normal X11 desktop.

## Configuration

Common environment variables:

| Variable | Purpose |
|---|---|
| `UU_CONFIG` | Config file path (default `~/.config/uuremote/config.json`) |
| `UU_BASE_URL` | Cloud API base URL (default `https://api.nrd.nie.163.com`); corresponds to `base_url` in config file, environment variable takes precedence; a set but invalid value (e.g. missing `https://`) is an error; a successful QR login saves the address it used as `base_url` in the config file, so a host service started without the variable sends the credentials to the same server. For a lasting setup use only the config file `base_url` and do not set this variable in the systemd unit: it overrides the config file, and if it differs from the address used at login the credentials go to the other server |
| `UU_CLIENT_VERSION` | Reported UU client version (`x-param-vn` and User-Agent); shared default `4.50.0.6652` for both host and viewer. Corresponds to `client_version` in the config file and can also be persisted in `~/.config/uuremote/env.conf`; the environment variable takes precedence. If a client warns that the host/controller version is too old, override this together with `UU_VERSION_CODE`. |
| `UU_VERSION_CODE` | Reported UU client version code (`x-param-vc`); shared default `6652` for both host and viewer. The config file accepts a string or unsigned integer for `version_code`, and `~/.config/uuremote/env.conf` is supported; the environment variable takes precedence. Use the version and code from the same official release when overriding them. |
| `UU_DESKTOP_BACKEND` | `auto` / `x11` / `wayland` / `portal` / `kms` (experimental feature) / `none` (headless) |
| `UU_DESKTOP_RESIZE=0` | on X11, keep the desktop resolution and only scale the encoded stream when the viewer picks a resolution |
| `UU_NVENC_RGB=0` / `=1` | NVENC encodes BGRA directly (saves CPU). Off by default when a monitor is connected to the NVIDIA card (slower when the desktop is composited on the same GPU); `0` forces off, `1` forces on |
| `UU_WAYLAND_MULTISCREEN=1` | Enable physical monitor switching on Hyprland and niri (off by default) |
| `UU_WAYLAND_OUTPUT` | Initial native Wayland output name, e.g. `HDMI-A-1` |
| `UU_X11_MULTISCREEN=1` | Select and capture X11 monitors separately (experimental, off by default, needs `xrandr`) |
| `UU_X11_OUTPUT` | Initial X11 monitor name (`xrandr --listmonitors`); default: the primary |
| `UU_WAYLAND_NO_VIRTUAL_KEYBOARD=1` | Native Wayland skips the virtual keyboard (e.g. Denial reserves it for its input method); keys go through uinput. Without wlr-virtual-pointer the pointer also uses uinput (#72) |
| `UU_INPUT_BACKEND` | `auto` (default: uinput on Wayland when accessible) / `uinput` / `native` |
| `UU_KEY_REPEAT_DELAY_MS` | Wayland / uinput high-RTT repeat guard (default OFF; positive milliseconds such as `600`, clamped to 100–5000; #135): releases non-modifier keys after a 40 ms pulse so delayed key-up packets cannot trigger compositor auto-repeat; if still held past the delay, synthesizes 40 ms repeat pulses at `UU_KEY_REPEAT_RATE` (default `20` Hz, 0–60, `0` disables synthesized repeat) without stacking with `wl_keyboard.repeat_info`; modifiers are untouched |
| `UU_GAMEPAD` | Host virtual gamepads: default ON; `=0` drops `gpd_*` input. Needs /dev/uinput access (the uaccess rule above); works on X11 sessions too |
| `UU_GAMEPAD_RUMBLE` | Gamepad rumble forwarding: default ON; `=0` registers no force feedback on the virtual pads (games see no rumble) |
| `UU_PORTAL_CURSOR_MODE` | Startup cursor mode: `embedded` draws the compositor pointer into the stream; hidden by default. The host switches at runtime as the viewer sends relative or absolute motion. A switch rebuilds the portal session and interrupts picture and input for a moment |
| `UU_TERMINAL_SHORTCUTS=0` | Disable the Ctrl+V paste rewrite in terminal windows |
| `UU_MAC_SHORTCUTS=0` | Mac controller: pass Command through as Super immediately, no hold-back and no Cmd+C/V/A/F/X/Z → Ctrl rewrite (for Super-based window managers such as niri/Hyprland/Sway) |
| `UU_VIDEO_ENCODER` | `cpu`: libx264; `vaapi`: opt-in Intel/AMD; `nvenc`: force NVENC; unset or `auto`: a background probe (one synthetic IDR per candidate, 3 s each). With an NVIDIA driver the order is NVENC then CPU; without one the only candidate is CPU and the probe is skipped. A session that starts before the probe finishes uses the previous rule (NVENC if NVIDIA is present, else CPU). On a self-built `--features inproc-av` binary, a process-only failure of NVENC when the in-process engine would try it first on X11 is logged `native_unprobed` and keeps the previous NVENC choice (Wayland, portal, and KMS fall back to CPU). The skipped CPU-only probe is logged `not probed (only candidate)`. A successful probe and that CPU-only skip stay cached while NVIDIA presence matches the report. A later desktop connection whose presence differs starts one background re-probe and still uses the cached encoder until the new result is stored. A hardware-candidate failure (NVENC failed, CPU chosen) is kept for 10 minutes; the next desktop connection after that starts the same re-probe and still uses the cached encoder until the new result is stored. Explicit `cpu` / `vaapi` / `nvenc` does not start the probe. Another failure restarts the 10 minutes. `native_unprobed` is not a temporary failure. A non-`auto` `video_encoder` in `host_settings.json` wins. VAAPI stays out of auto until #33 |
| `UU_VAAPI_BUFFER_MS` | VAAPI VBV buffer in ms (10-1000, VAAPI only); raise it when keyframes are squeezed into a blur at high resolution |
| `UU_NVENC_BUFFER_MS` | NVENC VBV buffer in ms (10-1000, NVENC only, including the in-process engine); the default matches libx264, one second of the bitrate cap within 500-8000 kbit, so high-resolution keyframes no longer blur and flicker once per GOP (#103). Set a small value (e.g. `50`) for a smaller low-latency buffer on a weak link |
| `UU_VIDEO_FPS_ADAPT=1` | Adaptive frame rate on weak links (default OFF): once the bitrate cap has dropped to 800k and congestion persists, steps the frame rate down (60→45→30…) and back up after recovery. Recommended on lossy / cross-border links that still smear or blur after upgrading (#259) |
| `UU_PORTAL_APP_ID=uu-remote-linux` | Register the caller app id through the Portal Registry (default: not registered, empty id), so KDE can authorize it permanently and a cold connection while locked no longer waits for a consent dialog. Changing it needs one more local consent (#266, experimental) |
| `UU_FFMPEG_ROOT` | Use FFmpeg from this prefix |
| `UU_AUDIO=0` | Disable sound; `UU_AUDIO_SOURCE` picks the PulseAudio source |
| `UU_REMOTE_ASSIST=0` | Disable remote assistance (no guest assistance before sign-in either) |
| `UU_ASSIST_ALLOW=1` | Allow remote assistance at start (overrides the saved switch) |
| `UU_LOGIN_WINDOW=0` | Do not open the login window automatically when credentials are missing |
| `UU_PORT_MAPPING=0` | Disable port mapping (the official host's controlled-side switch) |
| `UU_WOL_HELPER=1` | Experimental: act as a remote-boot helper like the official Windows host — report this host's LAN info after sign-in and send a magic packet to the LAN when the cloud asks to wake a PC (verified end to end with a headless Linux host on a NAS and the official iOS controller) |
| `UU_WOL_TARGET=1` | Experimental: register this Linux host as a Wake-on-LAN target (requires BIOS and wired NIC WOL enabled) — calls `set_support_wol` after sign-in and probes the default gateway's cooperative UU router plugin (`http://<gateway>:16363/router`), reporting this host's LAN info and discovered router info to NetEase so a LAN helper or cooperative router (e.g. Xiaomi AX3600) can wake this host; independent of `UU_WOL_HELPER=1` (which wakes other PCs) and can be enabled alone or together |
| `UU_USE_PROXY=1` | Share environment HTTP/HTTPS proxy policy between REST and host/viewer WebSocket signaling; proxies are ignored by default |


`UU_USE_PROXY=1` uses only proxy settings already available to the current process. `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY` (and lowercase forms) and `NO_PROXY` follow reqwest's standard selection, with uppercase taking precedence. Signaling rejects invalid/unsupported values in the selected variables (HTTP/HTTPS only, not SOCKS), proxy URLs with paths/queries/fragments, and CGI environments that would ignore proxies; this validation is intentionally stricter than silently ignoring bad values. No matching proxy or a `NO_PROXY` match still means direct access; a selected proxy failing does not trigger direct fallback. Certificate verification remains enabled and redirects are not followed, so room authentication is not forwarded to a redirect target.

With it the host also reaches the cloud TURN relays over TCP/TLS (CONNECT through the unauthenticated `http://` proxy in `HTTPS_PROXY`/`ALL_PROXY`, or directly without one), for hosts whose UDP cannot reach the TURN servers but whose TCP/proxy can. TURN certificates are chain-verified; a name mismatch is tolerated only when the cloud-supplied TURN address is an IP (media itself is end-to-end DTLS-SRTP). Without the setting only UDP relays are used, as before. **This creates no new network access**: login, signaling and media each still need an allowed network path. Connector errors expose only fixed categories/HTTP status; do not enable dependency TRACE logs that may record URLs or authentication information.

Host settings such as "lock after remote session" and "mute host" are stored in
`~/.config/uuremote/host_settings.json`. The same file also stores `local_unlock` (the
Windows-viewer fallback unlock, written by `uuremote-server set-unlock on|off`, off by default and
re-read on every desktop connection, so no restart is needed). The same file stores `video_encoder`
(`auto`/`cpu`/`vaapi`/`nvenc`) and `video_codec` (`auto`/`h264`/`h265`), written by
`uuremote-server set-encoder` and `uuremote-server set-codec` (illegal arguments exit 2).
A value other than `auto` beats `UU_VIDEO_ENCODER` / `UU_VIDEO_CODEC`; `auto` or a missing
field falls through to the environment, then to auto (NVENC then CPU when an NVIDIA driver
is loaded; CPU with no probe when it is not; codec stays H.265 on hardware and H.264 on CPU).
The probe runs in the background at startup and does not delay the first picture. A success
stays cached until the process exits, except when NVIDIA presence (`/proc/driver/nvidia/version`
or `/dev/nvidia0`) no longer matches the report: the next desktop connection then starts one
background re-probe (`warm_auto_probe`) and still uses the cached encoder until the new result
is stored. An NVENC failure is kept for 10 minutes, and the next desktop connection after that
starts the same background re-probe while still using the cached encoder. `set-encoder` and
`set-codec` both send `SIGUSR2` to the host in `host.pid` when that process is this program.
An encoder change switches each live desktop stream without disconnecting and keeps the codec
negotiated for that session. A failed start follows the existing fallback (in-process, then the
FFmpeg process, then CPU). After a hand edit, `kill -USR2 $(cat ~/.config/uuremote/host.pid)`
does the same. `SIGUSR2` does not re-probe. A codec change takes effect the next time a desktop
connection starts; the running host only logs it. Explicit `vaapi` with 真彩 stays on VAAPI,
encodes 4:2:0, and reports chroma 4:2:0 in CaptureSettingSync field 3. If the chosen encoder
cannot start, the stream falls back to CPU and logs a warning. VAAPI is not an auto candidate
until #33.

The environment variables above can also live in one file: `~/.config/uuremote/env.conf` (next to `config.json`), one `KEY=VALUE` per line, a leading `#` comments the whole line (values may contain `#`), only uppercase `UU_` setting names are accepted — except `UU_CONFIG`, refused here because it would point the config file somewhere else than this file (real environment only). A variable already set in the real environment wins (the unit's `Environment=` stays the override layer); the file is read once at startup, so a restart is needed after an edit. Account credentials (`UU_TOKEN` / `UU_CSRF` / `UU_USER_ID` / `UU_SIGN_KEY` / `UU_SYSTEM_ID`) are refused there — they belong to `config.json` or the real environment. Rejected lines are logged by line number and key only, never by value. It is the durable home for tuning knobs (`UU_FT_BLOCK`, `UU_DESKTOP_BACKEND`, …) that a systemd unit reinstall would wipe.

Custom bitrate follows the Mbps value selected in the client; for example, 1 Mbps sets an encoder cap of 1000 kbit/s.

FFmpeg and in-process libx264 CPU H.264 encoding use the same average bitrate (ABR) policy: target 3/4 of the effective cap, with a VBV buffer equal to the cap clamped to 500–8000 kbit. Auto and unlimited custom quality start with an 8 Mbit/s ceiling; other modes use the viewer’s selection. The congestion governor can lower this cap and applies changes by restarting the encoder.

## Let an AI agent install or develop it

If you use Claude Code, Codex, Cursor or a similar coding agent, have it read [AGENTS.md](AGENTS.md) first.
It is written for language models: build and install steps, a code map, protocol notes and development rules,
enough to take over installation or development.

For local encoding diagnostics, `desktop-video-probe [output.h264]` accepts `UU_PROBE_FPS`, `UU_PROBE_FRAMES` (default 5), and `UU_PROBE_QUALITY` (1–5); set `UU_PROBE_INPUT=clip.y4m` (also `.mp4` or `frames/%05d.png`) to bypass desktop capture and measure fixed input with the same production FFmpeg encoding options, printing dimensions and encoding statistics, and optionally `UU_PROBE_LOOP=1` to repeat until the requested frame count (unreadable or short input exits nonzero; fixed input always uses the external FFmpeg pipeline).

### Host session hooks

Merge the following `hooks` block into `~/.config/uuremote/host_settings.json` (mode 0600).
For example, on Omarchy, use `notify-send` to announce desktop connections and disconnections:

```json
{
  "hooks": {
    "session_begin": ["notify-send 'UU Remote' 'Remote desktop connected'"],
    "session_end": ["notify-send 'UU Remote' 'Remote desktop disconnected'"],
    "lock": []
  }
}
```

- The first connected desktop runs `session_begin` and the last desktop to end runs `session_end` in the background. File transfer, terminal, and port mapping count only after taking the desktop role. The first frame waits for any previous cleanup, then gives its begin commands up to five seconds.
- A nonempty `lock` list replaces `loginctl lock-session` for the viewer's Lock action and auto-lock on disconnect. Auto-lock runs before the end commands.
- Commands run in order through `sh -c` as the local host user. Each command gets up to three seconds. The end and lock lists each get up to ten seconds. Failures and timeouts log the index, exit status, and elapsed time. Both output streams are discarded. Later commands still run within the time budget.
- `UU_SESSION_TYPE` is `account`, `assist`, or `unknown`. On a signed-in host with a recent assist challenge, an offer that cannot be matched to the challenge is labeled `unknown`. Begin, end, and auto-lock use the first desktop's type. The viewer's Lock action uses the requesting desktop's type.
- Begin, end, and auto-lock commands are read when the first desktop connects. The Lock action reads them when requested. The capture backend determines whether it can select a virtual output created by a hook.

## How it works

```mermaid
flowchart LR
    App["Official client<br/>Mac / Windows / mobile"] <-- "WebRTC: video · audio · data channels" --> Host["uuremote-server<br/>(Linux)"]
    App <-- signaling --> Cloud["UU Remote cloud"]
    Host <-- "Socket.IO signaling · device login" --> Cloud
    Host --> X11["X11 / Wayland<br/>capture and input"]
    Host --> FF["FFmpeg<br/>H.264 / Opus"]
    Host --> Sys["PAM · logind · PipeWire"]
```

- The host registers with UU Remote as a "Windows PC", so the official clients recognize it directly.
- The screen is encoded to H.264 and the sound to Opus with FFmpeg, both sent over WebRTC; keyboard, mouse,
  clipboard, files and terminal use WebRTC data channels.
- Protocol details were learned by observing the official clients' traffic and analyzing their publicly
  released programs, for interoperability only. This repository contains **no** NetEase programs, logos or assets.

## Security and privacy

- By default, signed-in graphical hosts upload the current wallpaper image to UU's file service for device-card backgrounds. Set `UU_WALLPAPER_UPLOAD=0` to disable this upload.
- Logs never contain keystrokes, terminal text, clipboard contents, file contents, passwords or tokens.
- For auto unlock the password is stored in the **viewer** (the official client). The host only checks it
  once with PAM; it is never written to disk or logs.
- The host-side fallback unlock (`uuremote-server set-unlock on`) skips the password and runs
  `loginctl unlock-session` directly: its trust model is "a device logged in to the same UU account",
  the same level of access the terminal tool already has against a logged-in user. It is off by
  default; enabling it means you accept that same-account devices unlock the screen without a
  password. The password-based path from Android / Mac / iPhone viewers is unchanged: a connection
  that did send an unlock request (even one with a rejected password) is never given the fallback,
  so the fallback cannot be used to walk around the password check.
- Only devices logged in to the same UU account can connect. Keep your UU account safe.

## License

Released under the [GPL-3.0](LICENSE): you may use, modify and redistribute it, but redistributed versions
(including modified ones) must also be released under the GPL-3.0.

## Disclaimer

- "NetEase", "网易" and "UU 远程 / UU Remote" are names and trademarks of NetEase, Inc. This project is not
  affiliated with, authorized or endorsed by NetEase.
- It was built for interoperability. Use it in accordance with the UU Remote user agreement and your local
  laws, at your own risk.
- NetEase or other rights holders with concerns: please contact [@ai_fengshou](https://x.com/ai_fengshou)
  on X and I will cooperate or take the project down.

## Acknowledgements

- The NetEase UU Remote team, for a remote tool that is a pleasure to use.
- [webrtc-rs](https://github.com/webrtc-rs/webrtc), FFmpeg, GTK and the other open-source projects this builds on.
- Most of the code was written with the help of Claude and Codex.

### H.265 / HEVC

When both sides support H.265 and the host has a hardware encoder (NVENC / explicit VAAPI), the host uses it (as the official host does: the host picks the codec from both
capability lists; the official Mac viewer lists H265 first in its SDP). The first desktop connection probes a
synthetic frame and announces encoder support with CodecNegotiation. `hevc_nvenc`, `libx265` and explicit
`UU_VIDEO_ENCODER=vaapi` (`hevc_vaapi`); hardware failure falls back to software HEVC, then to H.264.
`UU_VIDEO_CODEC=h264` forces H.264. 8-bit; true color 4:4:4 uses hevc_nvenc `rext` / libx265 `main444-8`.
Verified with the official Mac viewer on an RTX 3090 (hevc_nvenc, including 4:4:4) and with the official Android
viewer on Intel Alder Lake-P (iHD): 2560x1440 fully hardware-encoded, 58 fps decoded at about 10 ms. libx265 is
still not verified against a real viewer.
With CPU-only encoding the default is H.264: libx265 is about ten times slower than libx264 (measured ~15 vs ~155 fps
at 1080p on a 4-core ARM host, #59); `UU_VIDEO_CODEC=h265` forces H.265. The applied frame rate comes from the viewer's
quality/fps menu; `UU_DISPLAY_FPS` only changes the reported display refresh rate.

HEVC access units are split on RFC 7798 picture boundaries instead of AUDs: `hevc_vaapi` with `-aud 1` writes an
AUD only at IRAPs and drops every other picture from the bitstream, so an AUD-based reader turns a whole GOP into
one "frame" and the IRAP gate then rejects all of them: the connection stalls at "transferring" while the host
sends about 12 kbit/s. `UU_VIDEO_CODEC=h265` selects H.265 explicitly for A/B diagnosis.

### VAAPI

Hyprland native capture can opt into **DMA-BUF → in-process VAAPI** with damage-driven pacing and low-rate idle keepalives. Build `wayland,inproc-av`, set `UU_WAYLAND_DMABUF=1 UU_WAYLAND_VAAPI_INPROC=1`, and select `vaapi`. It reuses the existing VAAPI engine; see [native Wayland VAAPI](docs/wayland-vaapi.md) for limits, fallback and verification.


`UU_VIDEO_ENCODER=vaapi` or `set-encoder vaapi` selects Intel/AMD H.264 VAAPI explicitly.
`UU_VAAPI_DEVICE` defaults to `/dev/dri/renderD128` (render-node permissions required).
`auto` is NVENC then CPU when an NVIDIA driver is present, and CPU otherwise. VAAPI is
selected only explicitly; putting it in auto waits on #33.
The FFmpeg process uploads NV12 frames to a VAAPI frame pool; a self-built `--features inproc-av`
binary instead runs VAAPI in process on X11 (a DRI3 DMA-BUF of the root window zero-copy, or XShm
upload without DRI3, then VPP to NV12 and VCN; H.264/HEVC).
VBR uses the viewer bitrate preset and CQ-derived minimum QP, no B-frames, async depth 1,
AUD and the existing GOP/VFR timing. Unsupported device/driver/initialization falls back to libx264
with a warning. Accepted on Intel UHD 770 (iHD) with the default FFmpeg process pipeline and the official Mac
viewer (presets, fps, scaling, reconnect; no fallback, ~40% less CPU than libx264 — a figure from the
FFmpeg-process-pipeline era). AMD iGPUs are verified on
the **in-process engine** (`--features inproc-av`): end-to-end sessions with the official Mac viewer passed
acceptance on HawkPoint (Mesa 26.2.3) and Cezanne (Mesa 26.2.5) — HEVC, presets, fps, scaling; on Cezanne,
H.264 and both capture paths were additionally probe-verified: the XShm upload (decodable bitstream, correct
picture) and the DRI3 zero-copy import. Measured on one machine (1920x1200@60, Cezanne iGPU + RTX 3050 Ti):
in-process VAAPI costs about **1/12** of the per-frame encode CPU of libx264 (FFmpeg pipeline, superfast)
and about **1/5** of in-process NVENC. The FFmpeg process pipeline (what the release packages use) is not
separately verified on AMD.

The default VAAPI VBV buffer (100-500 kbit) squeezes keyframes hard at high resolution: on a 2560x1440
H.264 VAAPI stream capped at 30 Mbit/s the first IDR measured 59,910 bytes and the picture blurred at
every GOP before sharpening back. `UU_VAAPI_BUFFER_MS=250` (buffer = bitrate cap x ms/1000) restored that
first IDR to 142,397 bytes and raised the worst-frame Y-SSIM from 0.9492 to 0.9933 without raising the
average bitrate. Off by default; unset or out of the 10-1000 ms range keeps the old buffer. Larger
keyframes can queue briefly on a weak link, so start at 250 ms.

### Virtual audio / 虚拟声卡

The viewer's 静音运行 switch creates the null sink `uu-remote-sink`,
moves streams from the original default output and captures `uu-remote-sink.monitor`.
New output goes to this sink; streams explicitly pinned to other outputs are untouched.
The last desktop session restores the previous default output and unloads the module.
`mute_permanent` retains the physical mute policy, but still releases the virtual sink.
A private recovery record beside the config and a process lock recover crash leftovers on startup.
`pactl` is used when installed (PulseAudio / PipeWire-pulse); plain PipeWire systems without it (default
Ubuntu desktop) use `pw-cli`/`wpctl` for the same sink and WirePlumber moves playing streams. Accepted on
Ubuntu 24.04 with the official Mac viewer. When routing is unavailable, the existing mute/monitor path remains.
Changing the switch restarts only the scoped audio encoder; normal non-muted capture is unchanged.
`virtual-audio-probe` temporarily routes output for five seconds and restores it (local diagnostic).

### Virtual desktop user bus

The supervisor imports DISPLAY and XAUTHORITY into the linger user bus, waits for authenticated
X11 readiness, and keeps its cleanup trap alive. The sample drop-in uses `%t/uu-virtual-99.Xauthority`.
Use a dedicated headless account. See the [setup and official Mac acceptance checklist](contrib/virtual-desktop/ACCEPTANCE.md).

### Arch Linux / Omarchy

```sh
sudo pacman -S --needed base-devel rust pkgconf clang ffmpeg libx11 libxext libxtst libxfixes gtk3 \
  wayland libxkbcommon wl-clipboard libpipewire glib2 libpulse
cargo test --locked --features wayland
cargo build --release --features wayland
```

Omarchy uses Hyprland: run in its user session, select `UU_DESKTOP_BACKEND=wayland`,
and retain `WAYLAND_DISPLAY` / `XDG_RUNTIME_DIR`. This requires wlr-screencopy and the
virtual input protocols supported by Hyprland; other compositors may need `--features wayland,portal`.
For uinput, load `uinput` (at boot: `echo uinput | sudo tee /etc/modules-load.d/uinput.conf`) and apply the uaccess rule above; seat ACLs require an active login.
For unattended accounts, explicitly restrict `/dev/uinput` access to a dedicated group, e.g. `z /dev/uinput 0660 root uinput`
in `/etc/tmpfiles.d/uinput.conf` plus `sudo usermod -aG uinput <user>` (dedicated account only).
This permission can inject into the whole seat, including lock/greeter screens.
`UU_INPUT_BACKEND=uinput` requests kernel devices; verify startup actually reports uinput.
In Hyprland / uwsm sessions `default.target` may start before the compositor exports `WAYLAND_DISPLAY`;
tie the unit to the graphical session instead (community-verified autostart on Omarchy):
`After=` and `PartOf=graphical-session.target`, `ConditionEnvironment=WAYLAND_DISPLAY`,
`Environment=UU_DESKTOP_BACKEND=wayland` (no `DISPLAY`), and `WantedBy=graphical-session.target`.
Keep the unit name `uuremote-native.service` (not a template `uuremote-native@.service`): the desktop icon and
`uuremote-server show` always start that name (override with `UU_SERVICE_UNIT`). `niri --session` also imports
`WAYLAND_DISPLAY` before it is ready, so the same unit applies to niri (#55).
Optional VAAPI: `intel-media-driver` (modern Intel) or `libva-mesa-driver` (AMD), `libva-utils`
for `vainfo`. Optional KMS: `libdrm`. Virtual Xfce: `xorg-server-xvfb xorg-xauth xorg-xdpyinfo
xfce4-session xfce4-panel xfdesktop xfwm4 gnome-terminal`.
If building `viewer-ffmpeg`, rolling Arch FFmpeg may be newer than supported 6.x; use a separate FFmpeg 6 prefix rather than downgrading system FFmpeg (`inproc-av` native NVENC on the host does not depend on FFmpeg).
User-bus headless setup and the official Mac checklist: [virtual desktop acceptance](contrib/virtual-desktop/ACCEPTANCE.md).

### Experimental KMS / 实验后端

`--features kms` plus explicit `UU_DESKTOP_BACKEND=kms` enables a limited linear-framebuffer
prototype; `UU_KMS_DEVICE=/dev/dri/card0`. Requires libdrm headers and deliberately granted
`cap_sys_admin+ep`, plus card-node access. It is never automatically selected or granted privileges.
This capability is broad: it applies to the whole network-facing process and can expose greeter/lock screens that portal consent would hide. Use it only on a disposable machine with a reviewed binary; inspect with `getcap`, revoke with `sudo setcap -r <path>`. A VM greeter capture was solid black, so lock/greeter screens are not supported.
The VM GDM greeter capture was solid black (failed visual acceptance); lock/greeter support and Intel/AMD hardware remain unverified. Use uinput for input; clipboard
is unavailable without a desktop session. No default release behavior changes.
No official "no desktop" error code was found for headless desktop offers, so the existing offer behavior is retained.

## Experimental native viewer (uuremote-viewer)

See [SDL viewer video scheduling](docs/viewer-video-scheduling.md).

The viewer sends input heartbeats every 30 ms, matching the official controller,
so the Mac host's 200-ms input watchdog does not release held keys or mouse drags.
See [input heartbeat evidence](docs/viewer-input-heartbeat.md).

Viewer media sockets request a 4 MiB UDP receive buffer, subject to OS limits, to reduce kernel drops during large keyframe bursts. Video reordering allows time for WebRTC retransmissions before dropping the initial Mac keyframe and its SPS/PPS. The compressed-video queue accommodates repair bursts with both count and byte limits. Ordered video is processed immediately; actual packet gaps wait up to about 250 ms before being skipped. `UU_VIEWER_DIAGNOSTICS=1` adds stage-by-stage video-type counts and drop reasons to a direct `connect` command, without logging picture content; see the scheduling notes above.
For account-connected Mac desktops, explicit FFmpeg errors about missing startup parameters trigger a fresh connection after eight seconds without a picture, provided CONTROL/echo and video reception are working. At most three retries are allowed. Sessions that have displayed a picture, ordinary slow startup and remote assistance do not trigger this recovery.
A second case is a CONTROL channel that never opens at all: the host then never completes the echo handshake and never creates a video track for the session, so no picture can arrive. The recovery above depends on the decoder reporting missing startup parameters, which does not happen while the channel is closed, so this session is tracked separately: a channel that stays closed for longer than `UU_VIEWER_CONTROL_WAIT_MS` (30 seconds by default) also triggers a fresh connection, with the same limit of three retries. The official Mac host sometimes needs 10–20 seconds to open the CONTROL channel, so the default leaves room for it.

`uuremote-viewer` is a Linux **viewer/controller**: it connects to and controls other devices on your UU account (official Windows / Mac
hosts or this project's Linux host), and can start remote assistance with someone's device ID and code. It is experimental and
separate from the host `uuremote-server`; the default host build and behaviour are unchanged.
Desktop connections to the official Linux host use the same keyboard codes as Windows hosts.

**Get it**: release tarballs include `uuremote-viewer` (x86_64) from this version on. Runtime needs GTK3, SDL2 (Ubuntu/Debian:
`libsdl2-2.0-0`) and the `ffmpeg` command; SDL desktop windows synchronize text clipboard directly on Wayland/X11 without extra clipboard tools; the terminal needs a local
terminal emulator (`TERMINAL` selects one). From source: `sudo apt install libsdl2-dev`, then
`cargo build --release --locked --features native-viewer,viewer-sdl --bin uuremote-viewer`.

Key combinations use the left/right modifier state attached to each SDL key event. Focus loss releases remote keys; after focus returns, the next non-modifier key restores any still-held Shift/Ctrl/Alt/Win (Command on Mac). When controlling an official Mac host, holding a regular key forwards OS repeat events as repeated `kbd_press` messages (macOS synthetic `CGEvent` injection does not auto-repeat; Windows/Linux hosts still handle repeat on the host side so they never double-repeat). Keys default to physical-position forwarding (`Super`/`Win` maps to `Command` on Mac) so raw terminal `Ctrl` chords stay intact; enable **Control center → Peripherals → Mac editing shortcuts (Ctrl → Cmd)** (`mac_shortcuts` in `viewer.json`, or `UU_VIEWER_MAC_SHORTCUTS=1`) to optionally map `Ctrl(+Shift)+A/C/F/V/X/Z` to `Command` while leaving other `Ctrl` and `Ctrl+Alt+*` chords unchanged. This is built in, with no adapter required.

Control-center text uses actual font em sizes, with 16 px menu labels so CJK fonts remain readable. To enlarge the controls further, launch with `UU_VIEWER_UI_SCALE=1.5 uuremote-viewer ui`; menu geometry and hit targets scale together.

If touchpad natural scrolling feels reversed remotely, enable **Control center → Peripherals → Follow local natural scrolling** in the remote window.
Normal mouse wheel direction stays unchanged; the option takes effect immediately for both axes and precise natural scrolling. The `follow_natural_scroll` preference is saved in `~/.config/uuremote/viewer.json` (default `false`) and restored on the next connection.

Under **Control center → Display → Resolution**, choose “Follow the remote” or “Match this window”. In Match this window mode, entering/leaving fullscreen, maximizing or resizing sends a new request once the window size has settled for about 150 ms (identical requests are deduplicated); clicking Match this window again always resends it so a host-side rejection can be retried. Official Mac hosts only accept modes they advertise: the viewer parses the host's `ScreenSources`, picks the current screen's closest advertised mode, and sends its screen ID, logical size and pixel size. It also switches and saves the quality to Original 20M (`quality` in `viewer.json`, which affects subsequent connections), because Auto/HD caps the Mac stream back to 1080p/1440p. Non-Mac hosts (including this project's Linux host) still request the current window size directly, including the current screen ID when screen information is available so resizing does not switch back to the default screen; without screen information the viewer falls back to that behavior.

The viewer mirrors remote PNG pointer shapes (including text and window-resize cursors) with their hotspots. Leaving the remote picture or opening local controls restores the local arrow.

SDL clipboard access reuses the desktop window to avoid temporary-window Dock churn on GNOME Wayland (#37).
On niri, data-control-capable `wl-clipboard` is used instead, so synchronization does not require window focus.
Other SDL backends synchronize only while that window is focused. The 30 KiB text limit applies. Selections without a supported
text format are skipped; empty-text detection depends on the SDL2 backend. Builds without SDL retain the command backend.
SDL2 reads selections synchronously, so a slow selection owner can temporarily block the window; the bridge timeout cannot interrupt it.
GNOME-to-official-Mac bidirectional clipboard synchronization is still unverified; this change does not resolve host compatibility.

**Use**:
- `uuremote-viewer login`: QR login (reuses the sibling `uuremote-server` login window; `--no-gui` prints a terminal QR). The viewer
  shares `~/.config/uuremote/config.json` with the host (`UU_CONFIG` selects another), so it **cannot connect to a host on the same
  machine with the same identity**; other devices are fine.
- `uuremote-viewer ui`: launcher listing your devices: desktop, view-only, files, terminal, port mapping, reboot/shutdown, assistance.
  The This device card in All devices and Remote assistance opens the running host window. If the host service is stopped, Open settings takes you to the opt-in switch under Security.
  **Settings → Security** can also open the host window, where you manage assistance permissions, verification method, and codes.
  The Keyboard tab configures the default keyboard handling mode, provides visual shortcut recording and preset templates for the blacklist/whitelist, and lists built-in SDL desktop shortcuts.
- **Settings → Network** defaults to direct connections and can opt into proxy environment variables. The choice is saved in `viewer-proxy`
  beside the config and applies to new viewer connections and QR sign-in. Both the viewer CLI and the launcher read `env.conf` from the
  same directory on startup. `UU_USE_PROXY` in the process environment or `env.conf` takes precedence and makes the GUI choice read-only.
- CLI: `connect DEVICE false - echo legacy [--view-only]` (desktop), `files DEVICE ls|get|put …`, `terminal DEVICE [SESSION]`,
  `terminal-ui DEVICE NAME`, `portmap DEVICE LOCAL_PORT HOST PORT [LOCAL_PORT HOST PORT ...]` (listens on 127.0.0.1 only; forwards multiple local ports over one session so sessions do not kick each other off), `power DEVICE reboot|shutdown`, `unbind DEVICE` (remove a device from the account; also under "More tools" in the launcher),
  `assist CONNECT_ID` (the code is read from one stdin line, never an argument). See `uuremote-viewer --help`.
- **Secure `type` input** (inject keystrokes into an open desktop session — lock-screen PIN/password; never put secrets on argv):
  ```sh
  # Preferred: open desktop via ui/connect first, then type (reuses the session; does not kick the live view)
  UU_INPUT_ENV=UU_SECRET UU_SECRET='…' \
    uuremote-viewer type DEVICE [--delay-ms 40] [--omit-last 1] [--snapshot /path/out.png]
  # Or: printf '%s' '…' | uuremote-viewer type DEVICE
  # Validate only, no network: uuremote-viewer type DEVICE --dry-run
  # If no desktop viewer is running you must pass --new-session (opens a new peer and replaces any already-open desktop window; upstream #30)
  ```
  Brace tokens: `{Enter}` `{Tab}` `{Esc}` `{Backspace}` `{Ctrl+Alt+Del}` …; `{{` is a literal `{`.
  **Layout**: characters are mapped for **US QWERTY** only (non-US layouts may mistype symbols/letters).
  **Windows numeric PIN**: Windows often submits automatically once enough digits are entered — usually no `{Enter}` needed. Use `--omit-last N` to omit the last N characters when you want to fill without signing in.
  Logs and `--dry-run` report lengths/event counts only. When reusing a session, about one second after sending, a PNG frame is saved (default under `$XDG_RUNTIME_DIR/uu-viewer-type/`, mode 0600); the path is logged and printed as `snapshot=…`.
- In the desktop window: Ctrl+Alt+F opens the files window on the same connection, Ctrl+Alt+M toggles the control center, Ctrl+Alt+G toggles the network-status HUD, and Ctrl+Alt+K switches the keyboard handling mode between **local first** and **remote first** (also under Control center → Peripherals → Keyboard). Configure shortcut exceptions visually in **Settings → Keyboard**, from **Control center → Peripherals → Configure shortcut lists…** (or `uuremote-viewer shortcuts-ui`), with live key recording and built-in presets (such as **Omarchy for remote Mac** blacklist and **Common remote switching / Mac Cmd** whitelists); changes are saved in `viewer.json` and apply immediately to open remote windows:
  - **Remote first** (`"grab_keys": true`): grabs the keyboard and uses `zwp_keyboard_shortcuts_inhibit_manager_v1` to inhibit compositor global shortcuts and send them to the remote host (for example local Super+Tab sends Cmd+Tab to a Mac). Blacklist entries in `"local_shortcuts": ["Super+F", "Super+L"]` stay on the local desktop and are not sent to the remote host.
  - **Local first** (`"grab_keys": false`): keeps the official Linux system shortcuts (any Meta/Super combination, Alt+Tab, Alt+Shift+Tab, Alt+Esc, Alt+F4, Ctrl+Esc, Ctrl+Shift+Esc, PrintScreen) on the local desktop, plus local compositor bindings read from `hyprctl binds` on Hyprland. Whitelist entries in `"remote_shortcuts": ["Super+Tab"]` are captured and sent to the remote host instead. An empty whitelist does not grab the keyboard.
  - A shortcut is written as `Modifier+Key`; modifiers accept `Ctrl`/`Alt`/`Shift`/`Super` (aliases `Meta`/`Cmd`/`Win`), and keys include letters, digits, `F1`–`F24`, `Tab`/`Return`/`Escape`/`Space`/arrows and more. Viewer chords such as `Ctrl+Alt+F/M/G/K` always stay local and are not valid exception entries. Local shortcuts are replayed through a Wayland virtual keyboard (`zwp_virtual_keyboard_v1`), so the compositor must support it (verified on Hyprland). Each list applies only to its corresponding mode.
  The viewer uses SDL's native Wayland driver unless `SDL_VIDEODRIVER` is explicitly set (if native Wayland initialization fails it falls back to SDL's automatic driver, e.g. X11/XWayland); manually selecting the X11 driver runs under XWayland, where keyboard grabs cannot suppress compositor global shortcuts. `UU_VIEWER_AUDIO=0` disables sound,
  `UU_VIEWER_CLIPBOARD=0` the clipboard, `UU_VIEWER_VIEW_ONLY=1` input; `UU_VIEWER_FFMPEG` selects the ffmpeg binary.
- **Relay or direct** (`UU_VIEWER_FORCE_RELAY`): the default follows the `force_relay` the cloud sent. Set it to
  `1` to use only the cloud's TURN relay instead of letting a direct candidate compete — with both peers behind
  NAT the direct path can be far slower than the relay. Measured against the official macOS host, the direct
  round trip was 350–1570 ms while the relay gave 18–24 ms. The request has no effect when the cloud lists no
  TURN server: the cloud's ICE policy is kept and a warning is logged.
- Desktop offers H.264 / H.265; the host chooses the codec. `UU_VIEWER_CODEC=h264` limits both SDP and decoder capabilities to H.264.
  The default request stays 4:2:0; `UU_VIEWER_CHROMA=444` requests true color (4:4:4) after CONTROL opens. The host may fall back to
  4:2:0, as reported by CaptureSettingSync. FFmpeg converts either chroma format to RGB24 for display.
- When the host advertises multiple screens in `ScreenSources`, **Control center → Display** shows a Screen list at the top (the screen names reported by the host, with the current screen marked); select one to switch. The current Follow the remote / Match this window mode is preserved. The list is hidden for a single screen.
- **Control center → More → Video decoding** offers Auto (prefer hardware), Hardware decoding (VAAPI) and Software decoding (FFmpeg); switching rebuilds the decoder and requests a keyframe. **Video codec (next connection)** offers Auto, H.264 and H.265; the saved choice wins over `UU_VIEWER_CODEC` (Auto still reads the variable). The network-status panel appends HW decode or SW decode after the frame rate and codec; it shows SW decode when FFmpeg reports a VAAPI initialisation failure and falls back, rebuilding as software decoding. `UU_VAAPI_DEVICE` selects the VAAPI render node (default `/dev/dri/renderD128`).
- Frames are decoded at the host's native resolution and scaled to the window with linear filtering. Each frame carries
  its actual dimensions, so resolution changes preserve decoder parameters and reference pictures instead of freezing
  after the first picture. `UU_VIEWER_SIZE=WxH` forces a fixed letterboxed canvas instead.

The SDL remote desktop window disables local IME text composition and forwards physical keys; use the remote host’s input method and its language toggle (for example, Shift) to enter Chinese.

Mac targets use native macOS keycodes; Windows / Linux targets retain Windows VK. Keys follow physical positions, without
automatically translating Ctrl to Command; on a Mac target the PC Super / Windows key acts as Command. Only verified target
platform values 1 (Windows / this project's Linux host) and 4 (Mac) are accepted; unknown values fail explicitly. Account
connections look up the selected device only when the platform is absent; assistance requires it in the join response.
View-only sessions skip this lookup. Media keys and some JIS-specific keys are not mapped; Mac platform detection for remote
assistance and ISO / JIS keyboards have not been tested live.

**Tested live** (author's setup, not full acceptance):
| Feature | Official Windows host | Official Mac host | This project's Linux host |
|---|---|---|---|
| Desktop video (H.264) | ✅ | ✅ | ✅ |
| H.265, 4:4:4 true color | — | — | ✅ (VM, libx265) |
| Keyboard, mouse | ✅ | — | ✅ |
| File list / download / upload | ✅ | — | ✅ |
| Port mapping, terminal | ✅ (PowerShell terminal) | — | ✅ |
| Clipboard (text) | host → viewer only; viewer → Windows not applied yet | — | ✅ both ways (VM) |
| Sound | unconfirmed (no audio packets while the host is silent) | — | ✅ (VM) |
| Remote assistance (ID + code) | — | — | ✅ (VM, guest host) |
| Terminal session list (create, double-click reattach, end) | — | — | ✅ (VM) |
| Reboot, shutdown | — | — | ✅ (VM) |
| Wayland desktop window and clipboard | — | — | ✅ Hyprland, KDE; GNOME window works; clipboard switched to SDL in v0.2.3 (#37, final revision not re-verified live) |

"—" = not tested yet. Only use reboot/shutdown on machines you can restart. **Not tested live**: H.265 / 4:4:4 with official hosts, multiple monitors. Logs carry field
numbers, sizes and states only, never keystrokes, clipboard or file contents, codes or credentials.

### Native gamepad and rumble (experimental)

The SDL viewer forwards one mapped controller and ordinary two-motor rumble through the existing desktop CONTROL channel to a Windows host or to this project's Linux host.
Default OFF: set `UU_VIEWER_NATIVE_GAMEPAD=1` to enable input; `UU_VIEWER_NATIVE_RUMBLE=0` disables feedback independently.
Guide forwarding, multiple controllers and adaptive triggers are unsupported; suspend, forced exit and network recovery are not comprehensively verified.
One reporting user tested input, phone-hotspot WAN, reconnect and rumble on one Windows/Steam Deck pair.
See [protocol evidence, design and limits](docs/deckpad-native-gamepad.md).
