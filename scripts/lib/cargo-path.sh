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

ardia_rustc_version() {
  local version
  if ! command -v rustc >/dev/null 2>&1; then
    echo "error: rustc isn't on PATH, in \$CARGO_HOME/bin, ~/.cargo/bin or Homebrew's rustup; install Rust with rustup (https://rustup.rs)" >&2
    return 1
  fi
  version=$(rustc --version) || { echo "error: rustc --version failed" >&2; return 1; }
  [[ -n "$version" ]] || { echo "error: rustc --version printed nothing" >&2; return 1; }
  printf '%s\n' "$version"
}

ardia_use_rustup_toolchain() {
  local cargo_bin
  cargo_bin=$(cd "${1:-.}" && rustup which cargo) || { echo "error: rustup couldn't name the cargo of the toolchain pinned for ${1:-$PWD}" >&2; return 1; }
  if command -v cygpath >/dev/null 2>&1; then
    case "$cargo_bin" in
      [A-Za-z]:*) cargo_bin=$(cygpath -u "$cargo_bin") ;;
    esac
  fi
  if [[ $cargo_bin != */* || ! -x $cargo_bin ]]; then
    echo "error: rustup which cargo gave '$cargo_bin', not an executable" >&2
    return 1
  fi
  export PATH="${cargo_bin%/*}:$PATH"
}
