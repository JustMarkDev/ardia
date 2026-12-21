#!/usr/bin/env bash
set -euo pipefail

if [[ $1 == unpack ]]; then
  rm -f "$RUNNER_TEMP/cargo-cache-restore/zstd"
fi

archive=target/cargo-cache.tar
native_tar="$(cygpath -u "${SYSTEMROOT:-C:/Windows}")/System32/tar.exe"
windows_tar() {
  if [[ ! -x $native_tar ]] || ! "$native_tar" "$@"; then
    tar "$@"
  fi
}

if [[ $1 == unpack && -f $archive.zst ]]; then
  archive+=.zst
fi

ready=""
if [[ $1 == unpack && -d .cargo-cache-restore/ready ]]; then
  ready=".cargo-cache-restore/ready"
elif [[ $1 == unpack && -n ${GITHUB_WORKSPACE:-} && -d $GITHUB_WORKSPACE/.cargo-cache-restore/ready ]]; then
  ready="$GITHUB_WORKSPACE/.cargo-cache-restore/ready"
fi

if [[ -n $ready ]]; then
  stage="$ready"
  trap 'rm -rf "$stage"; rmdir "$(dirname "$stage")" 2>/dev/null || true' EXIT
elif [[ $1 == unpack && ! -f $archive ]]; then
  if [[ -f target/fingerprints.tar ]]; then
    windows_tar -xf target/fingerprints.tar
    rm target/fingerprints.tar
  fi
  exit 0
elif [[ $1 == unpack ]]; then
  stage=$(mktemp -d ./.cargo-cache.XXXXXXXX)
  trap 'rm -rf "$stage"' EXIT
  if [[ $archive == *.zst ]]; then
    if [[ ! -x $native_tar ]] || ! "$native_tar" -xf "$archive" -C "$stage"; then
      zstd.exe -dq "$archive" -o "${archive%.zst}"
      windows_tar -xf "${archive%.zst}" -C "$stage"
      rm "${archive%.zst}"
    fi
  else
    windows_tar -xf "$archive" -C "$stage"
  fi
  rm "$archive"
  rmdir target 2>/dev/null || true
else
  stage=$(mktemp -d "$RUNNER_TEMP/cargo-cache.XXXXXXXX")
fi

while IFS= read -r path; do
  path=${path%$'\r'}
  case "$path" in
    "") continue ;;
    target) dest=target ;;
    \~/.cargo/registry/index|\~/.cargo/registry/cache|\~/.cargo/git/db)
      path=${path#\~/}
      dest="$HOME/$path" ;;
    *) echo "::error::Unsupported Windows Cargo cache path: $path"; exit 1 ;;
  esac
  if [[ $1 == pack ]]; then
    [[ -d $dest ]] || continue
    mkdir -p "$stage/$(dirname "$path")"
    mv "$dest" "$stage/$path"
  elif [[ -d $stage/$path ]]; then
    if [[ -d $dest ]] && ! rmdir "$dest" 2>/dev/null; then
      cp -a "$stage/$path/." "$dest/"
    else
      mkdir -p "$(dirname "$dest")"
      mv "$stage/$path" "$dest"
    fi
  fi
done <<< "$CACHE_PATHS"

if [[ $1 == pack ]]; then
  mkdir -p target
  if [[ ${WINDOWS_CACHE_ZSTD:-true} == true ]] && command -v zstd.exe >/dev/null; then
    if [[ ! -x $native_tar ]] || ! ("$native_tar" --format=pax -cf - -C "$stage" . | zstd.exe -T0 -3 --long=27 -q > "$archive.zst"); then
      tar --format=pax -cf - -C "$stage" . | zstd.exe -T0 -3 --long=27 -q > "$archive.zst"
    fi
  else
    windows_tar --format=pax -cf "$archive" -C "$stage" .
  fi
fi
