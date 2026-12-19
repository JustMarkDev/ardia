# shellcheck shell=bash
cargo_dirs() {
  local found dir seen=":"
  found=$(command -v cargo 2>/dev/null) || found=""
  if [[ $found == */* ]]; then
    printf '%s\n' "${found%/*}"
    seen=":${found%/*}:"
  fi
  for dir in "${CARGO_HOME:-$HOME/.cargo}/bin" "$HOME/.cargo/bin" "${HOMEBREW_PREFIX:-/opt/homebrew}/opt/rustup/bin" /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin; do
    [[ -x "$dir/cargo" && $seen != *":$dir:"* ]] || continue
    printf '%s\n' "$dir"
    seen="$seen$dir:"
  done
}

ardia_cargo_on_path() {
  local dir
  command -v cargo >/dev/null 2>&1 && return 0
  dir=$(cargo_dirs | head -n 1)
  [[ -z "$dir" ]] || export PATH="$dir:$PATH"
  return 0
}
