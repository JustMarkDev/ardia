#!/usr/bin/env python3
import importlib.machinery
import importlib.util
import pathlib
import struct
import sys
import unittest

HELP = """Tests check-release-apk's manifest rules, component registrar check and ELF alignment check on aapt2 and
dexdump output and bytes built here, with no SDK and no APK: python3 -I apps/android/scripts/check-release-apk.test.py"""

loader = importlib.machinery.SourceFileLoader("check_release_apk", str(pathlib.Path(__file__).resolve().parent / "check-release-apk"))
spec = importlib.util.spec_from_loader(loader.name, loader)
checker = importlib.util.module_from_spec(spec)
loader.exec_module(checker)

NS = "http://schemas.android.com/apk/res/android"
EXPECTED = {"name": "1.1.0", "code": "101000999"}


def attribute(indent, name, value, resource="0x01010003"):
    shown = f'"{value}" (Raw: "{value}")' if isinstance(value, str) else str(value).lower()
    return f"{' ' * indent}A: {NS}:{name}({resource})={shown}"


def intent_filter(indent, actions, categories=(), schemes=(), hosts=()):
    lines = [f"{' ' * indent}E: intent-filter (line=1)"]
    for kind, names in (("action", actions), ("category", categories)):
        for name in names:
            lines += [f"{' ' * (indent + 4)}E: {kind} (line=1)", attribute(indent + 6, "name", name)]
    for scheme in schemes:
        lines += [f"{' ' * (indent + 4)}E: data (line=1)", attribute(indent + 6, "scheme", scheme, "0x01010027")]
    for host in hosts:
        lines += [f"{' ' * (indent + 4)}E: data (line=1)", attribute(indent + 6, "host", host, "0x01010028")]
    return lines


LAUNCHER = ("android.intent.action.MAIN",), ("android.intent.category.LAUNCHER",)
WEB = ("android.intent.action.VIEW",), ("android.intent.category.DEFAULT", "android.intent.category.BROWSABLE"), ("http", "https")
PUBLISHED_LAUNCHER = "com.ardia.browser.android.MainActivity"


def component(tag, name, filters=(), enabled=None, exported=True, target="com.ardia.android.MainActivity"):
    lines = ["          E: " + tag + " (line=1)", attribute(12, "name", name)]
    if exported is not None:
        lines.append(attribute(12, "exported", exported, "0x01010010"))
    if enabled is not None:
        lines.append(attribute(12, "enabled", enabled, "0x0101000e"))
    if tag == "activity-alias":
        lines.append(attribute(12, "targetActivity", target, "0x01010202"))
    for parts in filters:
        lines += intent_filter(14, *parts)
    return lines


NATIVE = [component("activity", "com.ardia.android.MainActivity", [WEB]), component("activity-alias", PUBLISHED_LAUNCHER, [LAUNCHER])]


def dump(package="com.ardia.browser.android", name="1.1.0", code=101000999, min_sdk=29, label="Ardia", debuggable=None, test_only=None, shell=None, permissions=("android.permission.POST_NOTIFICATIONS",), components=None):
    lines = [
        f"N: android={NS} (line=1)",
        "  E: manifest (line=1)",
        f"    A: {NS}:versionCode(0x0101021b)={code}",
        attribute(4, "versionName", name, "0x0101021c"),
        f'    A: package="{package}" (Raw: "{package}")',
        "      E: uses-sdk (line=2)",
        f"        A: {NS}:minSdkVersion(0x0101020c)={min_sdk}",
    ]
    for permission in permissions:
        lines += ["      E: uses-permission (line=3)", attribute(8, "name", permission)]
    lines += ["      E: application (line=4)", attribute(8, "label", label, "0x01010001")]
    if debuggable is not None:
        lines.append(attribute(8, "debuggable", debuggable, "0x0101000f"))
    if test_only is not None:
        lines.append(attribute(8, "testOnly", test_only, "0x01010272"))
    if shell is not None:
        lines += ["          E: profileable (line=5)", attribute(12, "shell", shell, "0x01010594")]
    for lines_of_component in components if components is not None else NATIVE:
        lines += lines_of_component
    return "\n".join(lines)


def failures(text):
    results, _ = checker.manifest_checks(checker.parse_xmltree(text), EXPECTED)
    return {label for label, _, _, passed in results if not passed}


class ManifestRules(unittest.TestCase):
    def test_the_native_store_manifest_passes(self):
        self.assertEqual(failures(dump()), set())

    def test_a_dev_or_default_package_fails(self):
        self.assertEqual(failures(dump(package="com.ardia.browser.android.dev")), {"the package"})
        self.assertEqual(failures(dump(package="com.shivamhwp.ardiarust")), {"the package"})

    def test_a_version_other_than_the_plan_fails(self):
        self.assertEqual(failures(dump(name="0.2.51-nightly.6", code=2051006)), {"versionName", "versionCode"})

    def test_a_raised_min_sdk_strands_published_phones(self):
        self.assertEqual(failures(dump(min_sdk=31)), {"minSdkVersion"})

    def test_debug_test_only_and_shell_profiling_fail(self):
        self.assertEqual(failures(dump(debuggable=True, test_only=True, shell=True)), {"debuggable", "testOnly", "the shell's profiling"})
        self.assertEqual(failures(dump(debuggable=False, test_only=False, shell=False)), set())

    def test_the_development_label_fails(self):
        self.assertEqual(failures(dump(label="Ardia Rust")), {"the label"})

    def test_missing_notifications_fails_and_the_updater_is_reported(self):
        self.assertEqual(failures(dump(permissions=())), {"POST_NOTIFICATIONS asked for"})
        _, has_updater = checker.manifest_checks(checker.parse_xmltree(dump()), EXPECTED)
        self.assertFalse(has_updater)
        _, has_updater = checker.manifest_checks(checker.parse_xmltree(dump(permissions=("android.permission.POST_NOTIFICATIONS", "android.permission.REQUEST_INSTALL_PACKAGES"))), EXPECTED)
        self.assertTrue(has_updater)

    def test_the_launcher_keeps_the_published_component_name(self):
        renamed = [component("activity", "com.ardia.android.MainActivity", [LAUNCHER, WEB])]
        self.assertEqual(failures(dump(components=renamed)), {"the enabled launcher entries"})
        as_activity = [component("activity", PUBLISHED_LAUNCHER, [LAUNCHER, WEB])]
        self.assertEqual(failures(dump(components=as_activity)), set())

    def test_the_shortcut_alias_is_not_a_launcher(self):
        components = NATIVE + [component("activity-alias", "com.ardia.browser.android.system.ShortcutActivity", exported=False)]
        self.assertEqual(failures(dump(components=components)), set())

    def test_zero_or_two_enabled_launchers_fail(self):
        none = [component("activity", "com.ardia.android.MainActivity", [WEB])]
        self.assertEqual(failures(dump(components=none)), {"the enabled launcher entries"})
        two = NATIVE + [component("activity-alias", "com.ardia.browser.android.icon.Midnight", [LAUNCHER])]
        self.assertEqual(failures(dump(components=two)), {"the enabled launcher entries"})
        disabled_second = NATIVE + [component("activity-alias", "com.ardia.browser.android.icon.Midnight", [LAUNCHER], enabled=False)]
        self.assertEqual(failures(dump(components=disabled_second)), set())
        published_disabled = [component("activity", "com.ardia.android.MainActivity", [WEB]), component("activity-alias", PUBLISHED_LAUNCHER, [LAUNCHER], enabled=False)]
        self.assertEqual(failures(dump(components=published_disabled)), {"the enabled launcher entries"})

    def test_web_links_need_both_schemes_on_any_host(self):
        https_only = [component("activity", "com.ardia.android.MainActivity", [(WEB[0], WEB[1], ("https",))]), NATIVE[1]]
        self.assertEqual(failures(dump(components=https_only)), {"a browsable http and https link filter"})
        one_host = [component("activity", "com.ardia.android.MainActivity", [(WEB[0], WEB[1], WEB[2], ("ardia.dev",))]), NATIVE[1]]
        self.assertEqual(failures(dump(components=one_host)), {"a browsable http and https link filter"})
        unexported = [component("activity", "com.ardia.android.MainActivity", [WEB], exported=False), NATIVE[1]]
        self.assertEqual(failures(dump(components=unexported)), {"a browsable http and https link filter"})

    def test_hex_booleans_read_as_booleans(self):
        text = dump(components=NATIVE + [component("activity-alias", "com.ardia.browser.android.icon.Midnight", [LAUNCHER], enabled=False)])
        self.assertEqual(failures(text.replace("enabled(0x0101000e)=false", "enabled(0x0101000e)=0x0")), set())
        self.assertEqual(failures(text.replace("enabled(0x0101000e)=false", "enabled(0x0101000e)=0xffffffff")), {"the enabled launcher entries"})

    def test_a_dump_without_a_manifest_is_refused(self):
        with self.assertRaises(ValueError):
            checker.parse_xmltree("N: android=x (line=1)\n")


ML_KIT = "com.google.mlkit.common.internal.CommonComponentRegistrar"
SYNC = "com.ardia.android.sync.SyncComponentRegistrar"


def registrar(name, value="com.google.firebase.components.ComponentRegistrar"):
    return ["          E: service (line=1)", attribute(12, "name", "com.google.mlkit.common.internal.MlKitComponentDiscoveryService"), "            E: meta-data (line=1)", attribute(14, "name", "com.google.firebase.components:" + name), attribute(14, "value", value, "0x01010024")]


def dex_class(name, *constructors):
    descriptor = "L" + name.replace(".", "/") + ";"
    lines = ["Class #0            -", f"  Class descriptor  : '{descriptor}'", "  Direct methods    -"]
    for index, signature in enumerate(constructors):
        lines += [f"    #{index}              : (in {descriptor})", "      name          : '<init>'", f"      type          : '{signature}'"]
    lines += ["  Virtual methods   -", f"    #0              : (in {descriptor})", "      name          : 'getComponents'", "      type          : '()V'"]
    return "\n".join(lines)


def registrar_failures(components, dexdump):
    manifest = checker.parse_xmltree(dump(components=NATIVE + components))
    results = checker.registrar_checks(manifest, checker.classes_with_no_argument_constructor(dexdump))
    return {label: actual for label, actual, _, passed in results if not passed}


class ComponentRegistrars(unittest.TestCase):
    def test_kept_registrars_pass(self):
        self.assertEqual(registrar_failures([registrar(ML_KIT), registrar(SYNC)], "\n".join([dex_class(ML_KIT, "()V"), dex_class(SYNC, "(Landroid/content/Context;)V", "()V")])), {})

    def test_a_registrar_r8_left_without_its_constructor_fails(self):
        self.assertEqual(registrar_failures([registrar(ML_KIT)], dex_class(ML_KIT, "(Landroid/content/Context;)V")), {"component registrars without a no-argument constructor": ML_KIT})
        self.assertEqual(registrar_failures([registrar(ML_KIT)], dex_class(ML_KIT)), {"component registrars without a no-argument constructor": ML_KIT})
        self.assertEqual(registrar_failures([registrar(ML_KIT), registrar(SYNC)], dex_class(ML_KIT, "()V")), {"component registrars without a no-argument constructor": SYNC})

    def test_an_unrelated_method_does_not_count_as_the_constructor(self):
        self.assertEqual(registrar_failures([registrar(ML_KIT)], dex_class(ML_KIT, "(I)V")), {"component registrars without a no-argument constructor": ML_KIT})

    def test_a_manifest_without_ml_kits_registrar_fails(self):
        self.assertEqual(registrar_failures([], ""), {"ML Kit's component registrar named in the manifest": "no"})
        self.assertEqual(registrar_failures([registrar(ML_KIT, value="something.Else")], ""), {"ML Kit's component registrar named in the manifest": "no"})


def elf(align):
    header = bytearray(64)
    header[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", header, 0x20, 64)
    struct.pack_into("<HH", header, 0x36, 56, 1)
    segment = bytearray(56)
    struct.pack_into("<I", segment, 0, 1)
    struct.pack_into("<Q", segment, 0x30, align)
    return bytes(header + segment)


class Alignment(unittest.TestCase):
    def test_16_kb_segments_pass_and_4_kb_fail(self):
        self.assertEqual(checker.elf_alignment_problems("lib/arm64-v8a/a.so", elf(16384)), [])
        self.assertEqual(checker.elf_alignment_problems("lib/arm64-v8a/a.so", elf(4096)), ["lib/arm64-v8a/a.so (LOAD aligned to 4096)"])
        self.assertEqual(checker.elf_alignment_problems("lib/x/a.so", b"\x7fELF\x01"), ["lib/x/a.so (not a 64-bit ELF)"])


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] in ("--help", "-h"):
        print(HELP)
        sys.exit(0)
    unittest.main(verbosity=1)
