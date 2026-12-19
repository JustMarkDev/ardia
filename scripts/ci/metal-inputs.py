import argparse
import hashlib
import json
import os
from pathlib import Path
import sys

ROOT = Path(".")
APPLE = Path("third_party/gpui/gpui_apple")
FILES = (
    "Cargo.toml", "build.rs", "src/fast/rounded_clip_shader.rs", "src/shaders.metal",
    "src/metal_renderer.rs", "../gpui/src/scene.rs", "../gpui/src/geometry.rs",
    "../gpui/src/color.rs", "../gpui/src/window.rs", "../gpui/src/platform.rs",
)
ENV = ("XCODE", "SDKROOT", "DEVELOPER_DIR")


def shader_pairs(build):
    for pattern in ("gpui_apple/*/out", "gpui_apple-*/out"):
        for folder in build.glob(pattern):
            yield folder, (folder / "shaders.metallib", folder / "shaders.stamp")


def complete(pair):
    return all(path.is_file() and path.stat().st_size for path in pair)


def digest(stamp, root, profile):
    if not os.environ.get("XCODE"):
        return None
    build = stamp.parent / profile / "build"
    outputs = {}
    for folder, pair in shader_pairs(build):
        if any(path.exists() for path in pair):
            if not complete(pair):
                return None
            outputs[str(folder.relative_to(build))] = [hashlib.sha256(path.read_bytes()).hexdigest() for path in pair]
    if not outputs:
        return None
    paths = [Path("Cargo.lock"), Path("rust-toolchain.toml"), *(APPLE / name for name in FILES)]
    files = {str(path): hashlib.sha256((root / path).read_bytes()).hexdigest() for path in paths}
    inputs = [files, {name: os.getenv(name) for name in ENV}, outputs]
    return hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()


def main(command, stamp, root=None, profile=Path("debug")):
    root = root or ROOT
    if command not in ("record", "verify", "cached"):
        raise SystemExit("expected record, verify or cached")
    try:
        if command == "cached":
            build = stamp.parent / profile / "build"
            if os.environ.get("XCODE") and any(complete(pair) for _, pair in shader_pairs(build)):
                print("Found cached GPUI Metal shaders, deferring toolchain setup")
                return 0
            return 1
        if command == "record":
            stamp.unlink(missing_ok=True)
            value = digest(stamp, root, profile)
            if value:
                stamp.write_bytes((value + "\n").encode())
            return 0
        if stamp.is_file():
            value = digest(stamp, root, profile)
            if value and stamp.read_bytes() == (value + "\n").encode():
                print("Reusing cached GPUI Metal shaders")
                return 0
    except OSError as error:
        print(f"Cannot verify cached Metal shaders: {error}", file=sys.stderr)
        if command == "record":
            stamp.unlink(missing_ok=True)
            return 0
    return 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("record", "verify", "cached"))
    parser.add_argument("stamp", type=Path)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--profile", type=Path, default=Path("debug"))
    args = parser.parse_args()
    if args.profile.is_absolute() or ".." in args.profile.parts:
        parser.error("--profile must be relative to the target directory")
    sys.exit(main(**vars(args)))
