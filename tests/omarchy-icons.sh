#!/bin/sh
# Exercise the release helper against a disposable Omarchy profile.
set -eu

repo=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
profile=$(mktemp -d)
trap 'rm -rf "$profile"' EXIT
icon=uu-remote-linux.svg
default_icon=$repo/packaging/common/desktop/$icon
templates=$repo/contrib/omarchy/icons
mkdir "$profile/bin"
cat > "$profile/bin/omarchy" <<'EOF'
#!/bin/sh
set -eu
[ "$*" = 'theme set icons' ] || exit 2
[ "$TEST_RENDER" != fail ] || exit 1
src=$HOME/.config/omarchy/icons/$TEST_SET/uu-remote-linux.svg
dst=$HOME/.local/state/omarchy/current/icons/uu-remote-linux.svg
link=$XDG_DATA_HOME/icons/hicolor/scalable/apps/uu-remote-linux.svg
[ -f "$src.tpl" ] && src=$src.tpl
[ -f "$src" ] || exit 0
mkdir -p "$(dirname "$dst")" "$(dirname "$link")"
cp "$src" "$dst"
[ -e "$link" ] || ln -sfn "$dst" "$link"
[ "$TEST_RENDER" != partial ]
EOF
chmod +x "$profile/bin/omarchy"

helper=$repo/contrib/omarchy/install-icons.sh
printf 'zh\n' > "$profile/language"
UU_LANG=en UU_CONFIG="$profile/config.json" LC_ALL=zh_CN.UTF-8 "$helper" --help | grep -Fq 'Usage:'
UU_LANG='' UU_CONFIG="$profile/config.json" LC_ALL=C "$helper" --help | grep -Fq '用法：'
UU_LANG=zh UU_CONFIG="$profile/missing/config.json" LC_ALL=C "$helper" --help | grep -Fq '用法：'
UU_LANG='' UU_CONFIG="$profile/missing/config.json" LC_ALL=zh_CN.UTF-8 "$helper" --help | grep -Fq '用法：'

new_profile() {
  user_dir=$profile/$1
  icon_sets=$user_dir/.config/omarchy/icons
  themed_icon=$user_dir/.local/state/omarchy/current/icons/$icon
  app_data=$user_dir/app-data
  app_icon=$app_data/icons/hicolor/scalable/apps/$icon
  backups=$user_dir/app-state/uu-remote-linux/icon-backups
  mkdir -p "$(dirname "$app_icon")"
}

setup_icons() {
  env HOME="$user_dir" XDG_DATA_HOME="$app_data" XDG_STATE_HOME="$user_dir/app-state" \
    PATH="$profile/bin:$PATH" TEST_SET="$1" TEST_RENDER="${2:-ok}" \
    "$helper"
}

new_profile 'fresh profile'
setup_icons papercraft
for set_name in papercraft arcade; do
  cmp "$templates/$set_name/$icon.tpl" "$icon_sets/$set_name/$icon.tpl"
done
cmp "$default_icon" "$icon_sets/original/$icon"
test "$(readlink "$app_icon")" = "$themed_icon"
test ! -d "$backups"
template_inode=$(stat -c %i "$icon_sets/arcade/$icon.tpl")
setup_icons arcade
test "$(stat -c %i "$icon_sets/arcade/$icon.tpl")" = "$template_inode"
cmp "$templates/arcade/$icon.tpl" "$app_icon"
setup_icons original
cmp "$default_icon" "$app_icon"

new_profile upgrade
cp "$default_icon" "$app_icon"
setup_icons papercraft
test "$(readlink "$app_icon")" = "$themed_icon"
set -- "$backups"/*/"$icon"
test "$#" -eq 1
cmp "$default_icon" "$1"
setup_icons papercraft
set -- "$backups"/*/"$icon"
test "$#" -eq 1

new_profile overrides
mkdir -p "$icon_sets/papercraft" "$icon_sets/arcade" "$icon_sets/original"
printf '<svg id="custom-static"/>\n' > "$icon_sets/papercraft/$icon"
printf '<svg id="custom-template"/>\n' > "$icon_sets/arcade/$icon.tpl"
ln -s "$user_dir/custom-original.tpl" "$icon_sets/original/$icon.tpl"
printf '<svg id="custom-launcher"/>\n' > "$app_icon"
setup_icons papercraft
grep -Fq custom-launcher "$app_icon"
grep -Fq custom-static "$icon_sets/papercraft/$icon"
test ! -e "$icon_sets/papercraft/$icon.tpl"
grep -Fq custom-template "$icon_sets/arcade/$icon.tpl"
test "$(readlink "$icon_sets/original/$icon.tpl")" = "$user_dir/custom-original.tpl"
test ! -e "$icon_sets/original/$icon"
ln -sfn "$user_dir/missing-custom-icon.svg" "$app_icon"
setup_icons papercraft
test "$(readlink "$app_icon")" = "$user_dir/missing-custom-icon.svg"

new_profile 'missing generated icon'
ln -s "$themed_icon" "$app_icon"
setup_icons papercraft
test "$(readlink "$app_icon")" = "$themed_icon"
cmp "$templates/papercraft/$icon.tpl" "$app_icon"

for render in fail partial no-icon; do
  new_profile "$render"
  cp "$default_icon" "$app_icon"
  selected=papercraft
  [ "$render" != no-icon ] || selected=unrelated
  if report=$(UU_LANG=zh setup_icons "$selected" "$render" 2>&1); then
    echo "Expected render failure in $render" >&2
    exit 1
  fi
  printf '%s\n' "$report" | grep -Fq '已恢复图标'
  test ! -L "$app_icon"
  cmp "$default_icon" "$app_icon"
  setup_icons arcade
  test "$(readlink "$app_icon")" = "$themed_icon"
done
