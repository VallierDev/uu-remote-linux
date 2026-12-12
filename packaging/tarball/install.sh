#!/bin/sh
# Install uu-remote-linux from the release tarball for the current desktop user, and install FFmpeg
# (needed for desktop video) through the system package manager when it is missing.
# usage: ./install.sh [--yes] [--no-ffmpeg] [--show-host-launcher]
#   --yes                 install FFmpeg without asking
#   --no-ffmpeg           only check FFmpeg, never install it
#   --show-host-launcher  keep the host visible alongside the viewer on Omarchy
set -eu

assume_yes=0 ffmpeg_install=1 show_host_launcher=0
for arg in "$@"; do
  case $arg in
    -y|--yes) assume_yes=1 ;;
    --no-ffmpeg) ffmpeg_install=0 ;;
    --show-host-launcher) show_host_launcher=1 ;;
    -h|--help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown option: $arg (see --help)" >&2; exit 2 ;;
  esac
done

if [ "$(id -u)" = 0 ]; then
  echo "Run this as your desktop user, not root: the host is a per-user service. It asks for sudo only to install FFmpeg." >&2
  exit 1
fi

src=$(cd "$(dirname "$0")" && pwd)
bin=$HOME/.local/bin lib=$HOME/.local/lib/uu-remote-linux share=$HOME/.local/share
unit_dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user

# A running binary cannot be overwritten in place ("text file busy"): copy, then rename.
put() { install -Dm"$1" "$2" "$3.new" && mv -f "$3.new" "$3"; }

on_omarchy() {
  # Omarchy sessions commonly advertise Hyprland. A known different desktop takes precedence.
  case ":${XDG_CURRENT_DESKTOP:-${XDG_SESSION_DESKTOP:-${DESKTOP_SESSION:-}}}:" in
    *:[Oo]marchy:*) return 0 ;;
    ::|*:[Hh]yprland:*)
      command -v omarchy >/dev/null 2>&1 ||
        [ -x "${OMARCHY_PATH:-/usr/share/omarchy}/bin/omarchy" ] ||
        [ -x "$HOME/.local/share/omarchy/bin/omarchy" ]
      ;;
    *) return 1 ;;
  esac
}

[ -f "$src/uuremote-server" ] || { echo "uuremote-server not found next to install.sh" >&2; exit 1; }
put 755 "$src/uuremote-server" "$bin/uuremote-server"
[ -f "$src/uuremote-viewer" ] && put 755 "$src/uuremote-viewer" "$bin/uuremote-viewer"
for so in libuu-wayland.so libuu-portal.so; do
  [ -f "$src/$so" ] && put 644 "$src/$so" "$lib/$so"
done
common=$src/packaging/common
if [ -d "$common/desktop" ]; then
  icon=$share/icons/hicolor/scalable/apps/uu-remote-linux.svg
  # Match the Omarchy link even if its generated SVG is temporarily absent.
  if [ ! -L "$icon" ] || [ "$(readlink "$icon")" != "$HOME/.local/state/omarchy/current/icons/uu-remote-linux.svg" ]; then
    put 644 "$common/desktop/uu-remote-linux.svg" "$icon"
  fi
  [ -f "$bin/uuremote-viewer" ] && put 644 "$common/desktop/uu-remote-linux-viewer.desktop" "$share/applications/uu-remote-linux-viewer.desktop"
  host_entry=$share/applications/uu-remote-linux.desktop
  if [ "$show_host_launcher" = 0 ] && [ -f "$src/uuremote-viewer" ] && on_omarchy; then
    sed '/^\[Desktop Entry\]$/a\
NoDisplay=true' "$common/desktop/uu-remote-linux.desktop" > "$host_entry.new"
    chmod 644 "$host_entry.new"
    mv -f "$host_entry.new" "$host_entry"
  else
    put 644 "$common/desktop/uu-remote-linux.desktop" "$host_entry"
  fi
fi
echo "Installed uuremote-server to $bin"

# Same unit as packaging/common, pointing at ~/.local/bin. An existing unit is the user's: leave it alone.
if [ -f "$unit_dir/uuremote-native.service" ]; then
  echo "Kept existing $unit_dir/uuremote-native.service"
else
  [ -f "$common/systemd/uuremote-native.service.in" ] || { echo "uuremote-native.service.in not found under $common/systemd" >&2; exit 1; }
  mkdir -p "$unit_dir"
  sed 's|@EXEC_START@|%h/.local/bin/uuremote-server|g' "$common/systemd/uuremote-native.service.in" > "$unit_dir/uuremote-native.service"
  chmod 644 "$unit_dir/uuremote-native.service"
  echo "Created $unit_dir/uuremote-native.service"
fi
if command -v systemctl >/dev/null 2>&1; then systemctl --user daemon-reload 2>/dev/null || true; fi
if ! "$bin/uuremote-server" doctor --upgrade-status; then
  printf '%s\n' '无法获取升级状态。请运行 uuremote-server doctor --upgrade-status 再检查一次。' \
    'Upgrade status unavailable. Run uuremote-server doctor --upgrade-status to check again.' >&2
fi

# FFmpeg with libx264 is required: without it the viewer waits on 正在传输画面 forever.
ffmpeg_ok() { command -v ffmpeg >/dev/null 2>&1 && ffmpeg -hide_banner -encoders 2>/dev/null | grep -qw libx264; }

ffmpeg_cmd=""
ffmpeg_note=""
if command -v apt-get >/dev/null 2>&1; then
  ffmpeg_cmd="apt-get update && apt-get install -y ffmpeg"
elif command -v pacman >/dev/null 2>&1; then
  ffmpeg_cmd="pacman -S --needed --noconfirm ffmpeg"
elif command -v dnf >/dev/null 2>&1; then
  # Fedora's own ffmpeg-free has no libx264; the full build is in RPM Fusion, which we do not enable for you.
  if dnf repolist --enabled 2>/dev/null | grep -qi rpmfusion-free; then
    ffmpeg_cmd="dnf install -y --allowerasing ffmpeg"
  else
    ffmpeg_note="Enable RPM Fusion (https://rpmfusion.org/Configuration), then: sudo dnf install --allowerasing ffmpeg"
  fi
elif command -v zypper >/dev/null 2>&1; then
  ffmpeg_note="openSUSE's ffmpeg has no libx264; add the Packman repository, then: sudo zypper install ffmpeg"
else
  ffmpeg_note="Install FFmpeg with libx264 from your distribution, or set \"ffmpeg_root\" in ~/.config/uuremote/config.json"
fi

ffmpeg_ready=1
if ffmpeg_ok; then
  echo "FFmpeg with libx264: found"
else
  if command -v ffmpeg >/dev/null 2>&1; then echo "FFmpeg is installed but has no libx264."; else echo "FFmpeg is not installed."; fi
  if [ "$ffmpeg_install" = 1 ] && [ -n "$ffmpeg_cmd" ]; then
    answer=n
    if [ "$assume_yes" = 1 ]; then
      answer=y
    elif [ -t 0 ]; then
      printf 'Install it now with: sudo sh -c "%s"? [Y/n] ' "$ffmpeg_cmd"
      read -r answer || answer=n
      case $answer in ""|y|Y|yes|YES) answer=y ;; esac
    fi
    if [ "$answer" = y ]; then
      if [ "$(id -u)" != 0 ] && ! command -v sudo >/dev/null 2>&1; then
        echo "sudo is not available; run as root: $ffmpeg_cmd" >&2
      else
        sudo sh -c "$ffmpeg_cmd" || echo "FFmpeg installation failed." >&2
      fi
    fi
  fi
  if ffmpeg_ok; then
    echo "FFmpeg with libx264: installed"
  else
    ffmpeg_ready=0
    if [ -n "$ffmpeg_cmd" ]; then echo "Install it with: sudo sh -c \"$ffmpeg_cmd\""; else echo "$ffmpeg_note"; fi
  fi
fi

case ":$PATH:" in *":$bin:"*) ;; *) echo "Note: $bin is not on PATH; add it or call $bin/uuremote-server directly." ;; esac
cat <<NEXT

For a first install (as this user, inside the graphical session):
  uuremote-server login                                  # scan the QR code with the UU Remote app
  systemctl --user enable --now uuremote-native.service  # start with the graphical session
Desktops that do not export DISPLAY to systemd (e.g. Xfce) need a drop-in; see README step 4.
NEXT
if [ "$ffmpeg_ready" = 0 ]; then
  echo "WARNING: desktop video will not start until FFmpeg with libx264 is installed." >&2
  exit 1
fi
