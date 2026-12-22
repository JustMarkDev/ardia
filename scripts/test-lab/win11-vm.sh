#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: win11-vm.sh <command> [args]   (runs on an Apple Silicon Mac with qemu, swtpm and hdiutil)
  create ISO         prepare, then boot an unattended Windows 11 ARM64 install from the official ISO you downloaded
  prepare [ISO]      make the disk, UEFI vars, TPM state, and the unattend disc (autounattend.xml, lab-firstlogon.ps1, the
                     ssh public key ARDIA_LAB_WIN_KEY, an optional ARDIA_SETUP=<Ardia arm64 setup.exe>); fetches virtio-win.iso
  render             print the autounattend.xml prepare would write (for review and tests)
  selftest           boot the VM's UEFI firmware with TPM, virtio-net and the discs but no Windows ISO for a few seconds,
                     take a screendump and quit: proves qemu, HVF, swtpm, edk2 and the discs before any ISO exists
  run                boot (or resume installing) headless, ssh forwarded to 127.0.0.1:2222; no VNC unless
                     ARDIA_LAB_WIN_VNC=1, which serves it on the unix socket <vm dir>/vnc.sock (the dir is 0700)
  ssh [cmd...]       ssh into the guest as the lab user with the lab key
  shot NAME          QMP screendump to <vm dir>/shots/NAME.png
  status             print one JSON line
  stop               quit qemu and swtpm
  Files live in ARDIA_LAB_WIN_DIR (default ~/test-lab/windows/<vm>, vm = ARDIA_LAB_WIN_VM or ardia-win11).
  virtio-win.iso is the pinned Fedora build ARDIA_LAB_VIRTIO_VERSION (default 0.1.302), checked against its SHA-256.
  Windows Setup accepts the license terms on your behalf as the licensee running this unattended install. The ISO
  comes from https://www.microsoft.com/software-download/windows11arm64, downloaded by hand: never script around it."

vm="${ARDIA_LAB_WIN_VM:-ardia-win11}"
win_root="${ARDIA_LAB_WIN_ROOT:-$lab_root/windows}"
dir="${ARDIA_LAB_WIN_DIR:-$win_root/$vm}"
key="${ARDIA_LAB_WIN_KEY:-$HOME/.ssh/vm_ed25519}"
user="${ARDIA_LAB_WIN_USER:-ardia}"
ssh_port="${ARDIA_LAB_WIN_SSH_PORT:-2222}"
vnc="${ARDIA_LAB_WIN_VNC:-0}"
disk_gb="${ARDIA_LAB_WIN_DISK_GB:-80}"
memory_mb="${ARDIA_LAB_WIN_MEMORY_MB:-8192}"
cpus="${ARDIA_LAB_WIN_CPUS:-4}"
edition="${ARDIA_LAB_WIN_EDITION:-Windows 11 Pro}"
product_key="${ARDIA_LAB_WIN_PRODUCT_KEY:-VK7JG-NPHTM-C97JM-9MPGT-3V66T}"
virtio_version="${ARDIA_LAB_VIRTIO_VERSION:-0.1.302}"
virtio_sha256="${ARDIA_LAB_VIRTIO_SHA256:-303f7ae40dad495d6ae474fdc571df58958a4dbc5c37a522d80f9a203867949d}"
virtio_url="https://fedorapeople.org/groups/virt/virtio-win/direct-downloads/archive-virtio/virtio-win-$virtio_version-1/virtio-win-$virtio_version.iso"
virtio_iso="$win_root/virtio-win.iso"
vnc_sock="$dir/vnc.sock"
qmp_sock="$dir/qmp.sock"
tpm_sock="$dir/tpm/swtpm.sock"

qemu_share() {
  local prefix
  prefix="$(brew --prefix qemu 2>/dev/null || true)"
  for candidate in "$prefix/share/qemu" /opt/homebrew/share/qemu /usr/local/share/qemu; do
    [ -f "$candidate/edk2-aarch64-code.fd" ] && { echo "$candidate"; return 0; }
  done
  return 1
}

driver_paths() {
  local n=0 letter
  for letter in D E F G H I J K; do
    n=$((n + 1))
    printf '        <PathAndCredentials wcm:action="add" wcm:keyValue="%s"><Path>%s:\\NetKVM\\w11\\ARM64</Path></PathAndCredentials>\n' "$n" "$letter"
  done
}

xml_escape() { python3 -I -c 'import sys, xml.sax.saxutils as s; print(s.escape(sys.argv[1], {"\"": "&quot;"}))' "$1"; }

render() {
  local password="$1" tpm_bypass="$2"
  python3 -I - "$test_lab_dir/win11/autounattend.xml.in" \
    "$(driver_paths)" "$tpm_bypass" "$(xml_escape "$edition")" "$(xml_escape "$product_key")" "$(xml_escape "$user")" "$(xml_escape "$password")" "ARDIA-LAB" <<'PY'
import sys
template, drivers, tpm, edition, key, user, password, name = sys.argv[1:9]
text = open(template).read()
for token, value in {"@DRIVER_PATHS@": drivers.rstrip("\n"), "@BYPASS_TPM@": tpm, "@EDITION@": edition, "@PRODUCT_KEY@": key, "@USER@": user, "@PASSWORD@": password, "@COMPUTER_NAME@": name}.items():
    text = text.replace(token, value)
leftover = [t for t in ["@DRIVER_PATHS@", "@BYPASS_TPM@", "@EDITION@", "@PRODUCT_KEY@", "@USER@", "@PASSWORD@", "@COMPUTER_NAME@"] if t in text]
if leftover:
    sys.exit(f"unfilled placeholders: {leftover}")
sys.stdout.write(text)
PY
}

qmp() {
  python3 -I - "$qmp_sock" "$@" <<'PY'
import json, socket, sys
path, commands = sys.argv[1], sys.argv[2:]
s = socket.socket(socket.AF_UNIX)
s.settimeout(20)
s.connect(path)
f = s.makefile("rw")
f.readline()
f.write(json.dumps({"execute": "qmp_capabilities"}) + "\n"); f.flush(); f.readline()
for command in commands:
    f.write(command + "\n"); f.flush()
    while True:
        line = json.loads(f.readline())
        if "return" in line or "error" in line:
            print(json.dumps(line)); break
PY
}

owned_pid() {
  local file="$1" needle="$2" pid line
  [ -f "$file" ] || return 1
  pid="$(tr -dc 0-9 <"$file")"
  [ -n "$pid" ] || return 1
  line="$(ps -p "$pid" -o user=,command= 2>/dev/null)" || return 1
  [ "${line%% *}" = "$(id -un)" ] || return 1
  case "$line" in *"$needle"*) echo "$pid" ;; *) return 1 ;; esac
}

qemu_pid() { owned_pid "$dir/qemu.pid" "qemu-system-aarch64 -name $vm "; }
tpm_pid() { owned_pid "$dir/tpm/swtpm.pid" "swtpm socket --tpm2 --tpmstate dir=$dir/tpm"; }
running() { qemu_pid >/dev/null; }

verify_virtio() {
  [ "$(shasum -a 256 "$1" | awk '{print $1}')" = "$virtio_sha256" ]
}

fetch_virtio() {
  if [ -f "$virtio_iso" ]; then
    verify_virtio "$virtio_iso" || die "$virtio_iso isn't virtio-win $virtio_version (SHA-256 mismatch); move it away and rerun"
    return 0
  fi
  note "downloading virtio-win $virtio_version"
  local part="$virtio_iso.part.$$"
  curl -fsSL --retry 3 -o "$part" "$virtio_url" || { rm -f "$part"; die "couldn't download $virtio_url"; }
  verify_virtio "$part" || { rm -f "$part"; die "the downloaded virtio-win.iso doesn't match the pinned SHA-256 $virtio_sha256"; }
  mv "$part" "$virtio_iso"
}

start_tpm() {
  command -v swtpm >/dev/null || die "swtpm isn't installed (brew install swtpm)"
  mkdir -p "$dir/tpm"
  if [ ! -S "$tpm_sock" ] || ! tpm_pid >/dev/null; then
    rm -f "$tpm_sock"
    swtpm socket --tpm2 --tpmstate dir="$dir/tpm" --ctrl "type=unixio,path=$tpm_sock" --pid "file=$dir/tpm/swtpm.pid" --daemon --log "file=$dir/tpm/swtpm.log"
  fi
}

stop_tpm() {
  local pid
  if pid="$(tpm_pid)"; then kill "$pid" 2>/dev/null || true; fi
  rm -f "$dir/tpm/swtpm.pid" "$tpm_sock"
}

boot() {
  local windows_iso="$1" with_tpm="$2" share
  share="$(qemu_share)" || die "no edk2-aarch64-code.fd (brew install qemu)"
  [ -f "$virtio_iso" ] || die "no $virtio_iso: run $0 prepare"
  verify_virtio "$virtio_iso" || die "$virtio_iso isn't virtio-win $virtio_version (SHA-256 mismatch); refusing to mount it"
  local args=(-name "$vm" -machine "virt,highmem=on" -accel hvf -cpu host -smp "$cpus" -m "$memory_mb")
  args+=(-drive "if=pflash,format=raw,readonly=on,file=$share/edk2-aarch64-code.fd")
  args+=(-drive "if=pflash,format=raw,file=$dir/vars.fd")
  args+=(-device ramfb -device "qemu-xhci,id=xhci" -device usb-kbd -device usb-tablet)
  args+=(-drive "if=none,id=nvm,file=$dir/disk.qcow2,format=qcow2,discard=unmap" -device "nvme,serial=ardialab0,drive=nvm,bootindex=0")
  [ -z "$windows_iso" ] || args+=(-drive "if=none,id=wincd,media=cdrom,readonly=on,file=$windows_iso" -device "usb-storage,drive=wincd,bootindex=1")
  args+=(-drive "if=none,id=virtiocd,media=cdrom,readonly=on,file=$virtio_iso" -device "usb-storage,drive=virtiocd")
  args+=(-drive "if=none,id=unattendcd,media=cdrom,readonly=on,file=$dir/unattend.iso" -device "usb-storage,drive=unattendcd")
  args+=(-nic "user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:$ssh_port-:22")
  args+=(-display none -qmp "unix:$qmp_sock,server,nowait")
  if [ "$vnc" = 1 ]; then
    rm -f "$vnc_sock"
    args+=(-vnc "unix:$vnc_sock")
  fi
  args+=(-daemonize -pidfile "$dir/qemu.pid" -D "$dir/qemu.log")
  if [ "$with_tpm" = 1 ]; then
    start_tpm
    args+=(-chardev "socket,id=chrtpm,path=$tpm_sock" -tpmdev "emulator,id=tpm0,chardev=chrtpm" -device "tpm-tis-device,tpmdev=tpm0")
  fi
  rm -f "$qmp_sock"
  qemu-system-aarch64 "${args[@]}" 2>"$dir/qemu.stderr"
}

boot_with_fallback() {
  local windows_iso="$1"
  if [ "$(cat "$dir/tpm-mode" 2>/dev/null || echo tpm)" = tpm ]; then
    if boot "$windows_iso" 1; then
      echo tpm >"$dir/tpm-mode"
      return 0
    fi
    stop_tpm
    note "qemu refused the TPM 2.0 device (QEMU's HVF accelerator rejects tpm-tis-device with HV_BAD_ARGUMENT); booting without it, and Setup skips its TPM check"
  fi
  echo none >"$dir/tpm-mode"
  render "$(cat "$dir/password.txt")" 1 >"$dir/unattend/autounattend.xml"
  make_unattend_iso
  boot "$windows_iso" 0
}

make_unattend_iso() {
  rm -f "$dir/unattend.iso"
  hdiutil makehybrid -quiet -iso -joliet -default-volume-name UNATTEND -o "$dir/unattend.iso" "$dir/unattend"
}

check_iso() {
  local iso="$1"
  [ -f "$iso" ] || die "no Windows ISO at $iso: download Windows 11 ARM64 from https://www.microsoft.com/software-download/windows11arm64 by hand"
  case "$(basename "$iso" | tr '[:upper:]' '[:lower:]')" in
    *arm64* | *aarch64* | *a64*) ;;
    *) die "$iso doesn't look like an ARM64 ISO (its name has no arm64/aarch64)" ;;
  esac
}

put_key_on_disc() {
  cp "$key.pub" "$dir/unattend/authorized_keys"
  cp "$test_lab_dir/win11/lab-ssh-key.ps1" "$dir/unattend/lab-ssh-key.ps1"
}

refresh_key() {
  [ -f "$key.pub" ] && [ -d "$dir/unattend" ] || return 0
  [ -f "$dir/unattend.iso" ] && cmp -s "$key.pub" "$dir/unattend/authorized_keys" && cmp -s "$test_lab_dir/win11/lab-ssh-key.ps1" "$dir/unattend/lab-ssh-key.ps1" && return 0
  put_key_on_disc
  make_unattend_iso
  note "the unattend disc now holds $key.pub; if ssh is refused, run lab-ssh-key.ps1 from it inside Windows (.agents/guides/test-lab.md)"
}

prepare() {
  local share
  command -v qemu-system-aarch64 >/dev/null || die "qemu isn't installed (brew install qemu)"
  command -v qemu-img >/dev/null || die "qemu-img isn't installed (brew install qemu)"
  share="$(qemu_share)" || die "no edk2-aarch64-code.fd (brew install qemu)"
  mkdir -p "$dir/unattend" "$dir/shots"
  chmod 700 "$dir"
  fetch_virtio
  [ -f "$dir/disk.qcow2" ] || qemu-img create -q -f qcow2 "$dir/disk.qcow2" "${disk_gb}G"
  [ -f "$dir/vars.fd" ] || { cp "$share/edk2-arm-vars.fd" "$dir/vars.fd"; truncate -s 64m "$dir/vars.fd"; }
  [ -f "$key" ] || ssh-keygen -q -t ed25519 -N "" -C ardia-test-lab-vm -f "$key"
  [ -s "$dir/password.txt" ] || { (umask 077; python3 -I -c 'import secrets; print("Lab" + secrets.token_hex(10))' >"$dir/password.txt"); }
  cp "$test_lab_dir/win11/lab-firstlogon.ps1" "$dir/unattend/lab-firstlogon.ps1"
  put_key_on_disc
  rm -f "$dir/unattend/"Ardia*Setup*arm64*.exe
  [ -z "${ARDIA_SETUP:-}" ] || cp "$ARDIA_SETUP" "$dir/unattend/Ardia-Setup-arm64.exe"
  render "$(cat "$dir/password.txt")" "$([ "$(cat "$dir/tpm-mode" 2>/dev/null || echo tpm)" = tpm ] && echo 0 || echo 1)" >"$dir/unattend/autounattend.xml"
  make_unattend_iso
  [ -z "${1:-}" ] || { check_iso "$1"; ln -sf "$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")" "$dir/windows.iso"; }
  note "prepared $dir"
}

cmd="${1:-}"
[ -n "$cmd" ] || { echo "$usage" >&2; exit 2; }
shift
case "$cmd" in
  -h | --help) echo "$usage" ;;
  render) render "${1:-example-password}" "${2:-0}" ;;
  prepare) prepare "${1:-}" ;;
  create)
    iso="${1:?$usage}"
    check_iso "$iso"
    running && die "$vm is already running (win11-vm.sh status)"
    prepare "$iso"
    boot_with_fallback "$dir/windows.iso"
    qmp '{"execute":"send-key","arguments":{"keys":[{"type":"qcode","data":"spc"}]}}' >/dev/null 2>&1 || true
    echo "installing Windows 11 ARM64 unattended in $vm (TPM: $(cat "$dir/tpm-mode")); screenshots: $0 shot NAME"
    [ "$vnc" != 1 ] || echo "VNC: ssh -L 5901:$vnc_sock <mac-host>, then vnc://127.0.0.1:5901"
    echo "when C:\\ardia-lab-ready exists (about 20-40 min): $0 ssh"
    ;;
  selftest)
    running && die "$vm is running; selftest boots its own short-lived qemu"
    prepare
    boot_with_fallback ""
    shot="$dir/shots/selftest-firmware.png"
    for _ in $(seq 1 40); do [ -S "$qmp_sock" ] && break; sleep 0.25; done
    for _ in $(seq 1 60); do
      qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$shot\",\"format\":\"png\"}}" >/dev/null 2>&1 || true
      [ "$(wc -c <"$shot" 2>/dev/null || echo 0)" -gt 20000 ] && break
      sleep 0.5
    done
    tpm_mode="$(cat "$dir/tpm-mode")"
    qmp '{"execute":"quit"}' >/dev/null 2>&1 || true
    for _ in $(seq 1 40); do running || break; sleep 0.25; done
    stop_tpm
    rm -f "$dir/qemu.pid"
    [ -s "$shot" ] || die "qemu booted but took no screendump"
    python3 -I -c 'import json, sys; print(json.dumps({"ok": True, "tpm": sys.argv[1], "firmware_shot": sys.argv[2], "unattend_iso": sys.argv[3], "virtio_iso": sys.argv[4]}))' \
      "$tpm_mode" "$shot" "$dir/unattend.iso" "$virtio_iso"
    ;;
  run)
    running && { echo "$vm already running"; exit 0; }
    [ -f "$dir/disk.qcow2" ] || die "no VM yet: $0 create /path/to/Win11_ARM64.iso"
    refresh_key
    iso=""
    [ ! -e "$dir/windows.iso" ] || iso="$dir/windows.iso"
    boot_with_fallback "$iso"
    echo "running; ssh 127.0.0.1:$ssh_port$([ "$vnc" != 1 ] || echo ", VNC on $vnc_sock")"
    ;;
  ssh) ssh -i "$key" -p "$ssh_port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes -o ConnectTimeout=10 "$user@127.0.0.1" "$@" ;;
  shot) mkdir -p "$dir/shots"; qmp "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"$dir/shots/${1:?shot NAME}.png\",\"format\":\"png\"}}" >/dev/null && echo "$dir/shots/$1.png" ;;
  status)
    iso=""
    [ ! -e "$dir/windows.iso" ] || iso="$(readlink "$dir/windows.iso" || echo "$dir/windows.iso")"
    reach=false
    if running && ssh -i "$key" -p "$ssh_port" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o BatchMode=yes -o ConnectTimeout=5 "$user@127.0.0.1" 'exit 0' >/dev/null 2>&1; then reach=true; fi
    bool() { if "$@" >/dev/null 2>&1; then echo true; else echo false; fi; }
    python3 -I - "$vm" "$(bool test -f "$dir/unattend.iso")" "$(bool running)" "$reach" "$iso" "$(bool test -f "$virtio_iso")" \
      "$(bool command -v swtpm)" "$(bool command -v qemu-system-aarch64)" "$(bool qemu_share)" "$vnc" <<'PY'
import json, sys
vm, prepared, running, reach, iso, virtio, swtpm, qemu, edk2, vnc = sys.argv[1:11]
flag = lambda text: text == "true"
print(json.dumps({"vm": vm, "prepared": flag(prepared), "running": flag(running), "ssh": flag(reach), "windows_iso": iso or None,
                  "virtio_iso": flag(virtio), "swtpm": flag(swtpm), "qemu": flag(qemu), "edk2": flag(edk2), "vnc": vnc == "1"}))
PY
    ;;
  stop)
    [ ! -S "$qmp_sock" ] || qmp '{"execute":"quit"}' >/dev/null 2>&1 || true
    stop_tpm
    ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
