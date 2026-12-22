# Multi-OS Test Lab (Apple Silicon Macs)

Optional local verification on always-on Apple Silicon Macs: a macOS hidden instance (arm64, and x86_64 under Rosetta 2), an Ubuntu 24.04 Tart VM that runs the Linux x64 build under Rosetta on X11 and native Wayland, and a Windows 11 ARM64 QEMU VM. CI stays the gate; the lab is for reproducing a platform bug on real installs before or after a PR.

Scripts live in `scripts/test-lab/`. Each one runs on this Mac (`local`) or on a lab Mac named by an ssh alias (`--host <mac-mini-host>`, or `ARDIA_LAB_HOST`). They copy this checkout's `scripts/` to the lab Mac for each run, so they always test your branch's scripts, never an older checkout. Keep host names, users, and addresses in your own `~/.ssh/config`, never in the repo.

## Layout on a Lab Mac

| Path | What |
| --- | --- |
| `~/test-lab/ardia` | a shallow `origin/main` checkout (`git clone --depth 1 --filter=blob:limit=5m`) for running repo tools by hand |
| `~/test-lab/runs/<run id>` | per-run scratch: the synced scripts, the app copy, the results before they come back |
| `~/test-lab/cache/releases/<tag>` | release downloads, each checked against its `.sha256` asset or GitHub's asset digest |
| `~/test-lab/results/<run id>` | results when a run is started on the lab Mac itself |
| `~/test-lab/windows/` | `virtio-win.iso`, the Windows VM directory, and its tools |
| `~/.ardia-lab/<id>` | the short private `ARDIA_DATA_DIR` of a macOS hidden instance (created fresh, 0700, removed after the run) |

Override the root with `ARDIA_LAB_ROOT`. Every script takes `--help`.

Every remote command takes its paths as shell-quoted arguments (`remote_sh` in `lib.sh`), run ids may hold only `[A-Za-z0-9._-]`, and a package or dmg is staged on the lab Mac under a fixed name (`package.<ext>`, `input.dmg`), so a file name never reaches a remote shell as code. Concurrent runs keep their own run and guest directories, and release downloads take a per-asset kernel `flock` that frees itself when its holder dies.

`with_file_lock` (the release cache and the Linux VM host-key pin) waits at most `ARDIA_LAB_LOCK_TIMEOUT_SECONDS` (default 600) to acquire its lock, then fails with the lock's name without running the command. The limit covers only the wait; once acquired, the command runs on its own budget.

## Health Check

```sh
scripts/test-lab/status.sh <mac-mini-host> <other-mac-host>   # or ARDIA_LAB_HOSTS="a b" scripts/test-lab/status.sh
```

One JSON line per Mac: macOS and arch, free disk, load, Rosetta 2 (`can_test.x86_64`), the tools the lab uses (`ffmpeg jq node python3 gh git tart sshpass qemu-system-aarch64 swtpm shellcheck`), the `~/test-lab` layout, the Linux VM (`linux-vm.sh status`) and the Windows VM (`win11-vm.sh status`).

## macOS

```sh
scripts/test-lab/run-macos.sh --host <mac-mini-host> --release v0.2.51-nightly.3
scripts/test-lab/run-macos.sh --host <mac-mini-host> --dmg dist/Ardia.dmg --arch x86_64
scripts/test-lab/run-macos.sh --app apps/browser/build-gpui/Ardia.app            # this Mac
```

- `macos-check.mjs` launches the app with `open -g -n --arch <arch>`, `ARDIA_BACKGROUND=1`, `ARDIA_TEST_INPUT=1` and a short scratch `ARDIA_DATA_DIR` under `~` (seeded `session.json` with `cliControl: true`), then checks over `ArdiaControl.sock`: `hello`, `status` (a started window and not the mock engine), `new_tab` + `list_tabs` on a loopback page, a native injected click reaching the page, the process architecture (`ps -o flags` carries `P_TRANSLATED` under Rosetta), Ardia never becoming the frontmost app (`lsappinfo front`), and a clean `quit`. `--data` must not exist yet: the check creates it 0700 under a real directory in your home and refuses an existing path, a symlink, or one that resolves outside home, so it can never seed a live profile. Results carry `status` (`pass`, `skip`, `fail`) and `unverified`, and an app that resolves into `/Applications` or `/System`, in any letter case (APFS is case-insensitive), is refused before either launch. `run-macos.sh` hands the check a one-time claim token, which it writes to `<data>/.ardia-lab-claim`; the wrapper deletes only the one data directory that holds its own token (the ad hoc app copy lives inside it, never in a sibling), and its app copy lives in its own `mktemp -d`, so a refused or reused directory is never removed.
- **A distribution-signed build asks before a program drives it.** `ardia_app::control_doorbell` admits any same-user client only on a scratch instance that isn't signed for distribution; a Developer ID build asks the user whether `node` may control Ardia, and in a background instance that ask ends unshown and the socket closes. So the check launches an ad hoc re-signed copy (`prepareApp(..., { adhoc: true, entitlements: INJECTION_ENTITLEMENTS })` from `scripts/lib/app-copy.mjs`) in `<data dir>/lab-app`, inside the claimed data dir, and `--as-signed` launches the given app itself. Without `disable-library-validation` the ad hoc copy can't load the Team-signed ArdiaCore framework and falls back to the mock engine, which the check fails on.
- `scripts/release/launch-check.sh` then runs on the pristine signed copy with the same `--arch` (uBlock Origin ready and blocking, signature unchanged). `--no-launch-check` skips it.
- **x86_64 needs Rosetta 2 on the lab Mac.** Installing it accepts Apple's license and needs an admin, so the person who owns the Mac runs `softwareupdate --install-rosetta --agree-to-license` once. Without it the check reports `status: skip` after proving the executable has an x86_64 slice. Releases publish only an arm64 `.dmg`, so pass an x86_64 or universal build with `--dmg` or `--app`.
- The injected `native` click is accepted, but on 0.2.51-nightly.3 the page never sees it (both lab Macs, reported as `UNVERIFIED` and `unverified: ["page-click"]`, never as a pass): the hidden instance's window is never key, and page clicks need a key window. Prove page clicks with real input in a visible copy (`.agents/guides/verification.md`).
- The lab Mac's console may sit at the login window; a hidden instance still runs, and `frontmost` reads `loginwindow`.

## Linux (Tart Ubuntu VM, X11 and Wayland)

One-time setup on a lab Mac (Tart from https://github.com/cirruslabs/tart/releases, checksum-verified, plus `brew install hudochenkov/sshpass/sshpass` for the first key install):

```sh
scripts/test-lab/linux-vm.sh up          # clone ghcr.io/cirruslabs/ubuntu:latest into ardia-linux-test, boot headless with --rosetta, install the ssh key
scripts/test-lab/linux-vm.sh provision   # linux-guest-provision.sh in the guest
scripts/test-lab/linux-vm.sh ssh-config  # 'ssh linux-vm' through 'tart ip', no password, host key checked
```

`linux-guest-provision.sh` registers Rosetta for x86_64 ELF (`binfmt_misc`), adds amd64 multiarch, installs X11 (`xvfb xfce4 xdotool scrot ffmpeg mesa-utils`), native Wayland (`sway wl-clipboard grim wtype seatd`), the amd64 GPUI/Chromium runtime (`libgtk-3-0t64 libnss3 libgbm1 libasound2t64 libvulkan1 mesa-vulkan-drivers` and the rest of the `.deb`'s `Depends`), allows unprivileged user namespaces like CI's `linux-setup`, and installs Node 24 from nodejs.org after checking `SHASUMS256.txt`. Its last line is a readiness JSON.

```sh
scripts/test-lab/run-linux.sh --host <mac-mini-host> --release v0.2.51-nightly.3 --require-ubo
scripts/test-lab/run-linux.sh --host <mac-mini-host> --package Ardia-<v>-linux-x64.tar.xz --modes wayland
```

It boots the VM, provisions it when a tool is missing, copies the package and `scripts/linux` into the guest, and runs `linux-guest-smoke.sh`: X11 on its own Xvfb with `smoke-gpui.mjs --no-xvfb` while `scrot` grabs the screen (the grab with the most smoke-page magenta becomes `x11/x11-page.png`), then `smoke-gpui.mjs --wayland` on a headless sway (`wayland/wayland-*.png`). Results come back as `summary.json`, `<mode>/results.json`, `smoke-gpui.md`, logs, `app-logs/` and the screenshots.

- **What a fresh VM proves under Rosetta.** On 0.2.51-nightly.3 a freshly provisioned VM passes every X11 stage (load, paint, hand-off launches, quit) and every Wayland stage through `grim`, `swaymsg` pointer and `wtype` keyboard, then fails `menu: a right-click on the sidebar ... opened no menu over the page`; check that stage against CI's x64 Wayland smoke before calling it a product bug.
- **Rebuild a VM that stops loading pages.** A long-lived VM (XFCE autologin desktop, an installed `.deb`) bound the socket and answered `status` but never loaded a page, under Xvfb or Xorg, with or without `--no-sandbox` or `--single-process`, while a fresh VM on the same Mac passed. Make a new one (`ARDIA_LAB_LINUX_VM=<new name> linux-vm.sh up && ... provision`) instead of debugging the old one.
- The data folder's parent must not be writable by others, or the control socket stays off (`Others can write to ..., which holds the data folder`); use a `chmod 700` dir under the guest's home, never straight under `/tmp`.
- A fresh profile without a seeded `session.json` opens onboarding, and a URL on the command line doesn't open a tab; drive tabs through the control socket.
- `up` pins the guest's ssh host key in `~/test-lab/known_hosts/<vm>` (read only through the Tart guest agent with `tart exec`, each lookup bounded by the remaining time on one 120 s wall-clock deadline; `up` fails rather than trust a key it only saw over the network); every later connection, and the `ssh-config` alias, uses `StrictHostKeyChecking yes` with `HostKeyAlias <vm>`, so a changed key fails. Cloning a VM drops its old pin and regenerates its SSH host keys through the guest agent before pinning. `status` reports `ssh: false` without trying to create a missing pin. The generated SSH alias block is prepended to the config so earlier wildcard defaults cannot override its host-key settings; key and known-hosts paths are quoted for roots containing spaces.
- The default `admin`/`admin` login of the Cirrus Labs image is used once to install the key. `linux-vm.sh up` then turns off ssh password and keyboard-interactive logins in the guest, replaces the password with a random one, and checks `sshd -T`, so the guest takes the lab key only.

## Windows 11 ARM64 (QEMU + HVF)

`win11-vm.sh` builds the unattended install: a qcow2 disk on NVMe (inbox driver), edk2 UEFI vars, `virtio-win.iso` (Fedora's virtio-win 0.1.302 from its archive, checked against a pinned SHA-256 after download and again before every boot mounts it; NetKVM for the network), and an unattend disc holding `autounattend.xml` (rendered from `win11/autounattend.xml.in`), `lab-firstlogon.ps1`, and the lab ssh public key. First logon sets `RemoteSigned`, installs OpenSSH Server, makes PowerShell its shell, writes `administrators_authorized_keys`, opens port 22, and drops `C:\ardia-lab-ready` only once `sshd` runs, the key is in place and any baked-in installer exited 0; otherwise it writes the reason to `C:\ardia-lab-failed`. A random local password is kept in `<vm dir>/password.txt` (0600), never in the repo.

```sh
scripts/test-lab/win11-vm.sh selftest                       # qemu + HVF + edk2 + discs boot to the UEFI shell, screendump, quit
scripts/test-lab/win11-vm.sh create ~/Downloads/Win11_25H2_English_Arm64.iso
scripts/test-lab/win11-vm.sh ssh 'Get-ComputerInfo | Select-Object OsName, OsArchitecture'
ARDIA_SETUP=Ardia-<v>-windows-arm64-setup.exe scripts/test-lab/win11-vm.sh prepare   # bake an installer into the unattend disc
```

- **The ISO is downloaded by hand.** Microsoft's download page (https://www.microsoft.com/software-download/windows11arm64) registers a device-fingerprint session and refuses scripted link requests (`SentinelReject`); never script around it. Windows Setup accepts the license terms for the licensee running the install.
- **TPM 2.0**: the script starts `swtpm` and adds `tpm-tis-device`; QEMU 11.1's HVF accelerator rejects that device (`HV_BAD_ARGUMENT`), so it boots without one and Setup's `LabConfig` skips the TPM check. `tpm-mode` in the VM dir records which ran.
- No VNC by default, because the guest auto-logs into an admin desktop and loopback TCP is open to every user on the Mac. `ARDIA_LAB_WIN_VNC=1` serves it on the unix socket `<vm dir>/vnc.sock` inside the 0700 VM directory (`ssh -L 5901:<vm dir>/vnc.sock <mac-mini-host>` to watch); `win11-vm.sh shot NAME` takes screendumps without it. ssh is forwarded to `127.0.0.1:2222`.
- **`ssh` says "Permission denied (publickey)".** Windows copied its key from the unattend disc at first logon, so it keeps the old one after the Mac's lab key changes. If the VM is running, shut Windows down and wait until `win11-vm.sh status` says `"running": false`. Boot with `win11-vm.sh run`, which puts the current key on the disc only when it starts the VM, then open an administrator PowerShell on the VM's own desktop (over VNC, or QMP `send-key`) and run the disc's key step again: `Get-PSDrive -PSProvider FileSystem | ForEach-Object { $s = Join-Path $_.Root 'lab-ssh-key.ps1'; if (Test-Path $s) { & $s } }`. It replaces every key in `administrators_authorized_keys` with the lab key.
- `qemu` and `swtpm` are signalled only when their pid file names a process of yours whose command line is this VM's.

## Safety

- Never launch or modify an app under `/Applications`; both the shell scripts and `macos-check.mjs` refuse it.
- Never touch live profiles or the keychain; runs write only under `~/test-lab`, `~/.ardia-lab`, and the VMs.
- Kill only the pids a run started (`swtpm` and `qemu` record pid files); never kill by name.
