#!/bin/sh
# Install or repair the UU Remote Linux launcher icons on Omarchy 4.6 or later.
set -eu

# Match the application's language precedence without requiring an installed binary.
language() {
  language_file=$(dirname -- "${UU_CONFIG-${XDG_CONFIG_HOME:-$HOME/.config}/uuremote/config.json}")/language
  saved=
  if [ -r "$language_file" ]; then read -r saved < "$language_file" || :; fi
  for choice in "${UU_LANG:-}" "$saved" "${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}"; do
    case $choice in
      [zZ][hH]*) printf 'zh\n'; return ;;
      [eE][nN]*) printf 'en\n'; return ;;
    esac
  done
  printf 'en\n'
}
lang=$(language)
say() {
  if [ "$lang" = zh ]; then printf '%s\n' "$1"; else printf '%s\n' "$2"; fi
}
fail() { say "$@" >&2; exit 1; }
if [ "$#" -ne 0 ]; then
  case $1 in
    -h|--help)
      say "用法：$0" "Usage: $0"
      say '在 Omarchy 4.6 或更高版本上安装或修复 UU 远程 Linux 图标。' \
        'Install or repair the UU Remote Linux icon sets on Omarchy 4.6 or later.'
      exit 0 ;;
    *) fail "未知选项：$1（请查看 --help）" "Unknown option: $1 (see --help)" ;;
  esac
fi
[ "$(id -u)" != 0 ] || fail '请以 Omarchy 桌面用户身份运行此命令。' 'Run this as your Omarchy desktop user.'

src=$(CDPATH='' cd "$(dirname "$0")" && pwd)
name=uu-remote-linux.svg
original=$src/../../packaging/common/desktop/$name
sets=$HOME/.config/omarchy/icons
generated=$HOME/.local/state/omarchy/current/icons/$name
launcher=${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps/$name
state=${XDG_STATE_HOME:-$HOME/.local/state}/uu-remote-linux

if command -v omarchy >/dev/null 2>&1; then
  omarchy=omarchy
elif [ -x "${OMARCHY_PATH:-/usr/share/omarchy}/bin/omarchy" ]; then
  omarchy=${OMARCHY_PATH:-/usr/share/omarchy}/bin/omarchy
elif [ -x "$HOME/.local/share/omarchy/bin/omarchy" ]; then
  omarchy=$HOME/.local/share/omarchy/bin/omarchy
else
  fail '渲染这些图标需要 Omarchy 4.6 或更高版本。' 'Omarchy 4.6 or later is required to render these icons.'
fi
if [ ! -f "$original" ] || [ ! -f "$src/icons/papercraft/$name.tpl" ] || [ ! -f "$src/icons/arcade/$name.tpl" ]; then
  fail '需要原始 SVG 和两个模板。请从解压后的发行包或源码目录运行此命令。' \
    'The original SVG and both templates are required. Run this from the release tarball or source tree.'
fi

mkdir -p "$state"
exec 9>"$state/.icon-setup.lock"
flock 9

exists() { [ -e "$1" ] || [ -L "$1" ]; }
omarchy_link() { [ -L "$launcher" ] && [ "$(readlink "$launcher")" = "$generated" ]; }
project_icon() {
  [ -f "$launcher" ] && [ ! -L "$launcher" ] || return 1
  if cmp -s "$original" "$launcher"; then return 0; fi
  checksum=$(sha256sum < "$launcher") || return 1
  # Previous packaged PNG-derived, redrawn and apricot SVGs. Match bytes to leave user artwork alone.
  case ${checksum%% *} in
    fceaf502fcf1261a0e5d24028d67274aecc22fef520f63bbe254a85601e6e85c|\
    5a22a53da4dfe18aabf394dd8321446c58b92f5335b4842032beb9d08c320187|\
    a4b832781536d499378aa01e08b8ac8fbc6f1c1c743cb0876754a8c98431c9f9|\
    ab522d6e8cb96e5b976eba0a39051a13ed718ae972714fe8a13776838b859a0a) return 0 ;;
    *) return 1 ;;
  esac
}

install_variant() {
  variant_dir=$sets/$1
  if exists "$variant_dir/$name" || exists "$variant_dir/$name.tpl"; then return; fi
  mkdir -p "$variant_dir"
  temp=$(mktemp "$variant_dir/.uu-remote-icon.XXXXXX")
  # Publish a complete SVG without replacing a template created in the meantime.
  if ! install -m644 "$2" "$temp" || ! mv -n "$temp" "$variant_dir/${2##*/}"; then
    rm -f "$temp"
    fail "无法将图标安装到 $variant_dir" "Could not install icon in $variant_dir"
  fi
  rm -f "$temp"
}

install_variant papercraft "$src/icons/papercraft/$name.tpl"
install_variant arcade "$src/icons/arcade/$name.tpl"
install_variant original "$original"

backup=
restore_icon() {
  [ -n "$backup" ] && [ -f "$backup" ] || return 0
  if ! exists "$launcher" || omarchy_link; then
    if mv -f "$backup" "$launcher"; then
      rmdir "$(dirname "$backup")"
      say "已恢复图标 $launcher" "Restored icon at $launcher" >&2
      return
    fi
  fi
  say "原图标已备份到 $backup" "Previous icon backed up at $backup" >&2
}
trap restore_icon EXIT
trap 'exit 1' HUP INT TERM

if exists "$launcher" && ! omarchy_link; then
  if ! project_icon; then
    say "已补齐 Omarchy 图标，保留了自定义启动图标 $launcher" \
      "Installed missing Omarchy variants. Kept custom launcher icon at $launcher"
    exit 0
  fi
  mkdir -p "$state/icon-backups"
  backup_dir=$(mktemp -d "$state/icon-backups/previous.XXXXXX")
  backup=$backup_dir/$name
  mv "$launcher" "$backup"
fi

# Omarchy reads the current palette and icon set under its own render lock.
"$omarchy" theme set icons || fail 'Omarchy 无法渲染当前图标集。' 'Omarchy could not render the current icon set.'
if ! omarchy_link || [ ! -f "$launcher" ]; then
  fail '当前 Omarchy 图标集未生成启动图标。可尝试 Papercraft、Arcade 或 Original。' \
    'The current Omarchy icon set did not generate a launcher icon. Try Papercraft, Arcade or Original.'
fi
if [ -n "$backup" ]; then
  say "原图标已备份到 $backup" "Previous icon backed up at $backup"
  backup=
fi
say "已生成 UU 远程 Linux 启动图标 $launcher" "Rendered the UU Remote Linux launcher icon at $launcher"
