import argparse
import contextlib
import datetime
import email.utils
import fcntl
import gzip
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import xml.etree.ElementTree as ElementTree

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import runtime_files

HERE = pathlib.Path(__file__).resolve().parent
APPIMAGE_TOOLS = {
    'url': 'https://github.com/electron-userland/electron-builder-binaries/releases/download/appimage@1.0.3/appimage-tools-runtime-20251108.tar.gz',
    'sha256': '84021a78ee214ae6fd33a2d62a92ba25542dd10bc86bf117a9b2d0bba44e7665',
    'folder': 'appimage-tools-runtime-20251108',
}
APPIMAGE_MAGIC = b'AI\x02'
BROWSER_NAME = 'ardia'
DEB_MAINTAINER = 'Ardia <hello@ardia.dev>'
DEB_SOURCE = 'https://github.com/ardia-browser/ardia'
DEB_RELEASE_NOTES = 'https://ardia.dev/release-notes'
DEB_VERSION = re.compile(r'^[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?$')
GLIBC_SONAMES = {'libc.so.6', 'libm.so.6', 'libdl.so.2', 'libpthread.so.0', 'librt.so.1', 'ld-linux-x86-64.so.2', 'ld-linux-aarch64.so.1'}
DEB_ARCH = {'x64': 'amd64', 'arm64': 'arm64'}
RPM_ARCH = {'x64': 'x86_64', 'arm64': 'aarch64'}
VALID_CPUS = ('x64', 'arm64')
OPTIONAL_LIBRARIES = {'libqt5_shim.so', 'libqt6_shim.so'}
SONAME_PACKAGES = {
    'libgcc_s.so.1': 'libgcc-s1',
    'libstdc++.so.6': 'libstdc++6',
    'libasound.so.2': 'libasound2t64 | libasound2',
    'libatk-1.0.so.0': 'libatk1.0-0t64 | libatk1.0-0',
    'libatk-bridge-2.0.so.0': 'libatk-bridge2.0-0t64 | libatk-bridge2.0-0',
    'libatspi.so.0': 'libatspi2.0-0t64 | libatspi2.0-0',
    'libcairo.so.2': 'libcairo2',
    'libcups.so.2': 'libcups2t64 | libcups2',
    'libdbus-1.so.3': 'libdbus-1-3',
    'libdrm.so.2': 'libdrm2',
    'libexpat.so.1': 'libexpat1',
    'libgbm.so.1': 'libgbm1',
    'libgio-2.0.so.0': 'libglib2.0-0t64 | libglib2.0-0',
    'libglib-2.0.so.0': 'libglib2.0-0t64 | libglib2.0-0',
    'libgobject-2.0.so.0': 'libglib2.0-0t64 | libglib2.0-0',
    'libnspr4.so': 'libnspr4',
    'libnss3.so': 'libnss3',
    'libnssutil3.so': 'libnss3',
    'libsmime3.so': 'libnss3',
    'libpango-1.0.so.0': 'libpango-1.0-0',
    'libudev.so.1': 'libudev1',
    'libX11.so.6': 'libx11-6',
    'libX11-xcb.so.1': 'libx11-xcb1',
    'libxcb.so.1': 'libxcb1',
    'libxcb-dri3.so.0': 'libxcb-dri3-0',
    'libxcb-present.so.0': 'libxcb-present0',
    'libxcb-randr.so.0': 'libxcb-randr0',
    'libxcb-render.so.0': 'libxcb-render0',
    'libxcb-shape.so.0': 'libxcb-shape0',
    'libxcb-shm.so.0': 'libxcb-shm0',
    'libxcb-sync.so.1': 'libxcb-sync1',
    'libxcb-xfixes.so.0': 'libxcb-xfixes0',
    'libxcb-xinput.so.0': 'libxcb-xinput0',
    'libxcb-xkb.so.1': 'libxcb-xkb1',
    'libXcomposite.so.1': 'libxcomposite1',
    'libXcursor.so.1': 'libxcursor1',
    'libXdamage.so.1': 'libxdamage1',
    'libXext.so.6': 'libxext6',
    'libXfixes.so.3': 'libxfixes3',
    'libXi.so.6': 'libxi6',
    'libXinerama.so.1': 'libxinerama1',
    'libxkbcommon.so.0': 'libxkbcommon0',
    'libxkbcommon-x11.so.0': 'libxkbcommon-x11-0',
    'libXrandr.so.2': 'libxrandr2',
    'libfontconfig.so.1': 'libfontconfig1',
    'libfreetype.so.6': 'libfreetype6',
    'libharfbuzz.so.0': 'libharfbuzz0b',
    'libpng16.so.16': 'libpng16-16t64 | libpng16-16',
    'libbrotlidec.so.1': 'libbrotli1',
    'libbz2.so.1.0': 'libbz2-1.0',
    'libz.so.1': 'zlib1g',
    'libzstd.so.1': 'libzstd1',
    'libssl.so.3': 'libssl3t64 | libssl3',
    'libcrypto.so.3': 'libssl3t64 | libssl3',
    'libvulkan.so.1': 'libvulkan1',
    'libwayland-client.so.0': 'libwayland-client0',
    'libsecret-1.so.0': 'libsecret-1-0',
    'libgtk-3.so.0': 'libgtk-3-0t64 | libgtk-3-0',
    'libgdk-3.so.0': 'libgtk-3-0t64 | libgtk-3-0',
    'libseccomp.so.2': 'libseccomp2',
}
ARCH_PKGBUILD = HERE / 'arch/PKGBUILD'
SONAME_ARCH_PACKAGES = {
    'libgcc_s.so.1': 'libgcc',
    'libstdc++.so.6': 'libstdc++',
    'libasound.so.2': 'alsa-lib',
    'libatk-1.0.so.0': 'at-spi2-core',
    'libatk-bridge-2.0.so.0': 'at-spi2-core',
    'libatspi.so.0': 'at-spi2-core',
    'libcairo.so.2': 'cairo',
    'libcups.so.2': 'libcups',
    'libdbus-1.so.3': 'dbus',
    'libdrm.so.2': 'libdrm',
    'libexpat.so.1': 'expat',
    'libgbm.so.1': 'mesa',
    'libgio-2.0.so.0': 'glib2',
    'libglib-2.0.so.0': 'glib2',
    'libgobject-2.0.so.0': 'glib2',
    'libnspr4.so': 'nspr',
    'libnss3.so': 'nss',
    'libnssutil3.so': 'nss',
    'libsmime3.so': 'nss',
    'libpango-1.0.so.0': 'pango',
    'libudev.so.1': 'systemd-libs',
    'libX11.so.6': 'libx11',
    'libX11-xcb.so.1': 'libx11',
    'libxcb.so.1': 'libxcb',
    'libxcb-dri3.so.0': 'libxcb',
    'libxcb-present.so.0': 'libxcb',
    'libxcb-randr.so.0': 'libxcb',
    'libxcb-render.so.0': 'libxcb',
    'libxcb-shape.so.0': 'libxcb',
    'libxcb-shm.so.0': 'libxcb',
    'libxcb-sync.so.1': 'libxcb',
    'libxcb-xfixes.so.0': 'libxcb',
    'libxcb-xinput.so.0': 'libxcb',
    'libxcb-xkb.so.1': 'libxcb',
    'libXcomposite.so.1': 'libxcomposite',
    'libXcursor.so.1': 'libxcursor',
    'libXdamage.so.1': 'libxdamage',
    'libXext.so.6': 'libxext',
    'libXfixes.so.3': 'libxfixes',
    'libXi.so.6': 'libxi',
    'libXinerama.so.1': 'libxinerama',
    'libxkbcommon.so.0': 'libxkbcommon',
    'libxkbcommon-x11.so.0': 'libxkbcommon-x11',
    'libXrandr.so.2': 'libxrandr',
    'libfontconfig.so.1': 'fontconfig',
    'libfreetype.so.6': 'freetype2',
    'libharfbuzz.so.0': 'harfbuzz',
    'libpng16.so.16': 'libpng',
    'libbrotlidec.so.1': 'brotli',
    'libbz2.so.1.0': 'bzip2',
    'libz.so.1': 'zlib',
    'libzstd.so.1': 'zstd',
    'libssl.so.3': 'libssl.so=3-64',
    'libcrypto.so.3': 'libcrypto.so=3-64',
    'libvulkan.so.1': 'vulkan-icd-loader',
    'libwayland-client.so.0': 'wayland',
    'libsecret-1.so.0': 'libsecret',
    'libgtk-3.so.0': 'gtk3',
    'libgdk-3.so.0': 'gtk3',
    'libseccomp.so.2': 'libseccomp',
}
ARCH_ALWAYS = ('curl', 'openssl', 'gtk3', 'ttf-liberation', 'xdg-utils')
DEB_LOADED_AT_RUNTIME = ('libgtk-3-0t64 | libgtk-3-0', 'libsecret-1-0', 'fonts-liberation', 'xdg-utils')
DEB_GPU_LOADED_AT_RUNTIME = ('libegl1', 'libgl1', 'libgl1-mesa-dri', 'libvulkan1', 'mesa-vulkan-drivers | vulkan-icd')
DEB_CLI_INSTALLER = ('curl',)
DEB_UPDATER = ('openssl',)
DEB_RECOMMENDS = ('polkitd | policykit-1', 'pkexec | policykit-1')
BROWSER_ALTERNATIVES = ('x-www-browser', 'gnome-www-browser')
RPM_GPU_LOADED_AT_RUNTIME = ('libEGL.so.1()(64bit)', 'libGL.so.1()(64bit)')
RPM_VULKAN_LOADER = 'libvulkan.so.1'
RPM_REQUIRES = ('libgtk-3.so.0()(64bit)', 'libsecret-1.so.0()(64bit)', 'liberation-fonts', 'xdg-utils',
                '(curl or curl-minimal)', 'openssl', 'ca-certificates')
RPM_RECOMMENDS = ('polkit', '/usr/bin/pkexec', '(Mesa-dri or mesa-dri-drivers)', '(libvulkan_lvp or mesa-vulkan-drivers)')
RPM_SHARED_FOLDERS = ('/usr/share/polkit-1', '/usr/share/polkit-1/actions', '/usr/share/icons/hicolor', '/usr/share/icons/hicolor/256x256',
                      '/usr/share/icons/hicolor/256x256/apps', '/usr/share/licenses')
RPM_PAYLOAD = 'w9T.zstdio'
RPM_FAST_PAYLOAD = 'w1T.zstdio'
DEB_COMPRESSION = ('-Zxz',)
DEB_FAST_COMPRESSION = ('-Zzstd', '-z1')
APPIMAGE_ZSTD_LEVEL = 19
APPIMAGE_FAST_ZSTD_LEVEL = 1
RPM_REPO_FILES = {'/etc/yum.repos.d/ardia.repo': 'ardia.repo', '/etc/zypp/repos.d/ardia.repo': 'ardia-zypper.repo'}
RPM_REPO_FOLDERS = ('/etc/yum.repos.d', '/etc/zypp', '/etc/zypp/repos.d')
FLATPAK_ID = 'dev.ardia.Ardia'
FLATPAK_BRANCH = '26.08'
FLATHUB = 'https://dl.flathub.org/repo/flathub.flatpakrepo'
ZYPAK = {'type': 'git', 'url': 'https://github.com/refi64/zypak', 'tag': 'v2025.09', 'commit': '693a71c5ffa80ec9c9ce2ae03b1ccc493c698e53',
         'x-checker-data': {'type': 'git', 'tag-pattern': r'^v([\d.]+)$'}}
ZYPAK_PATCH = HERE / 'flathub/zypak-bus-wait.patch'
FLATPAK_SUMMARY = 'Browse with tabs in a sidebar'
FLATPAK_DESCRIPTION = (
    "Ardia is a web browser with Dia's polish and Arc's sidebar, built on Chromium with Helium's privacy patches and uBlock "
    'Origin. It needs no account.',
    'Tabs live in a sidebar with spaces, pinned tabs and folders. Split View puts pages side by side, Little Ardia opens '
    'links from other apps in a small window, and the command bar finds tabs, history and bookmarks.',
    'Import brings over bookmarks, history, passwords and open tabs from Chrome, Chromium, Brave, Edge, Vivaldi, Opera, '
    'Helium, Firefox, LibreWolf and Zen.',
)
FLATPAK_KEYWORDS = ('browser', 'web', 'internet', 'tabs', 'sidebar', 'chromium', 'privacy')
FLATPAK_BRANDING = {'light': '#f2d39b', 'dark': '#1e5141'}
FLATPAK_SCREENSHOTS = (
    ('sidebar-light.png', 'Pinned and open tabs in the sidebar beside the page'),
    ('sidebar-dark.png', 'The same window with the dark theme'),
    ('settings.png', 'Appearance settings for the theme, the tab glow and the window buttons'),
)
FLATPAK_SCREENSHOT_FOLDER = 'scripts/linux/flathub/screenshots'
FLATPAK_RELEASES = 5
FLATPAK_RELEASE_ITEMS = 5
FLATPAK_BUILDER_PROGRESS = re.compile(r'^(Cache hit for |Building module |Committing stage |Exporting )')
RELEASE_NOTES = HERE.parent.parent / 'apps/site/src/content/release-notes'
RELEASES_API = 'https://api.github.com/repos/ardia-browser/ardia/releases/latest'
RELEASE_CHECKER = {
    'type': 'json',
    'url': RELEASES_API,
    'version-query': '.tag_name | sub("^v"; "")',
    'url-query': '.assets[] | select(.name == "Ardia-" + $version + "-linux-x64.tar.xz") | .browser_download_url',
    'timestamp-query': '.published_at',
    'is-main-source': True,
}
COBALT_INI = '''[Application]
Name=ardia
EntryPoint=/app/lib/ardia/ardia
WrapperScript=/app/bin/ardia
ConfigDir=ardia
ExposePids=optional

[Zypak]
Enabled=true
SandboxFilename=chrome-sandbox
'''
FLATPAK_FINISH_ARGS = (
    '--share=ipc',
    '--share=network',
    '--socket=wayland',
    '--socket=x11',
    '--socket=pulseaudio',
    '--socket=cups',
    '--socket=pcsc',
    '--device=all',
    '--filesystem=xdg-download',
    '--filesystem=xdg-run/pipewire-0',
    '--persist=.pki',
    '--talk-name=org.freedesktop.Notifications',
    '--talk-name=org.freedesktop.secrets',
    '--talk-name=org.kde.kwalletd5',
    '--talk-name=org.kde.kwalletd6',
    '--talk-name=org.freedesktop.FileManager1',
    '--talk-name=org.freedesktop.ScreenSaver',
    '--system-talk-name=org.freedesktop.UPower',
    '--own-name=org.mpris.MediaPlayer2.chromium.*',
)
FLATPAK_IMPORT_FOLDERS = (
    'xdg-config/google-chrome', 'xdg-config/google-chrome-beta', 'xdg-config/google-chrome-unstable', 'xdg-config/chromium',
    'xdg-config/BraveSoftware', 'xdg-config/microsoft-edge', 'xdg-config/microsoft-edge-beta', 'xdg-config/microsoft-edge-dev',
    'xdg-config/vivaldi', 'xdg-config/vivaldi-snapshot', 'xdg-config/opera', 'xdg-config/net.imput.helium',
    'xdg-config/mozilla/firefox', 'xdg-config/zen', '~/.mozilla/firefox', '~/.librewolf', '~/.zen',
    '~/.var/app/com.google.Chrome/config/google-chrome', '~/.var/app/org.chromium.Chromium/config/chromium',
    '~/.var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser', '~/.var/app/org.mozilla.firefox/.mozilla/firefox',
    '~/.var/app/org.mozilla.firefox/config/mozilla/firefox', '~/.var/app/app.zen_browser.zen/.zen',
    '~/.var/app/app.zen_browser.zen/config/zen', '~/snap/chromium/common/chromium', '~/snap/firefox/common/.mozilla/firefox',
)


def deb_version(version):
    if not isinstance(version, str) or not DEB_VERSION.fullmatch(version):
        raise ValueError(f'bad version {version!r}: the .deb needs <major>.<minor>.<patch> or <major>.<minor>.<patch>-<channel>.<n>')
    return version.replace('-', '~')


MAIN_DESKTOP_ENTRY = ('[Desktop Entry]\nType=Application\nName=Ardia\nExec=ardia %U\nIcon=ardia\nTerminal=false\n'
                      'Categories=Network;WebBrowser;\nMimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n'
                      'StartupWMClass=ardia\n')
WINDOW_CLASSES = {'ardia-little': 'Little Ardia', 'ardia-settings': 'Ardia Settings', 'ardia-import': 'Ardia Import'}


def window_desktop_entry(window_class, name):
    return (f'[Desktop Entry]\nType=Application\nName={name}\nExec=ardia %U\nIcon=ardia\nTerminal=false\nNoDisplay=true\n'
            f'StartupWMClass={window_class}\n')


def desktop_entries():
    return {'ardia.desktop': MAIN_DESKTOP_ENTRY,
            **{f'{window_class}.desktop': window_desktop_entry(window_class, name) for window_class, name in WINDOW_CLASSES.items()}}


def flatpak_desktop_id(window_class):
    return f'{FLATPAK_ID}.{window_class.removeprefix("ardia-")}.desktop'


def desktop_entry(source, command):
    return source.read_text().replace('Exec=ardia ', f'Exec={command} ')


def point_desktop_entries(applications, command):
    for name in desktop_entries():
        entry = applications / name
        if entry.is_file():
            entry.write_text(desktop_entry(entry, command))


def is_elf(path):
    if path.is_symlink() or not path.is_file():
        return False
    with path.open('rb') as handle:
        return handle.read(4) == b'\x7fELF'


def readelf(*args):
    if shutil.which('readelf') is None:
        raise ValueError('readelf is required to build the .deb (apt install binutils)')
    result = subprocess.run(['readelf', *args], capture_output=True, text=True, env={**os.environ, 'LC_ALL': 'C', 'LANGUAGE': ''})
    if result.returncode != 0:
        raise ValueError(f'readelf {" ".join(args)} failed: {result.stderr.strip()}')
    return result.stdout


def needed_libraries(path):
    return re.findall(r'\(NEEDED\)\s+Shared library: \[([^\]]+)\]', readelf('-d', '--wide', str(path)))


def glibc_versions(path):
    return set(re.findall(r'\bGLIBC_([0-9]+(?:\.[0-9]+)+)\b', readelf('-V', '--wide', str(path))))


def numeric_version(version):
    return tuple(int(part) for part in version.split('.'))


def system_libraries(runtime):
    bundled = {path.name for path in runtime.rglob('*') if path.is_file() or path.is_symlink()}
    sonames = set()
    glibc = {'2.17'}
    for path in sorted(runtime.rglob('*')):
        if path.name in OPTIONAL_LIBRARIES or not is_elf(path):
            continue
        needed = needed_libraries(path)
        if path == runtime / BROWSER_NAME and not needed:
            raise ValueError(f'readelf found no libraries that {path} needs')
        sonames.update(needed)
        glibc |= glibc_versions(path)
    return sorted(sonames - bundled - GLIBC_SONAMES), glibc


def deb_depends(runtime):
    system, glibc = system_libraries(runtime)
    unknown = [name for name in system if name not in SONAME_PACKAGES]
    if unknown:
        raise ValueError('no Debian package known for ' + ', '.join(unknown) + ': add it to SONAME_PACKAGES in scripts/linux/linux_formats.py')
    packages = [f'libc6 (>= {max(glibc, key=numeric_version)})']
    for package in [SONAME_PACKAGES[name] for name in system] + list(DEB_LOADED_AT_RUNTIME + DEB_GPU_LOADED_AT_RUNTIME + DEB_CLI_INSTALLER + DEB_UPDATER):
        if package not in packages:
            packages.append(package)
    return packages


def license_text(version):
    return f'''Ardia as distributed, with its Chromium engine built with Helium's patches, is
licensed under the GNU General Public License, version 3. Ardia's own source
files are also available under the Apache License, Version 2.0, and the
engine includes Chromium (BSD-3-Clause and others, see chrome://credits),
Helium (GPL-3.0) and uBlock Origin (GPL-3.0). Corresponding Source: the
repository at the v{version} tag of {DEB_SOURCE}.
'''


def deb_docs(usr, version, date):
    docs = usr / 'share/doc/ardia'
    docs.mkdir(parents=True)
    body = ''.join(f' {line}\n' if line else ' .\n' for line in license_text(version).splitlines())
    (docs / 'copyright').write_text(f'''Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Ardia
Source: {DEB_SOURCE}

Files: *
Copyright: 2026 Mantra Patel
License: GPL-3
{body} .
 On Debian systems, the full text of the GNU General Public License version 3
 can be found in /usr/share/common-licenses/GPL-3.
''')
    changelog = f'''ardia ({deb_version(version)}) stable; urgency=medium

  * Ardia {version}: {DEB_RELEASE_NOTES}#{version}

 -- {DEB_MAINTAINER}  {email.utils.format_datetime(date)}
'''
    with (docs / 'changelog.gz').open('wb') as raw:
        with gzip.GzipFile(filename='', mode='wb', fileobj=raw, compresslevel=9, mtime=int(date.timestamp())) as packed:
            packed.write(changelog.encode())


def deb_md5sums(tree):
    lines = []
    for path in sorted(tree.rglob('*')):
        relative = path.relative_to(tree)
        if relative.parts[0] == 'DEBIAN' or path.is_symlink() or not path.is_file():
            continue
        with path.open('rb') as handle:
            digest = hashlib.file_digest(handle, lambda: hashlib.md5(usedforsecurity=False)).hexdigest()
        lines.append(f'{digest}  {relative.as_posix()}\n')
    return ''.join(lines)


APP_LIBRARY_NAME = 'libardia_app.so'
PACKAGE_MANAGER_MARKER = 'package-manager'
PACKAGE_MANAGERS = ('pacman', 'rpm', 'flatpak')


def package_manager_line(manager):
    if manager not in PACKAGE_MANAGERS:
        raise ValueError(f'no package manager named {manager!r}')
    return manager


def mark_package_manager(runtime, manager):
    if not (runtime / APP_LIBRARY_NAME).is_file():
        raise ValueError(f'{runtime} has no {APP_LIBRARY_NAME} to mark as installed by {manager}')
    (runtime / PACKAGE_MANAGER_MARKER).write_text(package_manager_line(manager) + '\n')


def stage_usr(root, tree):
    usr = tree / 'usr'
    (usr / 'lib').mkdir(parents=True)
    shutil.copytree(root / 'lib/ardia', usr / 'lib/ardia', symlinks=True)
    (usr / 'bin').mkdir()
    (usr / 'bin/ardia').symlink_to('../lib/ardia/ardia-launch')
    shutil.copytree(root / 'share', usr / 'share', symlinks=True, ignore=shutil.ignore_patterns('apparmor.d'))
    point_desktop_entries(usr / 'share/applications', '/usr/bin/ardia')
    profile = usr / 'share/ardia/apparmor/ardia'
    profile.parent.mkdir(parents=True)
    shutil.copyfile(root / 'share/apparmor.d/ardia', profile)
    return usr


def normalize_usr(tree):
    for path in [tree, *tree.rglob('*')]:
        if path.is_symlink():
            continue
        path.chmod(0o755 if path.is_dir() or path.stat().st_mode & 0o111 else 0o644)
    helper = tree / 'usr/lib/ardia/chrome-sandbox'
    if helper.is_file():
        helper.chmod(0o4755)


def build_date():
    epoch = os.environ.get('SOURCE_DATE_EPOCH')
    return datetime.datetime.fromtimestamp(int(epoch) if epoch else int(time.time()), datetime.timezone.utc)


def pkgbuild_depends(pkgbuild=ARCH_PKGBUILD):
    match = re.search(r'^depends=\((.*?)\)', pathlib.Path(pkgbuild).read_text(), re.S | re.M)
    if match is None:
        raise ValueError(f'{pkgbuild} has no depends=(...)')
    return set(re.findall(r"'([^']+)'", match.group(1)))


def arch_missing_depends(runtime, pkgbuild=ARCH_PKGBUILD):
    system, _ = system_libraries(runtime)
    unknown = [name for name in system if name not in SONAME_ARCH_PACKAGES]
    if unknown:
        raise ValueError('no Arch package known for ' + ', '.join(unknown) + ': add it to SONAME_ARCH_PACKAGES in scripts/linux/linux_formats.py')
    wanted = {SONAME_ARCH_PACKAGES[name] for name in system} | set(ARCH_ALWAYS)
    return sorted(wanted - pkgbuild_depends(pkgbuild))


def dpkg_deb_command(tree, destination, fast=False):
    return ['dpkg-deb', '--root-owner-group', *(DEB_FAST_COMPRESSION if fast else DEB_COMPRESSION), '--build', str(tree), str(destination)]


def check_cpu(cpu):
    if cpu not in VALID_CPUS:
        raise ValueError(f'unsupported Linux CPU {cpu!r}')
    return cpu


def build_deb(root, destination, version, fast=False, cpu='x64'):
    cpu = check_cpu(cpu)
    if shutil.which('dpkg-deb') is None:
        raise ValueError('dpkg-deb is required to build the .deb')
    control_version = deb_version(version)
    date = build_date()
    with tempfile.TemporaryDirectory(prefix='ardia-deb-') as scratch:
        tree = pathlib.Path(scratch) / 'tree'
        usr = stage_usr(root, tree)
        missing = arch_missing_depends(usr / 'lib/ardia')
        if missing:
            raise ValueError(f'{ARCH_PKGBUILD} does not depend on {", ".join(missing)}, which this build needs: '
                             f'add them and run scripts/linux/arch/update-pkgbuild.sh --check')
        deb_docs(usr, version, date)
        normalize_usr(tree)
        control = tree / 'DEBIAN'
        control.mkdir()
        size = sum(path.stat().st_size for path in usr.rglob('*') if path.is_file() and not path.is_symlink()) // 1024
        (control / 'control').write_text('\n'.join([
            'Package: ardia',
            f'Version: {control_version}',
            f'Architecture: {DEB_ARCH[cpu]}',
            f'Maintainer: {DEB_MAINTAINER}',
            f'Installed-Size: {size}',
            f'Depends: {", ".join(deb_depends(usr / "lib/ardia"))}',
            f'Recommends: {", ".join(DEB_RECOMMENDS)}',
            'Provides: www-browser',
            'Section: web',
            'Priority: optional',
            'Homepage: https://ardia.dev',
            'Description: The Ardia web browser',
            ' Dia\'s polish and Arc\'s sidebar on Chromium with Helium\'s patches.',
            '',
        ]))
        (control / 'md5sums').write_text(deb_md5sums(tree))
        for name in ('control', 'md5sums'):
            (control / name).chmod(0o644)
        for script in ('postinst', 'prerm', 'postrm'):
            shutil.copyfile(HERE / 'deb' / script, control / script)
            (control / script).chmod(0o755)
        subprocess.run(dpkg_deb_command(tree, destination, fast), check=True, stdout=subprocess.DEVNULL)
    return destination


def rpm_version(version):
    if not isinstance(version, str) or not DEB_VERSION.fullmatch(version):
        raise ValueError(f'bad version {version!r}: the .rpm needs <major>.<minor>.<patch> or <major>.<minor>.<patch>-<channel>.<n>')
    return version.replace('-', '~')


def without_update_action(policy):
    kept = re.sub(r'\n[ \t]*<action id="dev\.ardia\.linux\.update">.*?</action>', '', policy, flags=re.S)
    if kept == policy or 'dev.ardia.linux.update' in kept:
        raise ValueError('the polkit policy has no dev.ardia.linux.update action to leave out')
    return kept


def bundled_sonames(runtime):
    return sorted({path.name for path in runtime.rglob('*') if (path.is_file() or path.is_symlink()) and re.search(r'\.so(\.[0-9]+)*$', path.name)})


def rpm_requires_exclude(sonames):
    return '^(' + '|'.join(re.escape(name).replace('\\', '\\\\') for name in sonames) + ')\\\\('


def rpm_scriptlet(name):
    lines = (HERE / 'rpm' / name).read_text().splitlines()
    if lines and lines[0].startswith('#!'):
        lines = lines[1:]
    return '\n'.join(lines).strip() + '\n'


def rpm_gpu_requires(sonames):
    return [*RPM_GPU_LOADED_AT_RUNTIME, *([] if RPM_VULKAN_LOADER in sonames else [f'{RPM_VULKAN_LOADER}()(64bit)'])]


def rpm_spec(version, sonames, tree, date, cpu='x64'):
    rpm_arch = RPM_ARCH[check_cpu(cpu)]
    optional = '|'.join(re.escape(name).replace('\\', '\\\\') for name in sorted(OPTIONAL_LIBRARIES))
    stamp = date.strftime('%a %b %d %Y')
    owned = '\n'.join(f'%dir {folder}' for folder in RPM_SHARED_FOLDERS + RPM_REPO_FOLDERS)
    repositories = '\n'.join(f'%config(noreplace) {path}' for path in RPM_REPO_FILES)
    return f'''%global __requires_exclude {rpm_requires_exclude(sonames)}
%global __requires_exclude_from ^/usr/lib/ardia/({optional})$
%global __provides_exclude_from ^/usr/lib/ardia/.*$
%global _build_id_links none
%global debug_package %{{nil}}
%global __os_install_post %{{nil}}
%global __brp_mangle_shebangs %{{nil}}

Name: ardia
Version: {rpm_version(version)}
Release: 1
Summary: The Ardia web browser
License: GPL-3.0-only
URL: https://ardia.dev
Vendor: Ardia
Packager: {DEB_MAINTAINER}
BuildArch: {rpm_arch}
AutoReqProv: yes
{chr(10).join(f'Requires: {name}' for name in (*RPM_REQUIRES, *rpm_gpu_requires(sonames)))}
{chr(10).join(f'Recommends: {name}' for name in RPM_RECOMMENDS)}
Provides: webclient

%description
Dia's polish and Arc's sidebar on Chromium with Helium's patches.

%install
cp -a '{tree}/.' %{{buildroot}}/

%post
{rpm_scriptlet('post')}
%postun
{rpm_scriptlet('postun')}
%files
%defattr(-,root,root,-)
{owned}
/usr/lib/ardia
/usr/bin/ardia
{chr(10).join(f'/usr/share/applications/{name}' for name in desktop_entries())}
/usr/share/icons/hicolor/256x256/apps/ardia.png
/usr/share/polkit-1/actions/dev.ardia.linux.policy
/usr/share/ardia
/usr/share/licenses/ardia
{repositories}

%changelog
* {stamp} {DEB_MAINTAINER} - {rpm_version(version)}-1
- Ardia {version}: {DEB_RELEASE_NOTES}#{version}
'''


def stage_rpm_tree(root, tree, version):
    usr = stage_usr(root, tree)
    mark_package_manager(usr / 'lib/ardia', 'rpm')
    policy = usr / 'share/polkit-1/actions/dev.ardia.linux.policy'
    policy.write_text(without_update_action(policy.read_text()))
    licenses = usr / 'share/licenses/ardia'
    licenses.mkdir(parents=True)
    (licenses / 'copyright').write_text(license_text(version))
    for path, source in RPM_REPO_FILES.items():
        target = tree / path.lstrip('/')
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(HERE / 'rpm' / source, target)
    normalize_usr(tree)
    return usr


def rpmbuild(tree, destination, version, payload=RPM_PAYLOAD, cpu='x64'):
    rpm_arch = RPM_ARCH[check_cpu(cpu)]
    if shutil.which('rpmbuild') is None:
        raise ValueError('rpmbuild is required to build the .rpm (apt install rpm, dnf install rpm-build)')
    usr = tree / 'usr'
    for required in (f'lib/ardia/{BROWSER_NAME}', *(f'share/applications/{name}' for name in desktop_entries()), 'share/icons/hicolor/256x256/apps/ardia.png',
                     'share/polkit-1/actions/dev.ardia.linux.policy', 'share/licenses/ardia/copyright'):
        if not (usr / required).exists():
            raise ValueError(f'the .rpm tree has no usr/{required}')
    for path in RPM_REPO_FILES:
        if not (tree / path.lstrip('/')).is_file():
            raise ValueError(f'the .rpm tree has no {path}')
    date = build_date()
    with tempfile.TemporaryDirectory(prefix='ardia-rpmbuild-') as scratch:
        top = pathlib.Path(scratch)
        spec = top / 'ardia.spec'
        spec.write_text(rpm_spec(version, bundled_sonames(usr / 'lib/ardia'), tree, date, cpu=cpu))
        environment = {**os.environ, 'LC_ALL': 'C', 'SOURCE_DATE_EPOCH': str(int(date.timestamp()))}
        result = subprocess.run(['rpmbuild', '-bb', '--quiet', '--target', rpm_arch, '--define', f'_topdir {top}', '--define', f'_rpmdir {top}/out',
                                 '--define', '_build_name_fmt ardia.rpm', '--define', f'_binary_payload {payload}',
                                 '--define', 'use_source_date_epoch_as_buildtime 1', '--define', 'clamp_mtime_to_source_date_epoch 1',
                                 '--define', '_buildhost ardia.dev', str(spec)], capture_output=True, text=True, env=environment)
        if result.returncode != 0:
            raise ValueError(f'rpmbuild failed: {(result.stderr or result.stdout).strip()[-2000:]}')
        shutil.move(str(top / 'out/ardia.rpm'), str(destination))
    return destination


def build_rpm(root, destination, version, payload=RPM_PAYLOAD, cpu='x64'):
    rpm_version(version)
    with tempfile.TemporaryDirectory(prefix='ardia-rpm-') as scratch:
        tree = pathlib.Path(scratch) / 'tree'
        stage_rpm_tree(root, tree, version)
        return rpmbuild(tree, destination, version, payload, cpu=cpu)


def flatpak_manifest(source, bundle=True, cpu='x64'):
    if set(source) == {'dir'}:
        payload_source = {'type': 'dir', 'path': source['dir']}
    elif set(source) in ({'url', 'sha256'}, {'path', 'sha256'}) and re.fullmatch(r'[0-9a-f]{64}', source['sha256']):
        payload_source = {'type': 'archive', **source}
        if 'url' in source:
            query = RELEASE_CHECKER['url-query'].replace('linux-x64', f'linux-{check_cpu(cpu)}')
            payload_source['x-checker-data'] = {**RELEASE_CHECKER, 'url-query': query}
    else:
        raise ValueError(f'the Flatpak source is the release tarball, a url or path with its sha256, not {source!r}')
    return {
        'id': FLATPAK_ID,
        'runtime': 'org.freedesktop.Platform',
        'runtime-version': FLATPAK_BRANCH,
        'sdk': 'org.freedesktop.Sdk',
        'base': 'org.chromium.Chromium.BaseApp',
        'base-version': FLATPAK_BRANCH,
        'command': 'ardia',
        'separate-locales': False,
        'finish-args': [*FLATPAK_FINISH_ARGS, *(f'--filesystem={folder}:ro' for folder in FLATPAK_IMPORT_FOLDERS)],
        'modules': [{'name': 'zypak', 'sources': [dict(ZYPAK), {'type': 'patch', 'path': ZYPAK_PATCH.name}]}, {
            'name': 'ardia',
            'buildsystem': 'simple',
            'build-options': {'no-debuginfo': True, 'strip': False},
            'build-commands': [
                'install -d /app/lib /app/bin',
                'cp -a lib/ardia /app/lib/ardia',
                'chmod 0755 /app/lib/ardia/chrome-sandbox',
                *([f"test -f /app/lib/ardia/{APP_LIBRARY_NAME} && echo {package_manager_line('flatpak')} > /app/lib/ardia/{PACKAGE_MANAGER_MARKER}"] if bundle else []),
                'ln -s ../lib/ardia/ardia-launch /app/bin/ardia',
                'install -Dm644 cobalt.ini /app/etc/cobalt.ini',
                f'sed -e "s/^Icon=ardia$/Icon={FLATPAK_ID}/" share/applications/ardia.desktop > {FLATPAK_ID}.desktop',
                f'install -Dm644 {FLATPAK_ID}.desktop /app/share/applications/{FLATPAK_ID}.desktop',
                *(command for window_class in WINDOW_CLASSES for command in (
                    f'sed -e "s/^Icon=ardia$/Icon={FLATPAK_ID}/" share/applications/{window_class}.desktop > {flatpak_desktop_id(window_class)}',
                    f'install -Dm644 {flatpak_desktop_id(window_class)} /app/share/applications/{flatpak_desktop_id(window_class)}',
                )),
                f'install -Dm644 share/icons/hicolor/256x256/apps/ardia.png /app/share/icons/hicolor/256x256/apps/{FLATPAK_ID}.png',
                f'install -Dm644 {FLATPAK_ID}.metainfo.xml /app/share/metainfo/{FLATPAK_ID}.metainfo.xml',
            ],
            'sources': [
                payload_source,
                {'type': 'file', 'path': f'{FLATPAK_ID}.metainfo.xml'},
                {'type': 'file', 'path': 'cobalt.ini'},
            ],
        }],
    }


def markdown_text(markdown):
    text = re.sub(r'\[([^\]]+)\]\([^)]+\)', r'\1', markdown)
    return re.sub(r'\s+', ' ', text.replace('**', '').replace('`', '')).strip()


def first_sentence(text):
    return re.split(r'(?<=[.!?])\s+(?=[A-Z])', text, maxsplit=1)[0]


def release_note(version, notes=RELEASE_NOTES):
    path = pathlib.Path(notes) / f'{version}.md'
    match = re.match(r'---\n(.*?)\n---\n(.*)', path.read_text(), re.S) if path.is_file() else None
    if match is None:
        return None
    front = dict(line.split(': ', 1) for line in match.group(1).splitlines() if ': ' in line)
    date = front.get('date', '').strip()
    if not re.fullmatch(r'\d{4}-\d{2}-\d{2}', date):
        return None
    raw_bullets = []
    collecting = False
    for line in match.group(2).splitlines():
        if line.startswith('- '):
            raw_bullets.append(line[2:])
            collecting = True
        elif collecting and line.startswith((' ', '\t')) and line.strip():
            raw_bullets[-1] += ' ' + line.strip()
        else:
            collecting = False
    bullets = [markdown_text(bullet) for bullet in raw_bullets]
    linux = [first_sentence(re.sub(r'\s*Thanks, .*$', '', bullet)).rstrip('.,') + '.' for bullet in bullets if bullet.startswith('On Linux')]
    return {'date': date, 'linux': linux[:FLATPAK_RELEASE_ITEMS]}


def stable_parts(version):
    return numeric_version(version.split('-', 1)[0])


def release_history(version, date, notes=RELEASE_NOTES):
    current = stable_parts(version)
    older = []
    for path in pathlib.Path(notes).glob('*.md') if pathlib.Path(notes).is_dir() else ():
        if re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', path.stem) and stable_parts(path.stem) < current:
            older.append(path.stem)
    releases = [(version, date.strftime('%Y-%m-%d'), release_note(version, notes))]
    for name in sorted(older, key=numeric_version, reverse=True):
        note = release_note(name, notes)
        if note is not None:
            releases.append((name, note['date'], note))
        if len(releases) == FLATPAK_RELEASES:
            break
    return releases


def screenshot_url(ref, name):
    if not re.fullmatch(r'v[0-9]+\.[0-9]+\.[0-9]+(-[a-z]+\.[0-9]+)?|[0-9a-f]{40}', ref):
        raise ValueError(f'bad screenshots ref {ref!r}: pin the screenshots to a release tag or a full commit, never a branch')
    return f'https://raw.githubusercontent.com/ardia-browser/ardia/{ref}/{FLATPAK_SCREENSHOT_FOLDER}/{name}'


def add_text(parent, tag, text=None, **attributes):
    element = ElementTree.SubElement(parent, tag, attributes)
    element.text = text
    return element


def flatpak_metainfo(version, date, screenshots_ref=None, notes=RELEASE_NOTES):
    component = ElementTree.Element('component', {'type': 'desktop-application'})
    add_text(component, 'id', FLATPAK_ID)
    add_text(component, 'name', 'Ardia')
    add_text(component, 'summary', FLATPAK_SUMMARY)
    add_text(add_text(component, 'developer', id='dev.ardia'), 'name', 'Ardia')
    add_text(component, 'metadata_license', 'CC0-1.0')
    add_text(component, 'project_license', 'GPL-3.0-only')
    description = add_text(component, 'description')
    for paragraph in FLATPAK_DESCRIPTION:
        add_text(description, 'p', paragraph)
    add_text(component, 'launchable', f'{FLATPAK_ID}.desktop', type='desktop-id')
    for kind, url in (('homepage', 'https://ardia.dev'), ('bugtracker', f'{DEB_SOURCE}/issues'), ('vcs-browser', DEB_SOURCE),
                      ('contribute', f'{DEB_SOURCE}/blob/main/CONTRIBUTING.md'), ('donation', 'https://ardia.dev/#donate')):
        add_text(component, 'url', url, type=kind)
    branding = add_text(component, 'branding')
    for scheme, colour in FLATPAK_BRANDING.items():
        add_text(branding, 'color', colour, type='primary', scheme_preference=scheme)
    screenshots = add_text(component, 'screenshots')
    for index, (name, caption) in enumerate(FLATPAK_SCREENSHOTS):
        screenshot = add_text(screenshots, 'screenshot', **({'type': 'default'} if index == 0 else {}))
        add_text(screenshot, 'image', screenshot_url(screenshots_ref or f'v{version}', name))
        add_text(screenshot, 'caption', caption)
    categories = add_text(component, 'categories')
    for category in ('Network', 'WebBrowser'):
        add_text(categories, 'category', category)
    keywords = add_text(component, 'keywords')
    for keyword in FLATPAK_KEYWORDS:
        add_text(keywords, 'keyword', keyword)
    add_text(add_text(component, 'provides'), 'binary', 'ardia')
    supports = add_text(component, 'supports')
    for control in ('keyboard', 'pointing', 'touch'):
        add_text(supports, 'control', control)
    add_text(add_text(component, 'recommends'), 'display_length', '768', compare='ge')
    add_text(add_text(component, 'content_rating', type='oars-1.1'), 'content_attribute', 'mild', id='social-info')
    releases = add_text(component, 'releases')
    for name, day, note in release_history(version, date, notes):
        release = add_text(releases, 'release', version=name, date=day, type='development' if '-' in name else 'stable')
        if note is not None and note['linux']:
            items = add_text(add_text(release, 'description'), 'ul')
            for item in note['linux']:
                add_text(items, 'li', item)
        add_text(release, 'url', f'{DEB_RELEASE_NOTES}#{name}', type='details')
    ElementTree.indent(component, space='  ')
    return '<?xml version="1.0" encoding="UTF-8"?>\n' + ElementTree.tostring(component, encoding='unicode') + '\n'


def release_date(version, notes=RELEASE_NOTES):
    built = build_date()
    note = release_note(version, notes)
    if note is None:
        return built
    return min(built, datetime.datetime.strptime(note['date'], '%Y-%m-%d').replace(tzinfo=datetime.timezone.utc))


def write_flatpak_manifest(folder, version, source, screenshots_ref=None, bundle=True, cpu='x64', fast_repo=False):
    rpm_version(version)
    folder.mkdir(parents=True, exist_ok=True)
    manifest = folder / f'{FLATPAK_ID}.json'
    shutil.copyfile(ZYPAK_PATCH, folder / ZYPAK_PATCH.name)
    data = flatpak_manifest(source, bundle, cpu)
    if fast_repo:
        data['build-options'] = {'no-debuginfo': True}
    manifest.write_text(json.dumps(data, indent=2) + '\n')
    (folder / f'{FLATPAK_ID}.metainfo.xml').write_text(flatpak_metainfo(version, release_date(version), screenshots_ref))
    (folder / 'cobalt.ini').write_text(COBALT_INI)
    (folder / 'flathub.json').write_text(json.dumps({'only-arches': [RPM_ARCH[check_cpu(cpu)]]}, indent=2) + '\n')
    return manifest


@contextlib.contextmanager
def flatpak_state_lock(state_dir):
    with open(state_dir / '.manifest.lock', 'w') as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(handle, fcntl.LOCK_UN)


def process_stat(pid):
    return pathlib.Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()


def process_tree(pid):
    children = {}
    for stat in pathlib.Path('/proc').glob('[0-9]*/stat'):
        with contextlib.suppress(OSError, ValueError, IndexError):
            children.setdefault(int(process_stat(stat.parent.name)[1]), []).append(int(stat.parent.name))
    tree = [pid]
    for parent in tree:
        tree += children.get(parent, [])
    return tree


def process_running(pid):
    try:
        return process_stat(pid)[0] != 'Z'
    except (OSError, IndexError):
        return False


def stop_flatpak_builder(builder, timeout=10):
    tree = process_tree(builder.pid)
    for signal_number in (signal.SIGTERM, signal.SIGKILL):
        deadline = time.monotonic() + timeout
        while True:
            try:
                for pid in tree:
                    with contextlib.suppress(ProcessLookupError):
                        os.kill(pid, signal_number)
                while (builder.poll() is None or any(map(process_running, tree[1:]))) and time.monotonic() < deadline:
                    time.sleep(0.05)
                break
            except KeyboardInterrupt:
                pass
        if builder.returncode is not None and not any(map(process_running, tree[1:])):
            return
    builder.wait()


def run_flatpak_builder(command):
    started = time.monotonic()
    lines = []
    builder = subprocess.Popen(command, stdout=subprocess.PIPE, text=True)
    try:
        for line in builder.stdout:
            lines.append(line)
            if FLATPAK_BUILDER_PROGRESS.match(line):
                print(f'flatpak-builder: {line.rstrip()}', file=sys.stderr, flush=True)
        builder.wait()
    except BaseException:
        stop_flatpak_builder(builder)
        sys.stderr.write(''.join(lines))
        sys.stderr.flush()
        raise
    finally:
        builder.stdout.close()
    output = ''.join(lines)
    if builder.returncode != 0:
        sys.stderr.write(output)
        sys.stderr.flush()
        raise subprocess.CalledProcessError(builder.returncode, command, output=output)
    print(f'flatpak-builder: done in {time.monotonic() - started:.1f}s', file=sys.stderr, flush=True)


def build_flatpak_from_source(source, destination, version, work=None, screenshots_ref=None, bundle=True, cpu='x64', fast_repo=False):
    arch = RPM_ARCH[check_cpu(cpu)]
    for tool in ('flatpak', 'flatpak-builder'):
        if shutil.which(tool) is None:
            raise ValueError(f'{tool} is required to build the Flatpak (apt install flatpak flatpak-builder)')
    bus = [] if os.environ.get('DBUS_SESSION_BUS_ADDRESS') or shutil.which('dbus-run-session') is None else ['dbus-run-session', '--']
    with tempfile.TemporaryDirectory(prefix='ardia-flatpak-', dir=work) as scratch:
        folder = pathlib.Path(scratch)
        repo = folder / 'repo'
        state_env = os.environ.get('ARDIA_FLATPAK_STATE_DIR')
        state_dir = pathlib.Path(state_env).absolute() if state_env else folder / 'state'
        state_dir.mkdir(parents=True, exist_ok=True)
        with flatpak_state_lock(state_dir):
            manifest_folder = state_dir / 'manifest'
            shutil.rmtree(manifest_folder, ignore_errors=True)
            manifest = write_flatpak_manifest(manifest_folder, version, source, screenshots_ref, cpu=cpu, fast_repo=fast_repo)
            if fast_repo:
                subprocess.run(['ostree', f'--repo={repo}', 'init', '--mode=bare-user-only'], check=True)
            subprocess.run(['flatpak', 'remote-add', '--user', '--if-not-exists', 'flathub', FLATHUB], check=True)
            run_flatpak_builder([*bus, 'flatpak-builder', f'--arch={arch}', '--user', '--install-deps-from=flathub', '--disable-rofiles-fuse', '--force-clean', '--default-branch=stable',
                                 '--rebuild-on-sdk-change', f'--state-dir={state_dir}', f'--repo={repo}', str(folder / 'build'), str(manifest)])
        if bundle:
            started = time.monotonic()
            subprocess.run(['flatpak', 'build-bundle', f'--arch={arch}', f'--runtime-repo={FLATHUB}', str(repo), str(destination), FLATPAK_ID, 'stable'],
                           check=True, stdout=subprocess.DEVNULL)
            print(f'flatpak build-bundle: done in {time.monotonic() - started:.1f}s', file=sys.stderr)
        else:
            os.rename(repo, destination)
    return destination


def build_flatpak(tarball, destination, version, work=None, screenshots_ref=None, cpu='x64'):
    tarball = pathlib.Path(tarball).resolve()
    digest = hashlib.sha256(tarball.read_bytes()).hexdigest()
    return build_flatpak_from_source({'path': str(tarball), 'sha256': digest}, destination, version, work=work, screenshots_ref=screenshots_ref, cpu=cpu)


def build_flatpak_from_dir(root, destination, version, work=None, screenshots_ref=None, cpu='x64'):
    root = pathlib.Path(root).resolve()
    return build_flatpak_from_source({'dir': str(root)}, destination, version, work=work, screenshots_ref=screenshots_ref, cpu=cpu)


def export_flatpak_repo_from_dir(root, repo, version, screenshots_ref=None, cpu='x64', fast=False):
    root = pathlib.Path(root).resolve()
    repo = pathlib.Path(repo).absolute()
    repo.parent.mkdir(parents=True, exist_ok=True)
    return build_flatpak_from_source({'dir': str(root)}, repo, version, work=repo.parent, screenshots_ref=screenshots_ref, bundle=False, cpu=cpu, fast_repo=fast)


def build_parallel_bundle(command, repo, destination, arch, scratch):
    encoder = scratch / 'flatpak-xz.so'
    subprocess.run(['cc', '-shared', '-fPIC', HERE / 'flatpak-xz.c', '-llzma', '-o', encoder], check=True)
    ref = f'app/{FLATPAK_ID}/{arch}/stable'
    expected = subprocess.check_output(['ostree', f'--repo={repo}', 'rev-parse', ref])
    subprocess.run(command, check=True, stdout=subprocess.DEVNULL, env=dict(os.environ, LD_PRELOAD=str(encoder)))
    user = scratch / 'user'
    env = dict(os.environ, HOME=str(scratch), FLATPAK_USER_DIR=str(user), XDG_DATA_HOME=str(scratch / 'data'))
    subprocess.run(['flatpak', 'install', '--user', '--bundle', '--noninteractive', '--no-deps', '--no-related', destination],
                   env=env, check=True)
    installed = subprocess.check_output(['flatpak', 'info', '--user', '--show-commit', f'--arch={arch}', FLATPAK_ID, 'stable'], env=env)
    if installed != expected:
        raise ValueError(f'installed {ref} differs from the export')
    subprocess.run(['ostree', f'--repo={user / "repo"}', 'fsck', '--quiet'], check=True)
    print(f'Verified parallel XZ bundle for {ref} at {installed.decode().strip()}', file=sys.stderr)


def bundle_flatpak_repo(repo, destination, cpu='x64'):
    arch = RPM_ARCH[check_cpu(cpu)]
    if shutil.which('flatpak') is None:
        raise ValueError('flatpak is required to bundle the Flatpak (apt install flatpak)')
    repo = pathlib.Path(repo).resolve()
    destination = pathlib.Path(destination).absolute()
    destination.parent.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    command = ['flatpak', 'build-bundle', f'--arch={arch}', f'--runtime-repo={FLATHUB}', str(repo), str(destination), FLATPAK_ID, 'stable']
    if os.environ.get('ARDIA_FLATPAK_PARALLEL_XZ') == '1':
        try:
            with tempfile.TemporaryDirectory(prefix='ardia-bundle-') as scratch:
                build_parallel_bundle(command, repo, destination, arch, pathlib.Path(scratch))
        except (OSError, subprocess.CalledProcessError, ValueError) as error:
            print(f'Parallel XZ unavailable ({error}), retrying with stock flatpak', file=sys.stderr)
            destination.unlink(missing_ok=True)
            subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
    else:
        subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
    print(f'flatpak build-bundle: done in {time.monotonic() - started:.1f}s', file=sys.stderr)
    return destination


def host_mksquashfs(folder):
    machine = platform.machine().lower()
    host_cpu = 'arm64' if machine in ('aarch64', 'arm64') else 'x64'
    host_os = 'darwin' if platform.system().lower() == 'darwin' else 'linux'
    candidate = folder / host_os / host_cpu / 'mksquashfs'
    if candidate.is_file():
        return candidate
    return folder / 'mksquashfs'


def appimage_tools(cache=None, cpu='x64'):
    cpu = check_cpu(cpu)
    cache = pathlib.Path(cache or os.environ.get('ARDIA_APPIMAGE_TOOLS') or pathlib.Path.home() / '.cache/ardia-appimage')
    folder = cache / APPIMAGE_TOOLS['folder']
    tools = {'runtime': folder / f'runtimes/runtime-{cpu}', 'mksquashfs': host_mksquashfs(folder)}
    if all(path.is_file() for path in tools.values()):
        return tools
    cache.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='appimage-tools-', dir=cache) as scratch:
        archive = pathlib.Path(scratch) / 'tools.tar.gz'
        with urllib.request.urlopen(APPIMAGE_TOOLS['url'], timeout=120) as response, archive.open('wb') as handle:
            shutil.copyfileobj(response, handle)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        if digest != APPIMAGE_TOOLS['sha256']:
            raise ValueError(f'the AppImage toolset has sha256 {digest}, not {APPIMAGE_TOOLS["sha256"]}')
        unpacked = pathlib.Path(scratch) / 'unpacked'
        unpacked.mkdir()
        with tarfile.open(archive, 'r:gz') as packed:
            packed.extractall(unpacked, filter='data')
        source = unpacked / APPIMAGE_TOOLS['folder'] if (unpacked / APPIMAGE_TOOLS['folder']).is_dir() else unpacked
        shutil.rmtree(folder, ignore_errors=True)
        shutil.move(str(source), str(folder))
    tools = {'runtime': folder / f'runtimes/runtime-{cpu}', 'mksquashfs': host_mksquashfs(folder)}
    for path in tools.values():
        if not path.is_file():
            raise ValueError(f'the AppImage toolset has no {path.relative_to(folder)}')
        path.chmod(0o755)
    return tools


def mksquashfs_command(mksquashfs, app, destination, offset, fast=False):
    return [str(mksquashfs), str(app), str(destination), '-offset', str(offset), '-all-root', '-noappend', '-no-progress', '-quiet', '-no-xattrs',
            '-no-fragments', '-comp', 'zstd', '-Xcompression-level', str(APPIMAGE_FAST_ZSTD_LEVEL if fast else APPIMAGE_ZSTD_LEVEL), '-b', '1048576']


def build_appimage(root, destination, tools=None, fast=False, cpu='x64'):
    tools = tools or appimage_tools(cpu=cpu)
    runtime_files.check_page_sizes([pathlib.Path(tools['runtime'])], cpu)
    with tempfile.TemporaryDirectory(prefix='ardia-appimage-') as scratch:
        app = pathlib.Path(scratch) / 'AppDir'
        shutil.copytree(root, app, symlinks=True, ignore=shutil.ignore_patterns('install.sh', 'apparmor.d', 'polkit-1'))
        policy = pathlib.Path('share/polkit-1/actions/dev.ardia.linux.policy')
        (app / policy).parent.mkdir(parents=True)
        (app / policy).write_text(without_update_action((root / policy).read_text()))
        (app / policy).chmod(0o644)
        (app / 'lib/ardia/chrome-sandbox').unlink(missing_ok=True)
        (app / 'AppRun').symlink_to('lib/ardia/ardia-launch')
        (app / 'ardia.desktop').write_text(desktop_entry(root / 'share/applications/ardia.desktop', 'AppRun'))
        point_desktop_entries(app / 'share/applications', 'AppRun')
        icon = root / 'share/icons/hicolor/256x256/apps/ardia.png'
        if icon.is_file():
            shutil.copyfile(icon, app / 'ardia.png')
            shutil.copyfile(icon, app / '.DirIcon')
        runtime = pathlib.Path(tools['runtime']).read_bytes()
        subprocess.run(mksquashfs_command(tools['mksquashfs'], app, destination, len(runtime), fast), check=True, stdout=subprocess.DEVNULL)
        with open(destination, 'r+b') as handle:
            handle.write(runtime)
        pathlib.Path(destination).chmod(0o755)
    if pathlib.Path(destination).read_bytes()[8:11] != APPIMAGE_MAGIC:
        raise ValueError(f'{destination} lacks the type 2 AppImage magic')
    return destination


def from_tarball(tarball, version, rpm=None, flatpak=None, screenshots_ref=None, cpu='x64'):
    for path in (rpm, flatpak):
        if path is not None and path.exists():
            raise ValueError(f'refusing to overwrite {path}')
    if rpm is not None:
        with tempfile.TemporaryDirectory(prefix='ardia-tarball-') as scratch:
            with tarfile.open(tarball, 'r:xz') as packed:
                packed.extractall(scratch, filter='tar')
            build_rpm(pathlib.Path(scratch) / 'ardia', rpm, version, cpu=cpu)
            print(rpm)
    if flatpak is not None:
        build_flatpak(tarball, flatpak, version, screenshots_ref=screenshots_ref, cpu=cpu)
        print(flatpak)


def from_dir(root, version, rpm=None, flatpak=None, flatpak_repo=None, screenshots_ref=None, cpu='x64'):
    for path in (rpm, flatpak, flatpak_repo):
        if path is not None and path.exists():
            raise ValueError(f'refusing to overwrite {path}')
    root = pathlib.Path(root).resolve()
    if rpm is not None:
        build_rpm(root, rpm, version, cpu=cpu)
        print(rpm)
    if flatpak is not None:
        build_flatpak_from_dir(root, flatpak, version, screenshots_ref=screenshots_ref, cpu=cpu)
        print(flatpak)
    if flatpak_repo is not None:
        export_flatpak_repo_from_dir(root, flatpak_repo, version, screenshots_ref=screenshots_ref, cpu=cpu)
        print(flatpak_repo)


def release_tarball_url(version, cpu='x64'):
    return f'{DEB_SOURCE}/releases/download/v{version}/Ardia-{version}-linux-{check_cpu(cpu)}.tar.xz'


def main():
    parser = argparse.ArgumentParser(description='Builds the .rpm and the Flatpak, and writes the Flathub manifest.')
    commands = parser.add_subparsers(dest='command', required=True)
    tarball = commands.add_parser('from-tarball', help='build the .rpm and the Flatpak from a release tarball, such as one already published')
    tarball.add_argument('--tarball', type=pathlib.Path, required=True)
    tarball.add_argument('--version', required=True)
    tarball.add_argument('--cpu', choices=VALID_CPUS, default='x64')
    tarball.add_argument('--rpm', type=pathlib.Path)
    tarball.add_argument('--flatpak', type=pathlib.Path)
    tarball.add_argument('--screenshots-ref', help='the tag or full commit the Flatpak screenshot URLs are pinned to (default: v<version>)')
    staged = commands.add_parser('from-dir', help='build the .rpm and the Flatpak or its OSTree repository directly from a staged runtime directory')
    staged.add_argument('--dir', type=pathlib.Path, required=True)
    staged.add_argument('--version', required=True)
    staged.add_argument('--cpu', choices=VALID_CPUS, default='x64')
    staged.add_argument('--rpm', type=pathlib.Path)
    staged.add_argument('--flatpak', type=pathlib.Path)
    staged.add_argument('--flatpak-repo', type=pathlib.Path)
    staged.add_argument('--screenshots-ref', help='the tag or full commit the Flatpak screenshot URLs are pinned to (default: v<version>)')
    bundle = commands.add_parser('bundle-flatpak', help='bundle a Flatpak OSTree repository into a single-file .flatpak bundle')
    bundle.add_argument('--repo', type=pathlib.Path, required=True)
    bundle.add_argument('--destination', type=pathlib.Path, required=True)
    bundle.add_argument('--cpu', choices=VALID_CPUS, default='x64')
    rpm = commands.add_parser('rpm', help='build an .rpm from an installed tree (a folder holding usr/), as the .rpm install test does for its older build')
    rpm.add_argument('--tree', type=pathlib.Path, required=True)
    rpm.add_argument('--version', required=True)
    rpm.add_argument('--destination', type=pathlib.Path, required=True)
    rpm.add_argument('--cpu', choices=VALID_CPUS, default='x64')
    rpm.add_argument('--fast', action='store_true', help='a quickly compressed payload, for tests')
    flathub = commands.add_parser('flathub', help='write dev.ardia.Ardia.json and its metainfo for a published release tarball')
    flathub.add_argument('--version', required=True)
    flathub.add_argument('--sha256', required=True)
    flathub.add_argument('--cpu', choices=VALID_CPUS, default='x64')
    flathub.add_argument('--out', type=pathlib.Path, required=True)
    flathub.add_argument('--screenshots-ref', help='the tag or full commit the screenshot URLs are pinned to (default: v<version>)')
    args = parser.parse_args()
    try:
        if args.command == 'from-tarball':
            from_tarball(args.tarball.resolve(), args.version, args.rpm and args.rpm.resolve(), args.flatpak and args.flatpak.resolve(), args.screenshots_ref, cpu=args.cpu)
        elif args.command == 'from-dir':
            from_dir(args.dir.resolve(), args.version, args.rpm and args.rpm.resolve(), args.flatpak and args.flatpak.resolve(), args.flatpak_repo and args.flatpak_repo.resolve(), args.screenshots_ref, cpu=args.cpu)
        elif args.command == 'bundle-flatpak':
            print(bundle_flatpak_repo(args.repo.resolve(), args.destination.resolve(), cpu=args.cpu))
        elif args.command == 'rpm':
            print(rpmbuild(args.tree.resolve(), args.destination.resolve(), args.version, RPM_FAST_PAYLOAD if args.fast else RPM_PAYLOAD, cpu=args.cpu))
        else:
            print(write_flatpak_manifest(args.out, args.version, {'url': release_tarball_url(args.version, args.cpu), 'sha256': args.sha256}, args.screenshots_ref, bundle=False, cpu=args.cpu))
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
