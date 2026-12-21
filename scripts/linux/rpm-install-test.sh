#!/usr/bin/env bash
set -euo pipefail
usage='usage: scripts/linux/rpm-install-test.sh [--cpu x64|arm64] <Ardia-<version>-linux-<cpu>.rpm> [--older <older .rpm>] [<image>...]

Signs the .rpm and an older build with a throwaway key the way the release
does (scripts/linux/rpm/sign-release.sh, on the host when it has gpg, rpmsign
and createrepo_c, as the Release workflow'"'"'s linux-rpm-sign job does, else in
ubuntu:24.04), then installs them
in fresh containers (docker or podman) with the distribution'"'"'s own package
manager, dnf on Fedora and AlmaLinux and zypper on openSUSE, and checks that:
rpm -K verifies both with that key and not with another; on a fresh system
with https://ardia.dev/rpm/ardia.repo (dnf config-manager) or
https://ardia.dev/rpm/ardia-zypper.repo (zypper addrepo) added, dnf install
and zypper install refuse a repomd.xml changed after signing and a package
signed by another key, then install this one with gpgcheck and repo_gpgcheck
on (dnf importing the key from gpgkey; zypper runs this last, with the key
already imported); zypper refuses the
.rpm until its key is imported (rpm --import https://ardia.dev/rpm/ardia.asc)
and then installs it without --allow-unsigned-rpm; installing it subscribes the
system to https://ardia.dev/rpm/stable/ (/etc/yum.repos.d/ardia.repo and
/etc/zypp/repos.d/ardia.repo, %config(noreplace), scripts/linux/rpm/ardia.repo
and ardia-zypper.repo), from which the older build
upgrades to this one with gpgcheck and repo_gpgcheck on (dnf upgrade, zypper
refresh and update), while a repomd.xml changed after signing and a package
signed by another key are refused; its dependencies resolve, every library
ardia, libardia_app.so and the plugin host need is found, the retired ardia-ui
is gone, ardia --version runs, chrome-sandbox is setuid root, the desktop
entries validate and run /usr/bin/ardia, the icon and the polkit policy are
there without the self-update action, ardia-update leaves updates to the
package manager (kind: managed), rpm --verify passes, the AppArmor profile is
written only where AppArmor reads the 4.0 ABI, an older build upgrades to this
one from its file (its own files go, one ardia stays), removing it leaves the
file system as it was before the install (the desktop and icon caches the
distribution regenerates aside) but for an edited ardia.repo, which rpm keeps
as ardia.repo.rpmsave.

The repository is served over HTTPS by a sidecar container
(scripts/linux/rpm/test-repo-server.py, in python:3.13-alpine) that answers for
ardia.dev, github.com and release-assets.githubusercontent.com on a private
container network, with a throwaway certificate authority the test container
trusts: it redirects as infra/site/nginx.conf and GitHub'"'"'s release downloads
do, so the packaged repository files are what is tested. Each image gets its own
network and server, and the images run side by side.

  --older RPM   the build to upgrade from; by default one is made from this
                .rpm with the version before it (X becomes X-nightly.1,
                X-nightly.N becomes X-nightly.N-1), a file only it carries and,
                as builds before the rename did, the browser at lib/ardia/chrome
                with the AppArmor profile attached there,
                with linux_formats.py rpm in a fedora container; only that
                made build is checked for its file before and after

The images default to fedora:43, almalinux:9 (the RHEL family, with curl-minimal
installed as it ships) and opensuse/tumbleweed; tumbleweed also gets
apparmor-parser and apparmor-abstractions first, so its run
covers the profile. dnf retries each download 5
times, zypper each repository refresh 5 times alternating the direct openSUSE
endpoint and mirrors, and each install 3 times, and each image pull is tried 3 times,
so one network flake does not fail the test. Images named in
ARDIA_PREFETCHED_IMAGES (space-separated, set by CI after it pulls them) are
not pulled again. It needs openssl on the host.'

rpm_file=""
older=""
images=()
cpu=""
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --cpu) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; cpu=$2; shift 2 ;;
    --older) [ $# -ge 2 ] || { echo "$usage" >&2; exit 64; }; older=$(realpath "$2"); shift 2 ;;
    -*) echo "$usage" >&2; exit 64 ;;
    *) if [ -z "$rpm_file" ]; then rpm_file=$(realpath "$1"); else images+=("$1"); fi; shift ;;
  esac
done
[ -n "$rpm_file" ] || { echo "$usage" >&2; exit 64; }
if [ -z "$cpu" ]; then
  case "$rpm_file" in *-linux-arm64.rpm) cpu=arm64 ;; *) cpu=x64 ;; esac
fi
case "$cpu" in x64|arm64) ;; *) echo "$usage" >&2; exit 64 ;; esac
[ -f "$rpm_file" ] || { echo "rpm-install-test.sh: no file at $rpm_file" >&2; exit 1; }
[ -z "$older" ] || [ -f "$older" ] || { echo "rpm-install-test.sh: no file at $older" >&2; exit 1; }
[ ${#images[@]} -gt 0 ] || images=(fedora:43 almalinux:9 opensuse/tumbleweed)
engine=$(command -v docker || command -v podman || true)
[ -n "$engine" ] || { echo "rpm-install-test.sh: docker or podman is required" >&2; exit 1; }
command -v openssl >/dev/null || { echo "rpm-install-test.sh: openssl is required" >&2; exit 1; }
here=$(cd "$(dirname "$0")" && pwd -P)
signer=ubuntu:24.04
server_image=python:3.13-alpine
tag="ardia-rpm-test-$$"

pull() {
  local attempt
  [[ " ${ARDIA_PREFETCHED_IMAGES:-} " != *" $1 "* ]] || return 0
  for attempt in 1 2 3; do
    if "$engine" pull -q "$1" >/dev/null; then return 0; fi
    echo "pull $1 failed (attempt $attempt of 3)"
    [ "$attempt" = 3 ] || sleep $((attempt * 10))
  done
  return 1
}

work=$(mktemp -d)
pids=()
signed_in_container=0
cleanup() {
  local index pid
  if [ "${#pids[@]}" -gt 0 ]; then
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
  fi
  for index in "${!images[@]}"; do
    "$engine" rm -f "$tag-server-$index" "$tag-check-$index" >/dev/null 2>&1 || true
    "$engine" network rm "$tag-$index" >/dev/null 2>&1 || true
  done
  if [ -n "${prepare_pid:-}" ]; then
    "$engine" rm -f "$tag-tools" >/dev/null 2>&1 || true
    "$engine" image rm "$tag-tools" >/dev/null 2>&1 || true
  fi
  [ "$signed_in_container" = 0 ] || "$engine" run --rm -v "$work:/work" "$signer" rm -rf /work/served >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
chmod 0755 "$work"

if [[ ${ARDIA_RPM_PREPARE_TOOLS:-} == 1 && ${#images[@]} == 1 ]]; then
  (
    pull "${images[0]}"
    "$engine" run --name "$tag-tools" -e ARDIA_DNF_CACHE_HIT -v "$ARDIA_RPM_CACHE_MOUNT" \
      -v "$here/install-test-deps.sh:/deps.sh:ro" "${images[0]}" bash /deps.sh rpm
    "$engine" commit --change 'ENV ARDIA_TOOLS_READY=1' "$tag-tools" "$tag-tools"
  ) &
  prepare_pid=$!
  pids+=("$prepare_pid")
fi

host_can_build_older=0
if command -v rpmbuild >/dev/null && command -v rpm >/dev/null && command -v rpm2cpio >/dev/null && command -v cpio >/dev/null && command -v python3 >/dev/null; then
  host_can_build_older=1
fi
host_can_sign=0
if command -v gpg >/dev/null && command -v gpgconf >/dev/null && command -v rpm >/dev/null && command -v rpmsign >/dev/null && command -v createrepo_c >/dev/null && command -v python3 >/dev/null && command -v sha256sum >/dev/null; then
  host_can_sign=1
fi

(
  mkdir -m 0755 "$work/tls"
  openssl req -x509 -newkey rsa:2048 -nodes -keyout "$work/tls/ca.key" -out "$work/tls/ca.pem" -days 2 -subj '/CN=Ardia rpm test CA' \
    -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign' >/dev/null 2>&1
  openssl req -newkey rsa:2048 -nodes -keyout "$work/tls/server.key" -out "$work/tls/server.csr" -subj '/CN=ardia.dev' >/dev/null 2>&1
  printf '%s\n' 'subjectAltName=DNS:ardia.dev,DNS:github.com,DNS:release-assets.githubusercontent.com,DNS:control.test' \
    'basicConstraints=CA:FALSE' 'extendedKeyUsage=serverAuth' > "$work/tls/server.ext"
  openssl x509 -req -in "$work/tls/server.csr" -CA "$work/tls/ca.pem" -CAkey "$work/tls/ca.key" -CAcreateserial \
    -out "$work/tls/server.pem" -days 2 -extfile "$work/tls/server.ext" >/dev/null 2>&1 || { echo "FAIL openssl could not make the test certificate"; exit 1; }
  chmod 0644 "$work/tls/"*
  pull "$server_image" || { echo "FAIL could not pull $server_image for the test repository"; exit 1; }
) >"$work/tls.log" 2>&1 &
tls_pid=$!
pids+=("$tls_pid")

generated_older=0
older_pid=""
if [ -z "$older" ]; then
  generated_older=1
  if [ "$host_can_build_older" = 1 ]; then
    build_older_on_host() {
      bash -euo pipefail -s -- "$rpm_file" "$work" "$here" "$cpu" <<'OLDER'
      rpm_file=$1 work=$2 here=$3 cpu=$4
      echo "== making the older build on host"
      version=$(rpm -qp --qf "%{VERSION}" "$rpm_file" 2>/dev/null)
      version=${version/\~/-}
      if [[ "$version" =~ ^([0-9]+\.[0-9]+\.[0-9]+)-nightly\.([0-9]+)$ ]]; then
        if ((BASH_REMATCH[2] > 0)); then older_version="${BASH_REMATCH[1]}-nightly.$((BASH_REMATCH[2] - 1))"; else echo "no version sorts before $version"; exit 1; fi
      else
        older_version="$version-nightly.1"
      fi
      mkdir -p "$work/tree"
      (cd "$work/tree" && rpm2cpio "$rpm_file" | cpio -idm --quiet)
      echo "$older_version" > "$work/tree/usr/lib/ardia/VERSION"
      echo older > "$work/tree/usr/lib/ardia/older-build-only"
      cp -p "$work/tree/usr/lib/ardia/ardia" "$work/tree/usr/lib/ardia/chrome"
      sed -i "s|^profile ardia /usr/lib/ardia/ardia |profile ardia /usr/lib/ardia/chrome |" "$work/tree/usr/share/ardia/apparmor/ardia"
      grep -q "^profile ardia /usr/lib/ardia/chrome " "$work/tree/usr/share/ardia/apparmor/ardia" || { echo "FAIL could not attach the older build's AppArmor profile to chrome"; exit 1; }
      python3 -I "$here/linux_formats.py" rpm --cpu "$cpu" --fast --tree "$work/tree" --version "$older_version" --destination "$work/older.rpm" >/dev/null
      chmod 0644 "$work/older.rpm"
      echo "older build $older_version"
OLDER
    }
    if [ "$host_can_sign" = 1 ]; then
      (
        rc=0
        build_older_on_host || rc=$?
        echo "$rc" >"$work/older.status.part"
        mv "$work/older.status.part" "$work/older.status"
        exit "$rc"
      ) >"$work/older.log" 2>&1 &
      older_pid=$!
      pids+=("$older_pid")
    else
      build_older_on_host || exit 1
    fi
  else
    builder=fedora:43
    pull "$builder" || { echo "FAIL could not pull $builder to make the older build"; exit 1; }
    echo "== making the older build in $builder"
    "$engine" run --rm -e cpu="$cpu" -v "$rpm_file:/pkg/new.rpm:ro" -v "$here:/scripts:ro" -v "$work:/out" "$builder" bash -c '
      set -euo pipefail
      echo "retries=5" >> /etc/dnf/dnf.conf
      dnf install -y -q rpm-build python3 cpio binutils >/tmp/older-deps.log 2>&1 || { tail -30 /tmp/older-deps.log; exit 1; }
      version=$(rpm -qp --qf "%{VERSION}" /pkg/new.rpm 2>/dev/null)
      version=${version/\~/-}
      if [[ "$version" =~ ^([0-9]+\.[0-9]+\.[0-9]+)-nightly\.([0-9]+)$ ]]; then
        if ((BASH_REMATCH[2] > 0)); then older="${BASH_REMATCH[1]}-nightly.$((BASH_REMATCH[2] - 1))"; else echo "no version sorts before $version"; exit 1; fi
      else
        older="$version-nightly.1"
      fi
      mkdir -p /tmp/tree && cd /tmp/tree
      rpm2cpio /pkg/new.rpm > /tmp/payload.cpio
      cpio -idm --quiet < /tmp/payload.cpio
      rm /tmp/payload.cpio
      echo "$older" > usr/lib/ardia/VERSION
      echo older > usr/lib/ardia/older-build-only
      cp -p usr/lib/ardia/ardia usr/lib/ardia/chrome
      sed -i "s|^profile ardia /usr/lib/ardia/ardia |profile ardia /usr/lib/ardia/chrome |" usr/share/ardia/apparmor/ardia
      grep -q "^profile ardia /usr/lib/ardia/chrome " usr/share/ardia/apparmor/ardia || { echo "could not attach the older build'"'"'s AppArmor profile to chrome"; exit 1; }
      python3 -I /scripts/linux_formats.py rpm --cpu "$cpu" --fast --tree /tmp/tree --version "$older" --destination /out/older.rpm >/dev/null
      chmod 0644 /out/older.rpm
      echo "older build $older"
    ' || { echo "FAIL could not make the older build"; exit 1; }
  fi
  older="$work/older.rpm"
fi

if [ "$host_can_sign" = 1 ]; then
  echo "== signing both builds and building the test repositories on host"
  sign_rc=0
  if [ -n "$older_pid" ]; then
    ARDIA_RPM_OLDER_STATUS="$work/older.status" "$here/rpm/test-repo-build.sh" "$rpm_file" "$older" "$work/served" || sign_rc=$?
    older_rc=0
    wait "$older_pid" || older_rc=$?
    cat "$work/older.log"
    [ "$older_rc" = 0 ] || { echo "FAIL could not make the older build"; exit 1; }
  else
    "$here/rpm/test-repo-build.sh" "$rpm_file" "$older" "$work/served" || sign_rc=$?
  fi
  if [ "$sign_rc" != 0 ] || ! chmod -R a+rX "$work/served"; then
    echo "FAIL could not sign the builds or build the test repositories"
    exit 1
  fi
else
  pull "$signer" || { echo "FAIL could not pull $signer to sign the builds"; exit 1; }
  echo "== signing both builds and building the test repositories in $signer"
  signed_in_container=1
  "$engine" run --rm -v "$rpm_file:/pkg/new.rpm:ro" -v "$older:/pkg/older.rpm:ro" -v "$here:/scripts:ro" -v "$work:/work" "$signer" bash -c '
    set -euo pipefail
    for try in 1 2 3; do
      { apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends rpm createrepo-c gnupg python3; } >/tmp/apt.log 2>&1 && break
      [ "$try" = 3 ] && { tail -30 /tmp/apt.log; exit 1; }
      sleep 10
    done
    /scripts/rpm/test-repo-build.sh /pkg/new.rpm /pkg/older.rpm /work/served
    chmod -R a+rX /work/served
  ' || { echo "FAIL could not sign the builds or build the test repositories"; exit 1; }
fi
served=$work/served
new_version=$(cat "$served/good/latest")
signed_new="$served/good/v$new_version/Ardia-$new_version-linux-$cpu.rpm"
signed_older=$(find "$served/older" -name "Ardia-*-linux-$cpu.rpm" | awk 'NR == 1')

tls_rc=0
wait "$tls_pid" || tls_rc=$?
if [ "$tls_rc" != 0 ]; then
  cat "$work/tls.log"
  exit "$tls_rc"
fi
if [ -n "${ARDIA_RPM_PREPARED_WAIT_FILE:-}" ]; then
  deadline=$((SECONDS + 600))
  until [ -f "$ARDIA_RPM_PREPARED_WAIT_FILE" ] || (( SECONDS >= deadline )); do sleep 0.2; done
  if [ -n "${ARDIA_RPM_PREPARED_LOG:-}" ] && [ -f "$ARDIA_RPM_PREPARED_LOG" ]; then
    cat "$ARDIA_RPM_PREPARED_LOG"
  fi
  if [ ! -f "$ARDIA_RPM_PREPARED_WAIT_FILE" ]; then
    echo "FAIL prepared container timed out"
    exit 1
  fi
  prep_rc=$(cat "$ARDIA_RPM_PREPARED_WAIT_FILE")
  [ "$prep_rc" = 0 ] || { echo "FAIL prepared container exited with status $prep_rc"; exit "$prep_rc"; }
fi
pids=()
if [ -n "${prepare_pid:-}" ]; then pids+=("$prepare_pid"); fi

check() {
  local index=$1 image=$2 network="$tag-$1"
  if ! pull "$image"; then
    echo "FAIL $image: could not pull it"
    return 1
  fi
  "$engine" network create "$network" >/dev/null || { echo "FAIL $image: could not make a container network"; return 1; }
  "$engine" run -d --name "$tag-server-$index" --network "$network" --network-alias ardia.dev --network-alias github.com \
    --network-alias release-assets.githubusercontent.com --network-alias control.test \
    -v "$served:/srv:ro" -v "$work/tls:/tls:ro" -v "$here/rpm/test-repo-server.py:/server.py:ro" \
    "$server_image" python3 -I /server.py --root /srv --cert /tls/server.pem --key /tls/server.key >/dev/null \
    || { echo "FAIL $image: could not start the test repository"; return 1; }
  local status=0 mounts=(-v "$here/install-test-deps.sh:/install-test-deps.sh:ro")
  if [ -n "${ARDIA_RPM_CACHE_MOUNT:-}" ]; then mounts+=(-v "$ARDIA_RPM_CACHE_MOUNT"); fi
  "$engine" run --rm --name "$tag-check-$index" --network "$network" -e GENERATED_OLDER="$generated_older" \
    "${mounts[@]}" \
    -v "$signed_new:/pkg/new.rpm:ro" -v "$signed_older:/pkg/older.rpm:ro" -v "$served/ardia.asc:/keys/ardia.asc:ro" \
    -v "$served/keys/foreign.asc:/keys/foreign.asc:ro" -v "$here/rpm/ardia.repo:/expected/ardia.repo:ro" \
    -v "$here/rpm/ardia-zypper.repo:/expected/ardia-zypper.repo:ro" \
    -v "$work/tls/ca.pem:/tls/ca.pem:ro" -v "$here/rpm/install-check.sh:/install-check.sh:ro" \
    "$image" bash /install-check.sh || status=$?
  if [ "$status" != 0 ]; then
    echo "-- test repository log"
    "$engine" logs "$tag-server-$index" 2>&1 | tail -40
    echo "FAIL $image"
  fi
  "$engine" rm -f "$tag-server-$index" >/dev/null 2>&1 || true
  "$engine" network rm "$network" >/dev/null 2>&1 || true
  return "$status"
}

if [ "${#images[@]}" = 1 ]; then
  echo "== ${images[0]}"
  if [ -n "${prepare_pid:-}" ]; then
    if wait "$prepare_pid"; then
      images[0]="$tag-tools"
      ARDIA_PREFETCHED_IMAGES="${ARDIA_PREFETCHED_IMAGES:-} $tag-tools"
    else
      echo "Preparing tools failed, installing in the test container"
    fi
    pids=()
  fi
  check 0 "${images[0]}"
  exit $?
fi

for index in "${!images[@]}"; do
  check "$index" "${images[$index]}" >"$work/check-$index.log" 2>&1 &
  pids+=($!)
done
status=0
for index in "${!images[@]}"; do
  wait "${pids[$index]}" || status=1
  echo "== ${images[$index]}"
  cat "$work/check-$index.log"
done
exit $status
