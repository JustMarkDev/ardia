import argparse
import configparser
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

BUILD = Path(__file__).resolve().parent
MANIFEST = BUILD.parents[1] / "pgo-profiles.json"
PLATFORMS = {f"{os_name}-{cpu}" for os_name in ("linux", "mac", "win") for cpu in ("x64", "arm64")}
INDEXED = bytes.fromhex("ff6c70726f666981")


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate PGO manifest field")
    return fields


def parse(text):
    manifest = json.loads(text, object_pairs_hook=unique_fields)
    if (not isinstance(manifest, dict) or manifest.keys() != {"schema", "profiles"}
            or type(manifest["schema"]) is not int or manifest["schema"] != 1 or not isinstance(manifest["profiles"], list)):
        raise ValueError("invalid PGO manifest")
    pins = {}
    for row in manifest["profiles"]:
        patterns = {"chromium": r"[0-9]+(?:\.[0-9]+){3}", "revision": "[0-9a-f]{40}",
                    "source": "[0-9a-f]{40}", "sha256": "[0-9a-f]{64}"}
        if (not isinstance(row, dict) or row.keys() != {*patterns, "platform", "bytes"}
                or not all(isinstance(row[k], str) and re.fullmatch(pattern, row[k]) for k, pattern in patterns.items())
                or not isinstance(row["platform"], str) or row["platform"] not in PLATFORMS or type(row["bytes"]) is not int or not 8 < row["bytes"] < 2**31):
            raise ValueError("invalid PGO pin")
        key = row["platform"], row["chromium"], row["revision"]
        if key in pins:
            raise ValueError(f"duplicate PGO pin for {key}")
        pins[key] = row
    return pins


def identity(platform):
    pins = configparser.ConfigParser()
    pins.read(BUILD / "helium-pins.ini")
    return platform, pins["chromium"]["version"], pins["chromium"]["commit"]


def digest(path):
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        if stream.read(8) != INDEXED:
            raise ValueError(f"{path} is not an indexed LLVM profile")
        sha.update(INDEXED)
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(block)
    return sha.hexdigest()


def verify(path, pin):
    if path.is_symlink() or path.stat().st_size != pin["bytes"] or digest(path) != pin["sha256"]:
        raise ValueError(f"PGO size or SHA-256 mismatch for {path}")


def asset(pin):
    return f"ardia-{pin['platform']}-{pin['sha256']}.profdata"


def resolve(pin, cache):
    path = cache / asset(pin)
    if not path.is_absolute() or re.search(r'["\\$`\r\n]', str(path)):
        raise ValueError(f"unsafe GN profile path {path}")
    if not path.exists():
        cache.mkdir(parents=True, exist_ok=True)
        url = f"https://github.com/ardia-browser/ardia/releases/download/pgo-{pin['source']}/{path.name}"
        with tempfile.TemporaryDirectory(dir=cache) as tmp:
            staged = Path(tmp) / path.name
            subprocess.run(["curl", "--fail", "--location", "--proto", "=https", "--retry", "3", "--max-time", "900",
                            "--max-filesize", str(pin["bytes"]), "--output", str(staged), url], check=True)
            verify(staged, pin)
            staged.replace(path)
    verify(path, pin)
    return path


def candidate(pins, key, source, profile):
    platform, version, revision = key
    row = dict(platform=platform, chromium=version, revision=revision, source=source,
               sha256=digest(profile), bytes=profile.stat().st_size)
    pins = {**pins, key: row}
    text = json.dumps({"schema": 1, "profiles": [pins[k] for k in sorted(pins)]}, indent=2) + "\n"
    verify(profile, parse(text)[key])
    target = profile.with_name(asset(row))
    profile.rename(target)
    (target.parent / MANIFEST.name).write_text(text)
    print(f"Asset for pgo-{source}: {target.name}\n\n```json\n{text}```")


def checkout_revision(src):
    return subprocess.check_output(["git", "-C", src, "rev-parse", "HEAD"], text=True).strip()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("resolve", "candidate", "check", "verify"))
    parser.add_argument("platform", choices=sorted(PLATFORMS))
    parser.add_argument("path", type=Path)
    parser.add_argument("ref")
    args = parser.parse_args()
    pins = parse(MANIFEST.read_text())
    key = identity(args.platform)
    _, version, revision = key
    if args.command == "check":
        head = checkout_revision(args.path)
        if head != revision or args.ref not in ("pinned", version, "refs/tags/" + version, revision):
            parser.error(f"requested {args.ref}, tree is {head}, checkout requires {version} ({revision})")
    elif args.command == "candidate":
        candidate(pins, key, args.ref, args.path)
    elif args.command == "verify":
        pin = parse((args.path / MANIFEST.name).read_text())[key]
        if pin["source"] != args.ref or list(args.path.glob("*.profdata")) != [args.path / asset(pin)]:
            parser.error("unexpected profile or source revision")
        verify(args.path / asset(pin), pin)
    elif args.ref == version and key in pins and (args.path / ".git").exists():
        if checkout_revision(args.path) == revision:
            print(resolve(pins[key], args.path / "chrome/build/pgo_profiles"))


if __name__ == "__main__":
    main()
