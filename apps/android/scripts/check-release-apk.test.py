#!/usr/bin/env python3
import importlib.machinery
import importlib.util
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

HELP = """Tests check-release-apk's manifest rules, component registrar and WorkManager checks and ELF alignment check on aapt2 and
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
NOTIFICATIONS = "android.permission.POST_NOTIFICATIONS"
PASSKEY_ORIGIN = "android.permission.CREDENTIAL_MANAGER_SET_ORIGIN"
REQUIRED_PERMISSIONS = (NOTIFICATIONS, PASSKEY_ORIGIN)


def dump(package="com.ardia.browser.android", name="1.1.0", code=101000999, min_sdk=29, label="Ardia", debuggable=None, test_only=None, shell=None, permissions=REQUIRED_PERMISSIONS, components=None):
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

    def test_missing_passkey_origin_permission_fails(self):
        self.assertEqual(failures(dump(permissions=(NOTIFICATIONS,))), {"CREDENTIAL_MANAGER_SET_ORIGIN asked for"})

    def test_missing_notifications_fails_and_the_updater_is_reported(self):
        self.assertEqual(failures(dump(permissions=(PASSKEY_ORIGIN,))), {"POST_NOTIFICATIONS asked for"})
        _, has_updater = checker.manifest_checks(checker.parse_xmltree(dump()), EXPECTED)
        self.assertFalse(has_updater)
        _, has_updater = checker.manifest_checks(checker.parse_xmltree(dump(permissions=REQUIRED_PERMISSIONS + ("android.permission.REQUEST_INSTALL_PACKAGES",))), EXPECTED)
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


INITIALIZER = "androidx.work.WorkManagerInitializer"
REFLECTED = ["androidx.work.ArrayCreatingInputMerger", "androidx.work.OverwritingInputMerger", "androidx.work.impl.WorkDatabase_Impl"]
REGISTERED = "WorkManager's initializer registered with App Startup"
LOST = "Room and WorkManager classes without a no-argument constructor"


def initializer(name=INITIALIZER, tag="provider", owner="androidx.startup.InitializationProvider", value="androidx.startup", enabled=None):
    lines = [f"          E: {tag} (line=1)", attribute(12, "name", owner)]
    if enabled is not None:
        lines.append(attribute(12, "enabled", enabled, "0x0101000e"))
    return lines + ["            E: meta-data (line=1)", attribute(14, "name", name), attribute(14, "value", value, "0x01010024")]


def work_manager_failures(dexdump, components=None):
    manifest = checker.parse_xmltree(dump(components=NATIVE + (components if components is not None else [initializer()])))
    results = checker.work_manager_checks(manifest, checker.classes_with_no_argument_constructor(dexdump))
    return {label: actual for label, actual, _, passed in results if not passed}


class WorkManagerConstructors(unittest.TestCase):
    def test_kept_constructors_pass(self):
        self.assertEqual(work_manager_failures("\n".join(dex_class(name, "()V") for name in REFLECTED)), {})

    def test_each_stripped_constructor_or_class_fails_by_name(self):
        for lost in REFLECTED:
            others = [dex_class(name, "()V") for name in REFLECTED if name != lost]
            for left in ([], [dex_class(lost)], [dex_class(lost, "(I)V")]):
                self.assertEqual(work_manager_failures("\n".join(others + left)), {LOST: lost})
        self.assertEqual(work_manager_failures(""), {LOST: ", ".join(REFLECTED)})

    def test_a_manifest_that_never_starts_work_manager_fails(self):
        kept = "\n".join(dex_class(name, "()V") for name in REFLECTED)
        misplaced = [
            [],
            [initializer("androidx.emoji2.text.EmojiCompatInitializer")],
            [initializer(owner="androidx.core.content.FileProvider")],
            [initializer(tag="service")],
            [initializer(value="androidx.work")],
            [initializer(enabled=False)],
            [["          E: meta-data (line=1)", attribute(12, "name", INITIALIZER), attribute(12, "value", "androidx.startup", "0x01010024")]],
        ]
        for components in misplaced:
            self.assertEqual(work_manager_failures(kept, components), {REGISTERED: "no"}, components)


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


def encode_varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def encode_len(field, payload):
    return encode_varint((field << 3) | 2) + encode_varint(len(payload)) + payload


def encode_attr(name, value=None, int_val=None, bool_val=None):
    parts = [encode_len(2, name.encode("utf-8"))]
    if value is not None:
        parts.append(encode_len(3, value.encode("utf-8")))
    if int_val is not None:
        prim = encode_varint((6 << 3) | 0) + encode_varint(int_val)
        parts.append(encode_len(6, encode_len(7, prim)))
    if bool_val is not None:
        prim = encode_varint((8 << 3) | 0) + encode_varint(1 if bool_val else 0)
        parts.append(encode_len(6, encode_len(7, prim)))
    return b"".join(parts)


def encode_node(tag, attrs=(), children=()):
    parts = [encode_len(3, tag.encode("utf-8"))]
    for attr in attrs:
        parts.append(encode_len(4, attr))
    for child in children:
        parts.append(encode_len(5, child))
    return encode_len(1, b"".join(parts))


class PlayBundleRules(unittest.TestCase):
    def test_updater_verdict_modes(self):
        self.assertTrue(checker.updater_verdict(True, "required")[0])
        self.assertFalse(checker.updater_verdict(False, "required")[0])
        self.assertTrue(checker.updater_verdict(False, "optional")[0])
        self.assertTrue(checker.updater_verdict(False, "forbidden")[0])
        self.assertFalse(checker.updater_verdict(True, "forbidden")[0])

    def test_proto_manifest_decodes_for_play_aab(self):
        web_filter = encode_node("intent-filter", children=(
            encode_node("action", (encode_attr("name", "android.intent.action.VIEW"),)),
            encode_node("category", (encode_attr("name", "android.intent.category.BROWSABLE"),)),
            encode_node("data", (encode_attr("scheme", "http"),)),
            encode_node("data", (encode_attr("scheme", "https"),)),
        ))
        launcher_filter = encode_node("intent-filter", children=(
            encode_node("action", (encode_attr("name", "android.intent.action.MAIN"),)),
            encode_node("category", (encode_attr("name", "android.intent.category.LAUNCHER"),)),
        ))
        manifest_bytes = encode_node("manifest", attrs=(
            encode_attr("package", "com.ardia.browser.android"),
            encode_attr("versionName", "1.1.0"),
            encode_attr("versionCode", int_val=101000999),
        ), children=(
            encode_node("uses-sdk", (encode_attr("minSdkVersion", int_val=29),)),
            encode_node("uses-permission", (encode_attr("name", NOTIFICATIONS),)),
            encode_node("uses-permission", (encode_attr("name", PASSKEY_ORIGIN),)),
            encode_node("application", (encode_attr("label", "Ardia"), encode_attr("debuggable", bool_val=False)), (
                encode_node("activity", (encode_attr("name", "com.ardia.android.MainActivity"), encode_attr("exported", bool_val=True)), (web_filter,)),
                encode_node("activity-alias", (encode_attr("name", PUBLISHED_LAUNCHER), encode_attr("exported", bool_val=True)), (launcher_filter,)),
            )),
        ))
        manifest = checker.parse_proto_manifest(manifest_bytes)
        results, has_updater = checker.manifest_checks(manifest, EXPECTED)
        self.assertEqual({label for label, _, _, passed in results if not passed}, set())
        self.assertFalse(has_updater)

    def test_proto_string_resources_extracts_build_stamps(self):
        def string_entry(name, value):
            str_msg = encode_len(1, value.encode("utf-8"))
            item_msg = encode_len(2, str_msg)
            val_msg = encode_len(4, item_msg)
            cv_msg = encode_len(2, val_msg)
            return encode_len(2, name.encode("utf-8")) + encode_len(6, cv_msg)

        type_msg = encode_len(2, b"string") + encode_len(3, string_entry("ardia_build_commit", "a" * 40)) + encode_len(3, string_entry("ardia_release_version", "1.1.0"))
        pkg_msg = encode_len(3, type_msg)
        table_bytes = encode_len(2, pkg_msg)
        parsed = checker.parse_proto_string_resources(table_bytes)
        self.assertEqual(parsed, {"ardia_build_commit": "a" * 40, "ardia_release_version": "1.1.0"})


STUBS = {
    "node": "echo name=1.1.0; echo code=101000999",
    "dexdump": 'cat "$1"',
    "aapt2": 'if [ "$2" = xmltree ]; then unzip -p "$5" AndroidManifest.xml; fi',
}


def proto_initializer(owner="androidx.startup.InitializationProvider"):
    return encode_node("provider", (encode_attr("name", owner),), (encode_node("meta-data", (encode_attr("name", INITIALIZER), encode_attr("value", "androidx.startup"))),))


class WholeArtifacts(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        for place, names in (("sdk/build-tools/37.0.0", ("apksigner", "aapt2", "zipalign", "dexdump")), ("bin", ("node", "jarsigner", "keytool"))):
            (self.root / place).mkdir(parents=True)
            for name in names:
                stub = self.root / place / name
                stub.write_text(f"#!/bin/sh\n{STUBS.get(name, ':')}\n")
                stub.chmod(0o755)

    def reported(self, kind, constructors, owner="androidx.startup.InitializationProvider"):
        classes = "\n".join(dex_class(name, "()V") for name in constructors)
        artifact = self.root / f"Ardia.{kind}"
        with zipfile.ZipFile(artifact, "w") as archive:
            if kind == "apk":
                archive.writestr("AndroidManifest.xml", dump(components=NATIVE + [initializer(owner=owner)]))
                archive.writestr("classes2.dex", classes)
            else:
                archive.writestr("base/manifest/AndroidManifest.xml", encode_node("manifest", children=(encode_node("application", children=(proto_initializer(owner),)),)))
                archive.writestr("base/dex/classes2.dex", classes)
        script = pathlib.Path(__file__).resolve().parent / "check-release-apk"
        environment = {"ANDROID_HOME": str(self.root / "sdk"), "PATH": f"{self.root / 'bin'}{os.pathsep}{os.environ['PATH']}"}
        ran = subprocess.run([sys.executable, "-I", str(script), str(artifact), "--commit", "a" * 40, "--version", "1.1.0", "--signer", "00"], capture_output=True, text=True, env=environment)
        self.assertEqual(ran.stderr, "")
        return [line for line in ran.stdout.splitlines() if REGISTERED in line or LOST in line]

    def test_both_artifacts_report_what_was_kept(self):
        for kind in ("apk", "aab"):
            self.assertEqual(self.reported(kind, REFLECTED), [f"ok: {REGISTERED}: yes", f"ok: {LOST}: none"], kind)

    def test_both_artifacts_fail_on_a_stripped_constructor(self):
        for kind in ("apk", "aab"):
            for lost in REFLECTED:
                kept = [name for name in REFLECTED if name != lost]
                self.assertEqual(self.reported(kind, kept), [f"ok: {REGISTERED}: yes", f"FAILED: {LOST}: {lost}, expected none"], kind)

    def test_both_artifacts_fail_on_an_initializer_under_another_provider(self):
        for kind in ("apk", "aab"):
            self.assertEqual(self.reported(kind, REFLECTED, owner="androidx.core.content.FileProvider"), [f"FAILED: {REGISTERED}: no, expected yes", f"ok: {LOST}: none"], kind)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] in ("--help", "-h"):
        print(HELP)
        sys.exit(0)
    unittest.main(verbosity=1)
