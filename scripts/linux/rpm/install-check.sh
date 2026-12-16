#!/usr/bin/env bash
set -euo pipefail
fail() { echo "FAIL $*"; exit 1; }
refused_because_of_signing() { grep -Eiq 'signature|gpg|pgp|public key' "$1"; }
installed() { rpm -q --qf '%{VERSION}' ardia 2>/dev/null || true; }
absent() { ! rpm -q ardia >/dev/null 2>&1; }
new=$(rpm -qp --qf '%{VERSION}' /pkg/new.rpm 2>/dev/null)
older=$(rpm -qp --qf '%{VERSION}' /pkg/older.rpm 2>/dev/null)
repo_files=(/etc/yum.repos.d/ardia.repo /etc/zypp/repos.d/ardia.repo)
declare -A packaged=([/etc/yum.repos.d/ardia.repo]=ardia.repo [/etc/zypp/repos.d/ardia.repo]=ardia-zypper.repo)
same_repo_files() {
  local path
  for path in "${repo_files[@]}"; do
    cmp -s "$path" "/expected/${packaged[$path]}" || fail "$path is not scripts/linux/rpm/${packaged[$path]}"
  done
}

if command -v zypper >/dev/null; then
  family=zypper
  cp /tls/ca.pem /etc/pki/trust/anchors/ardia-rpm-test.pem
  update-ca-certificates >/dev/null 2>&1 || fail "update-ca-certificates"
  if [ -f /etc/zypp/zypp.conf ]; then
    sed -i '/download\.max_concurrent_connections/d' /etc/zypp/zypp.conf
    if grep -q '^\[main\]' /etc/zypp/zypp.conf; then
      sed -i '/^\[main\]/a download.max_concurrent_connections = 10' /etc/zypp/zypp.conf
    else
      printf '\n[main]\ndownload.max_concurrent_connections = 10\n' >> /etc/zypp/zypp.conf
    fi
  fi
  use_opensuse_cdn() {
    sed -i -E 's|https?://download\.opensuse\.org/|https://downloadcontent.opensuse.org/|g' /etc/zypp/repos.d/*.repo
  }
  install() {
    local try
    for try in 1 2 3; do
      if [ "$try" = 2 ]; then
        use_opensuse_cdn
        zypper -q -n --gpg-auto-import-keys refresh --force >/tmp/zypper-install.log 2>&1 || true
      fi
      if zypper -q -n install "$@" >/tmp/zypper-install.log 2>&1; then
        return 0
      fi
      [ "$try" = 3 ] || sleep 10
    done
    tail -30 /tmp/zypper-install.log
    return 1
  }
  install_file() { zypper -q -n install "$@"; }
  install_from_repository() { zypper -n refresh -f ardia || true; zypper -n install ardia; }
  remove() { zypper -q -n remove "$@"; }
  upgrade() { zypper -n refresh -f ardia || true; zypper -n update ardia; }
  refreshed() {
    local try
    for try in 1 2 3 4 5; do
      [ "$try" != 2 ] || use_opensuse_cdn
      zypper -q -n --gpg-auto-import-keys refresh --force >/tmp/zypper-refresh.log 2>&1 && return 0
      [ "$try" = 5 ] || sleep 10
    done
    tail -30 /tmp/zypper-refresh.log
    return 1
  }
  refreshed || fail "zypper could not refresh its repositories in 5 tries"
  install findutils diffutils desktop-file-utils which apparmor-parser apparmor-abstractions || fail "zypper could not install base test tools"
  add_repo_file() { zypper -q -n addrepo "$1"; }
  drop_repo_file() { zypper -q -n removerepo ardia >/dev/null 2>&1 || true; rm -f /etc/zypp/repos.d/ardia.repo.rpmnew /etc/zypp/repos.d/ardia.repo.rpmsave; }
  pruned=(-o -path /etc/zypp)
  served_repo_file=https://ardia.dev/rpm/ardia-zypper.repo
else
  family=dnf
  cp /tls/ca.pem /etc/pki/ca-trust/source/anchors/ardia-rpm-test.pem
  update-ca-trust || fail "update-ca-trust"
  printf '%s\n' "retries=5" "max_parallel_downloads=10" "fastestmirror=True" >> /etc/dnf/dnf.conf
  install() { dnf install -y -q "$@"; }
  install_file() { dnf install -y -q "$@"; }
  install_from_repository() { dnf -y --refresh --disablerepo='*' --enablerepo=ardia install ardia; }
  remove() { dnf remove -y -q "$@"; }
  upgrade() { dnf -y --refresh --disablerepo='*' --enablerepo=ardia upgrade ardia; }
  if command -v dnf5 >/dev/null; then
    install findutils diffutils desktop-file-utils which dnf5-plugins >/dev/null 2>&1
    add_repo_file() { dnf -q config-manager addrepo --from-repofile="$1"; }
  else
    echo "deltarpm=False" >> /etc/dnf/dnf.conf
    install findutils diffutils desktop-file-utils which dnf-plugins-core >/dev/null 2>&1
    add_repo_file() { dnf -q config-manager --add-repo "$1"; }
  fi
  drop_repo_file() { rm -f /etc/yum.repos.d/ardia.repo /etc/yum.repos.d/ardia.repo.rpmnew /etc/yum.repos.d/ardia.repo.rpmsave; }
  pruned=()
  served_repo_file=https://ardia.dev/rpm/ardia.repo
fi
scenario() {
  curl -fsS --retry 10 --retry-connrefused --retry-delay 1 "https://control.test/scenario/$1" >/dev/null \
    || fail "the test repository would not switch to $1"
}
snapshot() {
  find / -xdev \( -path /proc -o -path /sys -o -path /dev -o -path /run -o -path /tmp -o -path /var/tmp -o -path /var/log \
    -o -path /var/cache -o -path /var/lib/rpm -o -path /usr/lib/sysimage/rpm -o -path /var/lib/dnf -o -path /usr/lib/sysimage/libdnf5 \
    -o -path /var/lib/zypp "${pruned[@]}" -o -path /root -o -name mimeinfo.cache -o -name icon-theme.cache \) -prune \
    -o -print | sort
}
scenario good
cmp -s <(curl -fsS https://ardia.dev/rpm/ardia.asc) /keys/ardia.asc || fail "https://ardia.dev/rpm/ardia.asc is not the test key"

for package in /pkg/new.rpm /pkg/older.rpm; do
  rm -rf /tmp/keys /tmp/foreign-keys
  rpm --dbpath /tmp/keys --initdb && rpm --dbpath /tmp/keys --import /keys/ardia.asc
  LC_ALL=C rpm --dbpath /tmp/keys -K "$package" >/tmp/checksig.log 2>&1 || { cat /tmp/checksig.log; fail "rpm -K $package with the signing key"; }
  grep -q 'signatures OK' /tmp/checksig.log || { cat /tmp/checksig.log; fail "$package is not signed"; }
  rpm --dbpath /tmp/foreign-keys --initdb && rpm --dbpath /tmp/foreign-keys --import /keys/foreign.asc
  ! LC_ALL=C rpm --dbpath /tmp/foreign-keys -K "$package" >/tmp/checksig.log 2>&1 || { cat /tmp/checksig.log; fail "rpm -K $package passes with another key"; }
done
rm -rf /tmp/keys /tmp/foreign-keys
echo "ok   rpm -K: signed with the signing key, and another key doesn't verify it"

mapfile -t requires < <(rpm -qp --requires /pkg/new.rpm 2>/dev/null | grep -Ev "^(rpmlib|config)\(" | sort -u)
mapfile -t recommends < <(rpm -qp --recommends /pkg/new.rpm 2>/dev/null | grep -Ev "^(rpmlib|config)\(" | sort -u)
if [ "$family" = zypper ]; then
  for i in "${!requires[@]}"; do
    [[ ${requires[$i]} =~ ^\(([^\ ]+)\ or\  ]] && requires[$i]=${BASH_REMATCH[1]}
  done
  for i in "${!recommends[@]}"; do
    [[ ${recommends[$i]} =~ ^\(([^\ ]+)\ or\  ]] && recommends[$i]=${BASH_REMATCH[1]}
  done
fi
install "${requires[@]}" >/tmp/deps.log 2>&1 || { cat /tmp/deps.log; fail "the dependencies do not resolve on $family"; }
if [ ${#recommends[@]} -gt 0 ] && ! install "${recommends[@]}" >/tmp/deps.log 2>&1; then
  for rec in "${recommends[@]}"; do
    if ! install "$rec" >/tmp/deps.log 2>&1; then
      if [ "$family" = dnf ] && [ "$(uname -m)" = aarch64 ] && [ "$rec" = "(libvulkan_lvp or mesa-vulkan-drivers)" ]; then
        echo "note $rec is unavailable on this aarch64 distro; continuing without optional Vulkan ICD"
        continue
      fi
      cat /tmp/deps.log
      fail "the recommended dependency $rec does not resolve on $family"
    fi
  done
fi
echo "ok   dependencies resolve ($family)"

install_from_added_repository() {
  add_repo_file "$served_repo_file" >/tmp/addrepo.log 2>&1 || { cat /tmp/addrepo.log; fail "adding $served_repo_file to $family"; }
  scenario tampered
  install_from_repository >/tmp/fresh-tampered.log 2>&1 || true
  absent || { cat /tmp/fresh-tampered.log; fail "$family installed ardia from a repository whose repomd.xml doesn't match its signature"; }
  refused_because_of_signing /tmp/fresh-tampered.log || { cat /tmp/fresh-tampered.log; fail "$family didn't install from the tampered repository, but not over its signature"; }
  scenario foreign
  install_from_repository >/tmp/fresh-foreign.log 2>&1 || true
  absent || { cat /tmp/fresh-foreign.log; fail "$family installed a package signed by another key"; }
  refused_because_of_signing /tmp/fresh-foreign.log || { cat /tmp/fresh-foreign.log; fail "$family didn't install the package signed by another key, but not over its signature"; }
  scenario good
  install_from_repository >/tmp/from-repo.log 2>&1 || { cat /tmp/from-repo.log; fail "installing ardia from the repository added from $served_repo_file"; }
  [ "$(installed)" = "$new" ] || fail "the repository installed ardia $(installed), not $new"
  if [ "$family" = dnf ]; then
    test ! -e /etc/yum.repos.d/ardia.repo.rpmnew || fail "the served ardia.repo differs from the packaged one, so rpm wrote ardia.repo.rpmnew"
  fi
  remove ardia >/tmp/remove.log 2>&1 || { cat /tmp/remove.log; fail "removing ardia installed from the repository"; }
  drop_repo_file
  echo "ok   adding $served_repo_file to $family installs $new from the repository, after refusing a tampered repomd.xml and a package signed by another key$1"
}
if [ "$family" = dnf ]; then
  install_from_added_repository ", importing the key from gpgkey on a fresh system"
fi
snapshot >/tmp/before
yum_folder_before=0
[ ! -d /etc/yum.repos.d ] || yum_folder_before=1

if [ "$family" = zypper ]; then
  if install_file /pkg/older.rpm >/tmp/untrusted.log 2>&1; then
    cat /tmp/untrusted.log
    fail "zypper installed the .rpm before its key was imported"
  fi
  refused_because_of_signing /tmp/untrusted.log || { cat /tmp/untrusted.log; fail "zypper refused the .rpm, but not over its signature"; }
  rpm --import https://ardia.dev/rpm/ardia.asc || fail "rpm --import https://ardia.dev/rpm/ardia.asc"
  echo "ok   zypper refuses the .rpm until rpm --import https://ardia.dev/rpm/ardia.asc, then installs it without --allow-unsigned-rpm"
fi
install_file /pkg/older.rpm >/tmp/older.log 2>&1 || { cat /tmp/older.log; fail "the signed older build does not install"; }
older_conffiles=$(rpm -qc ardia)
older_had_repo=0
if grep -qx /etc/yum.repos.d/ardia.repo <<<"$older_conffiles"; then
  older_had_repo=1
  same_repo_files
  echo "ok   installing the .rpm subscribes $family to https://ardia.dev/rpm/stable/"
else
  add_repo_file "$served_repo_file" >/tmp/addrepo-older.log 2>&1 || { cat /tmp/addrepo-older.log; fail "adding $served_repo_file for the older build"; }
  echo "note the older build carries no repository file; added $served_repo_file to test the repository upgrade"
fi
scenario tampered
upgrade >/tmp/tampered.log 2>&1 || true
[ "$(installed)" = "$older" ] || { cat /tmp/tampered.log; fail "$family upgraded from a repository whose repomd.xml doesn't match its signature"; }
refused_because_of_signing /tmp/tampered.log || { cat /tmp/tampered.log; fail "$family skipped the tampered repository, but not over its signature"; }
echo "ok   $family refuses a repomd.xml that doesn't match repomd.xml.asc"
scenario foreign
upgrade >/tmp/foreign.log 2>&1 || true
[ "$(installed)" = "$older" ] || { cat /tmp/foreign.log; fail "$family upgraded to a package signed by another key"; }
refused_because_of_signing /tmp/foreign.log || { cat /tmp/foreign.log; fail "$family didn't upgrade to the package signed by another key, but not over its signature"; }
echo "ok   $family refuses a package signed by another key"
scenario good
upgrade >/tmp/upgrade.log 2>&1 || { cat /tmp/upgrade.log; fail "$family could not upgrade from the repository"; }
[ "$(installed)" = "$new" ] || { cat /tmp/upgrade.log; fail "the repository upgrade left ardia at $(installed), not $new"; }
echo "ok   $older upgrades to $new from the repository (gpgcheck and repo_gpgcheck on, metadata and package behind redirects)"
remove ardia >/tmp/remove.log 2>&1 || { cat /tmp/remove.log; fail "removing ardia after the repository upgrade"; }
[ "$older_had_repo" = 1 ] || drop_repo_file

install_file /pkg/older.rpm >/tmp/older.log 2>&1 || { cat /tmp/older.log; fail "the older build does not install"; }
[ "$GENERATED_OLDER" = 0 ] || test -f /usr/lib/ardia/older-build-only || fail "the older build lacks its own file"
[ "$GENERATED_OLDER" = 0 ] || [ "$(head -c 4 /usr/lib/ardia/chrome | tail -c 3)" = ELF ] || fail "the older build does not run its browser from lib/ardia/chrome"
if [ "$GENERATED_OLDER" = 1 ] && [ -e /etc/apparmor.d/abi/4.0 ]; then
  grep -q "^profile ardia /usr/lib/ardia/chrome " /etc/apparmor.d/ardia || fail "the older build's AppArmor profile is not attached to /usr/lib/ardia/chrome"
fi
install_file /pkg/new.rpm >/tmp/install.log 2>&1 || { cat /tmp/install.log; fail "the upgrade from $older does not install"; }
expected=$(rpm -qp --qf "%{NAME}-%{VERSION}-%{RELEASE}.%{ARCH}" /pkg/new.rpm 2>/dev/null)
[ "$(rpm -q ardia)" = "$expected" ] || fail "rpm -q ardia says $(rpm -q ardia | tr "\n" " "), not $expected"
[ "$GENERATED_OLDER" = 0 ] || test ! -e /usr/lib/ardia/older-build-only || fail "the upgrade left the older build's own file"
[ "$(head -c 2 /usr/lib/ardia/chrome)" = "#!" ] || fail "the upgrade left a browser binary at /usr/lib/ardia/chrome instead of the relaunch script"
echo "ok   $older upgrades to $expected"
rpm --verify ardia >/tmp/verify.log 2>&1 || { cat /tmp/verify.log; fail "rpm --verify ardia"; }
echo "ok   rpm --verify"
[ "$(rpm -qc ardia | sort | tr '\n' ' ')" = "${repo_files[*]} " ] || fail "rpm -qc ardia lists $(rpm -qc ardia | tr '\n' ' '), not the two repository files"
same_repo_files
echo "ok   /etc/yum.repos.d/ardia.repo and /etc/zypp/repos.d/ardia.repo are %config(noreplace)"
test -f /usr/lib/ardia/libardia_app.so || fail "no libardia_app.so"
test ! -e /usr/lib/ardia/ardia-ui || fail "retired ardia-ui folder is present"
check_bins=(/usr/lib/ardia/ardia /usr/lib/ardia/chrome_crashpad_handler /usr/lib/ardia/libardia_app.so)
linked=$(LD_LIBRARY_PATH=/usr/lib/ardia ldd "${check_bins[@]}" 2>&1) || fail "ldd could not inspect ${check_bins[*]}: $linked"
missing=$(grep "not found" <<<"$linked" || true)
[ -z "$missing" ] || fail "unresolved libraries: $missing"
echo "ok   libraries resolve"
[ "$(stat -c "%a %U" /usr/lib/ardia/chrome-sandbox)" = "4755 root" ] || fail "chrome-sandbox is not setuid root"
echo "ok   chrome-sandbox is setuid root"
version=$(/usr/bin/ardia --version) || fail "ardia --version exited $?"
echo "ok   $version"
[ "$(/usr/lib/ardia/chrome --version)" = "$version" ] || fail "/usr/lib/ardia/chrome, the path a browser from before the rename relaunches, does not run ardia"
echo "ok   /usr/lib/ardia/chrome still runs ardia"
for class in ardia-little ardia-settings ardia-import; do
  grep -q "^StartupWMClass=$class$" "/usr/share/applications/$class.desktop" || fail "no $class.desktop for the $class windows"
  grep -q "^NoDisplay=true$" "/usr/share/applications/$class.desktop" || fail "$class.desktop is not hidden"
  grep -q "^Icon=ardia$" "/usr/share/applications/$class.desktop" || fail "$class.desktop has no ardia icon"
done
for entry in /usr/share/applications/ardia*.desktop; do
  desktop-file-validate "$entry" || fail "$entry does not validate"
  grep -q "^Exec=/usr/bin/ardia\( \|$\)" "$entry" || fail "$entry does not run /usr/bin/ardia"
done
test -f /usr/share/icons/hicolor/256x256/apps/ardia.png || fail "no icon"
grep -q dev.ardia.linux.reauthenticate /usr/share/polkit-1/actions/dev.ardia.linux.policy || fail "no polkit policy"
! grep -q dev.ardia.linux.update /usr/share/polkit-1/actions/dev.ardia.linux.policy || fail "the polkit policy offers the self-update action"
echo "ok   desktop entries, icon and polkit policy without the update action"
command -v curl >/dev/null || fail "no curl, which the bundled CLI installer needs"
kind=$(/usr/lib/ardia/ardia-update kind) || fail "ardia-update kind exited $?"
[ "$kind" = managed ] || fail "ardia-update kind says $kind, not managed"
echo "ok   updates are left to $family (ardia-update kind: managed)"
grep -qx rpm /usr/lib/ardia/package-manager || fail "the app is not told rpm installed Ardia: $(cat /usr/lib/ardia/package-manager 2>&1)"
echo "ok   the update dialog is told rpm installed it"
if [ -e /etc/apparmor.d/abi/4.0 ]; then
  grep -q "profile ardia /usr/lib/ardia/ardia " /etc/apparmor.d/ardia || fail "no AppArmor profile for /usr/lib/ardia/ardia"
  echo "ok   AppArmor profile installed"
else
  test ! -e /etc/apparmor.d/ardia || fail "an AppArmor profile without the 4.0 ABI"
  echo "ok   no AppArmor profile without the 4.0 ABI"
fi
sed -i 's/^name=Ardia$/name=Ardia, edited/' /etc/yum.repos.d/ardia.repo
remove ardia >/tmp/remove.log 2>&1 || { cat /tmp/remove.log; fail "removing ardia"; }
grep -qx 'name=Ardia, edited' /etc/yum.repos.d/ardia.repo.rpmsave 2>/dev/null || fail "removing ardia didn't keep the edited ardia.repo as ardia.repo.rpmsave"
rm /etc/yum.repos.d/ardia.repo.rpmsave
[ "$yum_folder_before" = 1 ] || rmdir /etc/yum.repos.d
for path in "${repo_files[@]}"; do
  test ! -e "$path" || fail "removing ardia left $path"
done
snapshot >/tmp/after
diff -u /tmp/before /tmp/after || fail "removing ardia changed the files above"
echo "ok   removal leaves nothing behind but an edited repository file, kept as .rpmsave"

if [ "$family" = zypper ]; then
  install_from_added_repository ""
fi
