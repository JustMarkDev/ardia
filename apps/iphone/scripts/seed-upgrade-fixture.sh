#!/bin/bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: apps/iphone/scripts/seed-upgrade-fixture.sh seed --device <udid> --app <Ardia.app> --fixture <dir> --out <dir>
       apps/iphone/scripts/seed-upgrade-fixture.sh verify --device <udid> --out <dir>

Stages a synthetic Expo profile on a fresh simulator install.
Set SIMULATOR_DEVICE_SET_PATH for a custom simulator device set.
The app must be built with ARDIA_IDENTITY=fixture (bundle com.shivamhwp.ardiaupgrade).

seed    requires a fresh simulator container, installs --app without launching it, then copies
        <fixture>/data into the app's data container and <fixture>/group into its app group
        container, laid out the way the Expo app leaves them, for example
          data/Library/Application Support/SQLite/browser.db (and -wal, -journal)
          data/Library/Application Support/Sync/sync.json
          group/System/Inbox/<id>.json
        It records the hash, inode and mtime of every seeded file in <out>/seeded.manifest.
        Launch the app yourself afterwards.
verify  fails if any seeded data-container file changed its bytes, inode or mtime, and lists
        the seeded app group files the app rewrote (snapshot.json is expected to change).

Keychain items (sync key, saved passwords, ChatGPT) cannot be seeded on a simulator, so the
fixture exercises the missing-key paths: sync pairing is retired and Settings asks to reconnect.
EOF
}

readonly BUNDLE=com.shivamhwp.ardiaupgrade
readonly GROUP=group.com.shivamhwp.ardiaupgrade
readonly TAB=$'\t'

fail() {
  echo "error: $*" >&2
  exit 1
}

sim=(xcrun simctl)
if [[ -n ${SIMULATOR_DEVICE_SET_PATH:-} ]]; then sim+=(--set "$SIMULATOR_DEVICE_SET_PATH"); fi
mode=${1:-}
case $mode in
  seed | verify) shift ;;
  -h | --help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac

device="" app="" fixture="" out=""
while (($#)); do
  case $1 in
    --device) device=${2:?}; shift 2 ;;
    --app) app=${2:?}; shift 2 ;;
    --fixture) fixture=${2:?}; shift 2 ;;
    --out) out=${2:?}; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) fail "unknown argument $1" ;;
  esac
done
[[ -n $device && -n $out ]] || fail "--device and --out are required"
"${sim[@]}" list devices booted | grep -F "($device) (Booted)" >/dev/null || fail "$device is not a booted simulator"

data="" group=""
locate_containers() {
  data=$("${sim[@]}" get_app_container "$device" "$BUNDLE" data) || fail "no data container for $BUNDLE on $device"
  if [[ $mode == seed && -d $fixture/group ]] || { [[ $mode == verify ]] && grep -q "^group$TAB" "$out/seeded.manifest"; }; then
    group=$("${sim[@]}" get_app_container "$device" "$BUNDLE" "$GROUP") || fail "no app group container $GROUP on $device"
    [[ -d $group ]] || fail "no app group for $GROUP"
  fi
}

list_files() {
  local root=$1 label=$2
  [[ -d $root ]] || return 0
  (cd "$root" && find . -type f -print0 | sort -z | tr '\0' '\n' | sed "s|^|$label$TAB|")
}

describe() {
  local label file base
  while IFS=$'\t' read -r label file _; do
    base=$data
    [[ $label == group ]] && base=$group
    if [[ -f "$base/$file" ]]; then
      printf '%s\t%s\t%s\t%s\n' "$label" "$file" "$(shasum -a 256 "$base/$file" | cut -d' ' -f1)" "$(stat -f '%i %m' "$base/$file")"
    else
      printf '%s\t%s\tmissing\tmissing\n' "$label" "$file"
    fi
  done
}

if [[ $mode == verify ]]; then
  [[ -f $out/seeded.manifest ]] || fail "$out/seeded.manifest not found; run seed first"
  locate_containers
  describe <"$out/seeded.manifest" >"$out/verified.manifest"
  rewritten=$(diff "$out/seeded.manifest" "$out/verified.manifest" | sed -n "s/^> group$TAB\([^$TAB]*\)$TAB.*/\1/p" || true)
  [[ -z $rewritten ]] || printf 'app group files the app rewrote:\n%s\n' "$rewritten"
  if diff <(grep "^data$TAB" "$out/seeded.manifest") <(grep "^data$TAB" "$out/verified.manifest"); then
    echo "every seeded Expo data file kept its bytes, inode and mtime"
  else
    fail "seeded Expo data files changed"
  fi
  exit 0
fi

[[ -n $app && -n $fixture ]] || fail "seed needs --app and --fixture"
[[ -d $fixture/data || -d $fixture/group ]] || fail "$fixture has neither data/ nor group/"
[[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Info.plist") == "$BUNDLE" ]] || fail "$app is not a fixture build; build with ARDIA_IDENTITY=fixture"
[[ $(/usr/libexec/PlistBuddy -c 'Print :ArdiaIdentity' "$app/Info.plist") == fixture ]] || fail "$app does not declare ArdiaIdentity fixture"
mkdir -p "$out"
[[ ! -e $out/seeded.manifest ]] || fail "$out/seeded.manifest exists; pass a new --out"

if "${sim[@]}" get_app_container "$device" "$BUNDLE" data >/dev/null 2>&1; then
  fail "the fixture is already installed; use a fresh simulator"
fi
"${sim[@]}" install "$device" "$app"
locate_containers
[[ ! -e "$data/Library/Application Support/Core" ]] || fail "the fixture app opened its store before seeding"

if [[ -d $fixture/data ]]; then ditto "$fixture/data" "$data"; fi
if [[ -d $fixture/group ]]; then ditto "$fixture/group" "$group"; fi
{
  list_files "$fixture/data" data
  list_files "$fixture/group" group
} | describe >"$out/seeded.manifest"

echo "seeded $(wc -l <"$out/seeded.manifest" | tr -d ' ') files into $BUNDLE on $device"
echo "data:  $data"
echo "group: $group"
echo "Launch $BUNDLE and run verify after the import."
