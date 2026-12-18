#!/bin/bash
set -euo pipefail

dest="$HOME/.cache/gpui-film-tools"
mkdir -p "$dest/lib"

copy_dependencies() {
  local file=$1 dep
  local dependencies
  dependencies=$(otool -L "$file" | awk '/^[[:space:]]+\/opt\/homebrew\// {print $1}')
  while read -r dep; do
    [ -n "$dep" ] || continue
    [ ! -f "$dest/lib/${dep##*/}" ] || continue
    cp -pL "$dep" "$dest/lib/"
    copy_dependencies "$dep"
  done <<<"$dependencies"
}

for tool in ffmpeg ffprobe; do
  cp -pL "/opt/homebrew/bin/$tool" "$dest/lib/"
  copy_dependencies "$dest/lib/$tool"
  cat >"$dest/$tool" <<'LAUNCHER'
#!/bin/bash
dir="$HOME/.cache/gpui-film-tools/lib"
DYLD_LIBRARY_PATH="$dir" exec "$dir/${0##*/}" "$@"
LAUNCHER
  chmod +x "$dest/$tool"
  "$dest/$tool" -version >/dev/null
done
