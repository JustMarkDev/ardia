import hashlib
import importlib.util
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ENGINE = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ENGINE))
import series_base  # noqa: E402

spec = importlib.util.spec_from_file_location("series_zero_fuzz", ENGINE / "series-zero-fuzz.py")
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)

HARNESS = pathlib.Path(__file__).resolve().parent / "spellcheck_dictionary"
HELPER = "components/helium_services/helium_services_helpers.cc"
SERVICE = "chrome/browser/spellchecker/spellcheck_service.cc"
DELEGATE = "chrome/browser/extensions/api/language_settings_private/language_settings_private_delegate.cc"
SPELLCHECK_PATCH = "chromium-spellcheck-dictionary-downloads.patch"
HELPER_FUNCTIONS = (
    "GURL GetDummyURL(",
    "bool ShouldAccessServices(",
    "bool ShouldAccessDictionaryService(",
    "GURL GetSpellcheckURL(",
)
SERVICE_FUNCTIONS = (
    "SpellcheckService::~SpellcheckService(",
    "void SpellcheckService::LoadDictionaries(",
)
DELEGATE_FUNCTIONS = (
    "std::vector<language_settings_private::SpellcheckDictionaryStatus>\n"
    "LanguageSettingsPrivateDelegate::GetHunspellDictionaryStatuses(",
    "void LanguageSettingsPrivateDelegate::OnHunspellDictionaryInitialized(",
    "void LanguageSettingsPrivateDelegate::OnHunspellDictionaryDownloadBegin(",
    "void LanguageSettingsPrivateDelegate::OnHunspellDictionaryDownloadSuccess(",
    "void LanguageSettingsPrivateDelegate::OnHunspellDictionaryDownloadFailure(",
    "void LanguageSettingsPrivateDelegate::RefreshDictionaries(",
    "const LanguageSettingsPrivateDelegate::WeakDictionaries&\n"
    "LanguageSettingsPrivateDelegate::GetHunspellDictionaries(",
    "void LanguageSettingsPrivateDelegate::\n"
    "    StartOrStopListeningForSpellcheckChanges(",
    "void LanguageSettingsPrivateDelegate::RetryDownloadHunspellDictionary(",
    "void LanguageSettingsPrivateDelegate::OnSpellcheckDictionariesChanged(",
    "void LanguageSettingsPrivateDelegate::RemoveDictionaryObservers(",
)
DEFERRED_HELPER_HEADER = "absl::flat_hash_set<const SpellcheckService*>&"
WARNINGS = ["-Wall", "-Wextra", "-Werror", "-Wno-unused-function", "-Wno-unused-parameter"]
SANITIZERS = ["-g", "-O2", "-fsanitize=address,undefined", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer"]


def compiler():
    return shutil.which("clang++") or shutil.which("g++")


def matches_signature(lines, index, signature):
    parts = signature.splitlines()
    if index + len(parts) > len(lines):
        return False
    return all(lines[index + offset] == part for offset, part in enumerate(parts[:-1])) and lines[
        index + len(parts) - 1
    ].startswith(parts[-1])


def extract_functions(source, signatures, label, optional_prefix=None):
    functions, found, body = [], set(), None
    lines = source.splitlines()
    index = 0
    while index < len(lines):
        line = lines[index]
        if body is None:
            if optional_prefix and line == optional_prefix:
                body = [line]
                index += 1
                continue
            signature = next((name for name in signatures if matches_signature(lines, index, name)), None)
            if signature:
                found.add(signature)
                body = [line]
            index += 1
            continue
        body.append(line)
        if line == "}":
            functions.append("\n".join(body))
            body = None
        index += 1
    missing = [name for name in signatures if name not in found]
    if missing or body is not None:
        raise AssertionError(f"{label}: can't find whole functions {missing or [body[0]]}")
    return "\n\n".join(functions) + "\n"


def extract_enable_observer(source):
    lines = source.splitlines()
    for index in range(len(lines) - 1):
        if lines[index] == "  pref_change_registrar_.Add(" and lines[index + 1].strip() == "spellcheck::prefs::kSpellCheckEnable,":
            block = [lines[index]]
            depth = lines[index].count("(") - lines[index].count(")")
            cursor = index + 1
            while cursor < len(lines) and depth > 0:
                block.append(lines[cursor])
                depth += lines[cursor].count("(") - lines[cursor].count(")")
                cursor += 1
            if depth != 0:
                raise AssertionError(f"{SERVICE}: unbalanced pref_change_registrar_.Add for kSpellCheckEnable")
            return "void SpellcheckService::RegisterEnableObserverForTest() {\n" + "\n".join(block) + "\n}\n"
    raise AssertionError(f"{SERVICE}: can't find kSpellCheckEnable pref_change_registrar_.Add")


def extract_service_units(source):
    return (
        extract_functions(source, SERVICE_FUNCTIONS, SERVICE, optional_prefix=DEFERRED_HELPER_HEADER)
        + "\n"
        + extract_enable_observer(source)
    )


def read_member(tarball, path):
    manifest = series_base.read_manifest(tarball)
    want = manifest["files"].get(path)
    if want is None:
        raise AssertionError(f"{tarball} doesn't hold {path}: {checker.REPACK}")
    with series_base.open_archive(tarball) as tar:
        for member in series_base.members(tar, tarball):
            if member.name == series_base.FILES_ROOT + path and member.isfile():
                data = tar.extractfile(member).read(member.size)
                if hashlib.sha256(data).hexdigest() != want.get("sha256"):
                    raise AssertionError(f"{tarball}: {path} doesn't match its manifest's sha256")
                return data
    raise AssertionError(f"{tarball}: its manifest lists {path}, but it doesn't hold it")


def patch_for_file(patch_path, rel_path, scratch, index):
    text = pathlib.Path(patch_path).read_text(encoding="utf-8", errors="surrogateescape")
    parts = [
        "".join(entry["header"] + [line for hunk in entry["hunks"] for line in hunk])
        for entry in series_base.split_hunks(text)
        if entry["path"] == rel_path
    ]
    out = scratch / f"step-{index}.patch"
    out.write_text("".join(parts), encoding="utf-8", errors="surrogateescape")
    return out


def patched_file_versions(platform, rel_path, scratch):
    ident = series_base.identity(platform)
    row = series_base.find_row(ident)
    if row is None:
        raise AssertionError(checker.stale_message(ident))
    tarball = checker.fetch(row, series_base.default_cache(), checker.DEFAULT_REPO)
    tree = scratch / f"{platform}-{rel_path.replace('/', '_')}"
    (tree / rel_path).parent.mkdir(parents=True)
    (tree / rel_path).write_bytes(read_member(tarball, rel_path))
    steps = series_base.load_series().read_series(platform)
    touching = [step for step in steps if rel_path in (path for path, _ in step.paths())]
    before = None
    for index, step in enumerate(touching):
        if step.kind != "chromium":
            raise AssertionError(f"{step.name} writes {rel_path} as a layer; this test reads only patches")
        if step.name == SPELLCHECK_PATCH:
            before = (tree / rel_path).read_text()
        scoped = patch_for_file(step.patch, rel_path, scratch, index)
        problems, offsets = checker.apply_strict(str(scoped), str(tree))
        if problems or (step.name == SPELLCHECK_PATCH and offsets):
            raise AssertionError(f"{step.name} doesn't apply cleanly to {platform}'s base: {problems or offsets}")
    return before, (tree / rel_path).read_text(), [step.name for step in touching]


def build_and_run(test, before_helper, after_helper, before_service, after_service, before_delegate, after_delegate, directory):
    generated = directory / "generated"
    generated.mkdir()
    (generated / "before.inc").write_text(extract_functions(before_helper, HELPER_FUNCTIONS, HELPER))
    (generated / "after.inc").write_text(extract_functions(after_helper, HELPER_FUNCTIONS, HELPER))
    (generated / "service_before.inc").write_text(extract_service_units(before_service))
    (generated / "service_after.inc").write_text(extract_service_units(after_service))
    (generated / "delegate_before.inc").write_text(extract_functions(before_delegate, DELEGATE_FUNCTIONS, DELEGATE))
    (generated / "delegate_after.inc").write_text(extract_functions(after_delegate, DELEGATE_FUNCTIONS, DELEGATE))
    executable = directory / "spellcheck_dictionary"
    compiled = subprocess.run(
        [compiler(), "-std=c++20", *WARNINGS, *SANITIZERS, "-I", str(HARNESS), "-I", str(generated),
         str(HARNESS / "harness.cc"), "-o", str(executable)],
        capture_output=True, text=True, timeout=300)
    test.assertEqual(compiled.returncode, 0, compiled.stderr)
    result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=300)
    test.assertEqual(result.returncode, 0, result.stdout + result.stderr)
    test.assertIn("spellcheck dictionary: ", result.stdout)
    return result.stdout


class SpellcheckDictionaryDownloadTests(unittest.TestCase):
    def test_patch_applies_only_to_linux_and_windows(self):
        series = series_base.load_series()
        linux_steps = [step.name for step in series.read_series("linux")]
        win_steps = [step.name for step in series.read_series("win")]
        mac_steps = [step.name for step in series.read_series("mac")]
        self.assertIn(SPELLCHECK_PATCH, linux_steps)
        self.assertIn(SPELLCHECK_PATCH, win_steps)
        self.assertNotIn(SPELLCHECK_PATCH, mac_steps)

    def test_spellcheck_url_and_reenable_reload_fail_on_revert(self):
        if compiler() is None:
            self.fail("clang++ or g++ is required to build the spellcheck dictionary harness")
        with tempfile.TemporaryDirectory(prefix="ardia-spellcheck-dict-") as scratch:
            scratch = pathlib.Path(scratch)
            before_helper, after_helper, helper_touching = patched_file_versions("linux", HELPER, scratch)
            before_service, after_service, service_touching = patched_file_versions("linux", SERVICE, scratch)
            before_delegate, after_delegate, delegate_touching = patched_file_versions("linux", DELEGATE, scratch)
            self.assertIn(SPELLCHECK_PATCH, helper_touching)
            self.assertIn(SPELLCHECK_PATCH, service_touching)
            self.assertIn(SPELLCHECK_PATCH, delegate_touching)
            self.assertIsNotNone(before_helper)
            self.assertIsNotNone(before_service)
            self.assertIsNotNone(before_delegate)
            self.assertNotEqual(before_helper, after_helper)
            self.assertNotEqual(before_service, after_service)
            self.assertNotEqual(before_delegate, after_delegate)
            build_dir = scratch / "build"
            build_dir.mkdir()
            build_and_run(
                self,
                before_helper,
                after_helper,
                before_service,
                after_service,
                before_delegate,
                after_delegate,
                build_dir,
            )


if __name__ == "__main__":
    unittest.main()
