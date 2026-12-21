#!/usr/bin/env python3
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys


def fingerprint(args):
    index = args.index("-o") + 1
    output = Path(args[index])
    inputs = [args[:index], output.name, args[index + 1:],
              os.getenv("MACOSX_DEPLOYMENT_TARGET"), os.getenv("SDKROOT"), os.getenv("DEVELOPER_DIR")]
    digest = hashlib.sha256(json.dumps(inputs).encode())
    for source in args[index + 1:]:
        digest.update(hashlib.sha256(Path(source).read_bytes()).digest())
    return output, digest.hexdigest()


def prepare(folder):
    folder.mkdir()
    (folder / "xcrun").symlink_to(Path(__file__).resolve())
    app = Path(os.environ["GPUI_TREE"]).resolve() / "crates/ardia-app"
    os.chdir(app)

    def compile_shim(name):
        library = f"libardia_{name}.dylib"
        flags = ["-Xlinker", "-weak_framework", "-Xlinker", "Translation"] if name == "translate" else []
        args = ["swiftc", "-parse-as-library", "-emit-library", "-Xlinker", "-install_name",
                "-Xlinker", f"@rpath/{library}", *flags, "-module-name", "Ardia" + name.title(),
                "-target", os.environ["ARDIA_ARCH"] + "-apple-macos12.0", "-O", "-swift-version", "5",
                "-o", str(folder / library), *sorted(map(str, (app / "swift" / name).glob("*.swift")))]
        output, key = fingerprint(args)
        snapshot = folder / "sources" / name
        snapshot.mkdir(parents=True)
        sources = args[args.index("-o") + 2:]
        copies = [str(shutil.copy2(source, snapshot)) for source in sources]
        subprocess.run(["xcrun", *args[:len(args) - len(sources)], *copies], check=True)
        output.rename(folder / key)

    with ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(compile_shim, ("translate", "popovers")))


def dispatch(folder, args):
    if args[:3] == ["swiftc", "-parse-as-library", "-emit-library"] and "-o" in args[:-1]:
        try:
            output, key = fingerprint(args)
            if os.getenv("ARDIA_SWIFT_SHIMS") and not (folder / key).is_file():
                setup = Path(__file__).resolve().parents[2] / ".github/release/mac-setup.sh"
                subprocess.run(["bash", "-ec", '. "$1"; wait_bg swift', "swift", setup], check=True)
            if (folder / key).is_file():
                shutil.copy2(folder / key, output)
                print(f"Reused {output.name} compiled during cache restore", file=sys.stderr)
                return
        except OSError:
            pass
    shim = folder.resolve()
    os.environ["PATH"] = os.pathsep.join(p for p in os.environ["PATH"].split(os.pathsep) if Path(p).resolve() != shim)
    os.execvp("xcrun", ["xcrun", *args])


if __name__ == "__main__":
    if Path(sys.argv[0]).name == "xcrun":
        dispatch(Path(sys.argv[0]).parent, sys.argv[1:])
    else:
        prepare(Path(sys.argv[1]))
