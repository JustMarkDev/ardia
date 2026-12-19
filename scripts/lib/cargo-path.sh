# shellcheck shell=bash
rust_tool_dirs() {
  local tool="${1:-cargo}" found dir seen=":"
  found=$(command -v "$tool" 2>/dev/null) || found=""
  if [[ $found == */* ]]; then
    printf '%s\n' "${found%/*}"
    seen=":${found%/*}:"
  fi
  for dir in "${CARGO_HOME:-$HOME/.cargo}/bin" "$HOME/.cargo/bin" "${HOMEBREW_PREFIX:-/opt/homebrew}/opt/rustup/bin" /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin; do
    [[ -x "$dir/$tool" && $seen != *":$dir:"* ]] || continue
    printf '%s\n' "$dir"
    seen="$seen$dir:"
  done
}

cargo_dirs() {
  rust_tool_dirs cargo
}

ardia_cargo_on_path() {
  local tool dir
  (($#)) || set -- cargo
  for tool in "$@"; do
    command -v "$tool" >/dev/null 2>&1 && continue
    dir=$(rust_tool_dirs "$tool") || dir=""
    dir=${dir%%$'\n'*}
    [[ -z "$dir" ]] || export PATH="$PATH:$dir"
  done
  return 0
}
