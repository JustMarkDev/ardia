import argparse
from pathlib import Path
import plistlib
import sys
import tarfile

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "scripts/linux"))
import runtime_files


def runtime(out, platform):
    if platform.startswith("mac-"):
        apps = [app for app in out.glob("*.app") if (app / "Contents/Frameworks/Chromium Framework.framework").exists()]
        if len(apps) != 1:
            raise ValueError(f"expected one instrumented browser app, got {apps}")
        app, = apps
        executable = plistlib.loads((app / "Contents/Info.plist").read_bytes())["CFBundleExecutable"]
        return [app], app / "Contents/MacOS" / executable
    if platform.startswith("win-"):
        files = [out / "chrome.exe", out / "chrome.dll", out / "icudtl.dat", out / "locales"]
        for pattern in ("*.dll", "*.bin", "*.pak", "*.manifest", "chrome_crashpad_handler.exe", "resources"):
            files.extend(out.glob(pattern))
        return sorted(set(files)), out / "chrome.exe"
    files = [out / name for name in runtime_files.REQUIRED]
    files.extend(out / name for name in runtime_files.OPTIONAL if (out / name).exists())
    return files, out / "chrome"


def stage(out, platform, dest):
    os_name, cpu = platform.split("-")
    flags = set((out / "args.gn").read_text().splitlines())
    if not {"chrome_pgo_phase=1", f'target_os="{os_name}"', f'target_cpu="{cpu}"'} <= flags:
        raise ValueError("not a matching phase-one build")
    files, binary = runtime(out, platform)
    if not binary.is_file():
        raise ValueError(f"missing browser {binary}")
    with tarfile.open(dest / "browser.tar", "w") as archive:
        for path in files:
            archive.add(path, arcname=path.name)
    (dest / "binary.txt").write_text(binary.relative_to(out).as_posix() + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path)
    parser.add_argument("platform")
    parser.add_argument("dest", type=Path)
    args = parser.parse_args()
    stage(args.out, args.platform, args.dest)
