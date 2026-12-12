import os
import pathlib
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor


SANITIZERS = [
    "-g",
    "-fsanitize=address,undefined",
    "-fno-sanitize-recover=all",
    "-fno-omit-frame-pointer",
]
WARNINGS = [
    "-std=c++20",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-Wno-unused-parameter",
    "-Wno-unused-private-field",
]
OBJECT_SECONDS = 180
LINK_SECONDS = 180
RUN_SECONDS = 60


def compile_objects(test, directory, sources, includes, optimization):
    flags = [flag for include in includes for flag in ("-I", str(include))]
    objects = [pathlib.Path(directory) / f"{index}-{pathlib.Path(source).stem}.o" for index, source in enumerate(sources)]

    def compile_object(source, output):
        return subprocess.run(
            ["clang++", *WARNINGS, *SANITIZERS, optimization, *flags, "-c", str(source), "-o", str(output)],
            capture_output=True,
            text=True,
            timeout=OBJECT_SECONDS,
        )

    with ThreadPoolExecutor(max_workers=min(len(sources), os.cpu_count() or 1)) as pool:
        compiled = list(pool.map(compile_object, sources, objects))
    for source, result in zip(sources, compiled):
        test.assertEqual(result.returncode, 0, f"{source}\n{result.stderr}")
    return objects


def build(test, directory, sources, includes, optimization):
    objects = compile_objects(test, directory, sources, includes, optimization)
    executable = pathlib.Path(directory) / "scenarios"
    linked = subprocess.run(
        ["clang++", *SANITIZERS, optimization, *map(str, objects), "-o", str(executable)],
        capture_output=True,
        text=True,
        timeout=LINK_SECONDS,
    )
    test.assertEqual(linked.returncode, 0, linked.stderr)
    return executable


def run(test, executable, passed):
    result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=RUN_SECONDS)
    test.assertEqual(result.returncode, 0, result.stdout + result.stderr)
    test.assertIn(passed, result.stdout)


def build_and_run(test, sources, includes, passed, directory=None, optimization="-O0"):
    if directory is not None:
        run(test, build(test, directory, sources, includes, optimization), passed)
        return
    with tempfile.TemporaryDirectory(prefix="ardia-sanitized-scenarios-") as scratch:
        run(test, build(test, scratch, sources, includes, optimization), passed)
