import importlib.util
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCRIPT = Path(__file__).with_name("mobile-lock-hash.py")
SPEC = importlib.util.spec_from_file_location("mobile_lock_hash", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


SAMPLE_LOCK = """version = 4

[[package]]
name = "ardia-mobile"
version = "0.3.0"
dependencies = [
 "base64 0.22.1",
 "shared-dep",
]

[[package]]
name = "ardia-app"
version = "0.3.0"
dependencies = [
 "base64 0.23.1",
 "desktop-only",
]

[[package]]
name = "base64"
version = "0.22.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaa111"

[[package]]
name = "base64"
version = "0.23.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bbb222"

[[package]]
name = "shared-dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ccc333"
dependencies = [
 "leaf-dep",
]

[[package]]
name = "leaf-dep"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ddd444"

[[package]]
name = "desktop-only"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "eee555"
"""

SAMPLE_MANIFEST = """[workspace]
resolver = "2"
members = ["crates/ardia-mobile", "crates/ardia-app"]

[workspace.package]
edition = "2024"

[workspace.lints.clippy]
perf = { level = "deny", priority = -1 }

[workspace.dependencies]
base64 = { version = "0.22", features = ["alloc"] }
desktop-only = "2.0"

[patch."https://github.com/example/desktop"]
desktop-only = { path = "third_party/desktop-only" }

[profile.mobile]
inherits = "release"
opt-level = "s"

[profile.mobile-ci]
inherits = "mobile"
opt-level = 1

[profile.dev-fast]
inherits = "dev"
opt-level = 0

[profile.test.package.ardia-app]
opt-level = 2

[profile.test.package.ardia-mobile]
opt-level = 1
"""

SAMPLE_TOOLCHAIN = """[toolchain]
channel = "1.100.0"
components = ["rustfmt", "clippy"]
"""


class MobileLockHashTest(unittest.TestCase):
    def test_desktop_lock_churn_does_not_change_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        edited_desktop = SAMPLE_LOCK.replace('version = "2.0.0"', 'version = "2.1.0"').replace("eee555", "fff666")
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                edited_desktop, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )

    def test_removing_desktop_duplicate_version_keeps_canonical_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        deduped = """version = 4

[[package]]
name = "ardia-mobile"
version = "0.3.0"
dependencies = [
 "base64",
 "shared-dep",
]

[[package]]
name = "base64"
version = "0.22.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaa111"

[[package]]
name = "shared-dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ccc333"
dependencies = [
 "leaf-dep",
]

[[package]]
name = "leaf-dep"
version = "0.5.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "ddd444"
"""
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                deduped, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )

    def test_transitive_mobile_dep_change_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        bumped_leaf = SAMPLE_LOCK.replace('version = "0.5.0"', 'version = "0.5.1"')
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                bumped_leaf, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )
        bumped_checksum = SAMPLE_LOCK.replace("ddd444", "ddd999")
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                bumped_checksum, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )

    def test_manifest_desktop_edits_ignored_and_mobile_edits_detected(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        desktop_manifest = (
            SAMPLE_MANIFEST
            .replace('members = ["crates/ardia-mobile", "crates/ardia-app"]', 'members = ["crates/ardia-mobile", "crates/ardia-app", "crates/ardia-extra"]')
            .replace('desktop-only = "2.0"', 'desktop-only = "3.0"')
            .replace('[profile.dev-fast]\ninherits = "dev"\nopt-level = 0', '[profile.dev-fast]\ninherits = "dev"\nopt-level = 1')
            .replace('[profile.test.package.ardia-app]\nopt-level = 2', '[profile.test.package.ardia-app]\nopt-level = 3')
        )
        self.assertEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, desktop_manifest, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )
        for changed in (
            SAMPLE_MANIFEST.replace('features = ["alloc"]', 'features = ["alloc", "std"]'),
            SAMPLE_MANIFEST.replace('[profile.mobile-ci]\ninherits = "mobile"\nopt-level = 1', '[profile.mobile-ci]\ninherits = "mobile"\nopt-level = 2'),
            SAMPLE_MANIFEST.replace('perf = { level = "deny", priority = -1 }', 'perf = { level = "warn", priority = -1 }'),
            SAMPLE_MANIFEST.replace('edition = "2024"', 'edition = "2021"'),
        ):
            self.assertNotEqual(
                base,
                MODULE.compute_mobile_lock_hash(
                    SAMPLE_LOCK, changed, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
                ),
            )

    def test_toolchain_change_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        bumped = SAMPLE_TOOLCHAIN.replace("1.100.0", "1.101.0")
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, SAMPLE_MANIFEST, bumped, roots=("ardia-mobile",)
            ),
        )

    def test_missing_root_raises(self):
        with self.assertRaisesRegex(ValueError, "missing root crates"):
            MODULE.compute_mobile_lock_hash(SAMPLE_LOCK, roots=("no-such-crate",))

    def test_repo_head_hash_and_fallback_parser_parity(self):
        lock_text = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        manifest_text = (REPO / "Cargo.toml").read_text(encoding="utf-8")
        toolchain_text = (REPO / "rust-toolchain.toml").read_text(encoding="utf-8")
        default_hash = MODULE.compute_mobile_lock_hash(lock_text, manifest_text, toolchain_text)
        fallback_hash = MODULE.compute_mobile_lock_hash(
            lock_text, manifest_text, toolchain_text, use_fallback=True
        )
        self.assertEqual(default_hash, fallback_hash)
        self.assertRegex(default_hash, r"^[0-9a-f]{64}$")
        packages, names = MODULE.closure_packages(MODULE.parse_toml(lock_text))
        self.assertIn("ardia-mobile", names)
        self.assertIn("ardia-uniffi-bindgen", names)
        self.assertNotIn("ardia-app", names)
        self.assertNotIn("gpui", names)
        self.assertGreater(len(packages), 100)

    def test_mobile_root_crates_cover_workflow_crate_paths(self):
        workflow_text = (REPO / ".github/workflows/mobile-core.yml").read_text(encoding="utf-8")
        dirs = sorted(set(re.findall(r"(?:crates|packages/core-rs/crates)/([a-z0-9-]+)/\*\*", workflow_text)))
        self.assertGreaterEqual(len(dirs), 10)
        for rel in dirs:
            candidates = [REPO / "crates" / rel / "Cargo.toml", REPO / "packages/core-rs/crates" / rel / "Cargo.toml"]
            manifest = next(path for path in candidates if path.is_file())
            parsed = MODULE.parse_toml(manifest.read_text(encoding="utf-8"))
            crate_name = parsed["package"]["name"]
            self.assertIn(crate_name, MODULE.MOBILE_ROOT_CRATES, f"{manifest} crate {crate_name} missing from MOBILE_ROOT_CRATES")

    def test_mobile_local_closure_covered_by_all_mobile_workflows_and_build_core(self):
        lock_text = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        packages, _ = MODULE.closure_packages(MODULE.parse_toml(lock_text), roots=("ardia-mobile", "ardia-uniffi-bindgen"))
        local_crates = sorted(pkg["name"] for pkg in packages if not pkg["source"])
        self.assertIn("ardia-flight-recorder", local_crates)
        self.assertIn("ardia-mobile-ux", local_crates)
        mobile_core = (REPO / ".github/workflows/mobile-core.yml").read_text(encoding="utf-8")
        ios_release = (REPO / ".github/workflows/ios-release.yml").read_text(encoding="utf-8")
        android_release = (REPO / ".github/workflows/android-release.yml").read_text(encoding="utf-8")
        build_core = (REPO / "scripts/mobile/build-core.sh").read_text(encoding="utf-8")
        for crate_name in local_crates:
            self.assertIn(crate_name, MODULE.MOBILE_ROOT_CRATES)
            if (REPO / "crates" / crate_name / "Cargo.toml").is_file():
                glob = f"crates/{crate_name}/**"
                self.assertIn(f'- "{glob}"', mobile_core)
                self.assertGreaterEqual(mobile_core.count(f"'{glob}'"), 2, f"{glob} missing from mobile-core.yml prebuilt keys")
                self.assertIn(f"'{glob}'", ios_release)
                self.assertIn(f"'{glob}'", android_release)
                self.assertIn(f"crates/{crate_name}", build_core)
            else:
                self.assertTrue((REPO / "packages/core-rs/crates" / crate_name / "Cargo.toml").is_file(), crate_name)
                self.assertIn(f'- "packages/core-rs/crates/{crate_name}/**"', mobile_core)
                self.assertIn("'packages/core-rs/**'", mobile_core)
                self.assertIn("'packages/core-rs/**'", ios_release)
                self.assertIn("'packages/core-rs/**'", android_release)
                self.assertIn("packages/core-rs", build_core)

    def test_profile_package_wildcard_override_changes_hash(self):
        base = MODULE.compute_mobile_lock_hash(
            SAMPLE_LOCK, SAMPLE_MANIFEST, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
        )
        with_wildcard = SAMPLE_MANIFEST + '\n[profile.mobile-ci.package."*"]\nopt-level = 1\n'
        self.assertNotEqual(
            base,
            MODULE.compute_mobile_lock_hash(
                SAMPLE_LOCK, with_wildcard, SAMPLE_TOOLCHAIN, roots=("ardia-mobile",)
            ),
        )

    def test_cli_works_on_files_and_git_rev(self):
        file_out = subprocess.check_output(
            [sys.executable, "-IB", str(SCRIPT)], cwd=REPO, text=True
        ).strip()
        rev_out = subprocess.check_output(
            [sys.executable, "-IB", str(SCRIPT), "--rev", "HEAD"], cwd=REPO, text=True
        ).strip()
        self.assertEqual(file_out, rev_out)
        with tempfile.TemporaryDirectory() as tmp:
            lock_path = Path(tmp) / "Cargo.lock"
            lock_path.write_text(SAMPLE_LOCK, encoding="utf-8")
            cli_out = subprocess.check_output(
                [
                    sys.executable,
                    "-IB",
                    str(SCRIPT),
                    "--lock",
                    str(lock_path),
                    "--manifest",
                    "",
                    "--toolchain",
                    "",
                    "--roots",
                    "ardia-mobile",
                ],
                text=True,
            ).strip()
            expected = MODULE.compute_mobile_lock_hash(SAMPLE_LOCK, roots=("ardia-mobile",))
            self.assertEqual(cli_out, expected)


if __name__ == "__main__":
    unittest.main()
