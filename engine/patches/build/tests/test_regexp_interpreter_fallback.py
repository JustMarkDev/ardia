from pathlib import Path
import re
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-regexp-interpreter-fallback.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
ASSEMBLERS = ('v8/src/regexp/arm64/regexp-macro-assembler-arm64.cc', 'v8/src/regexp/x64/regexp-macro-assembler-x64.cc')
REGEXP = 'v8/src/regexp/regexp.cc'
OBJECTS = 'v8/src/objects/js-regexp.cc'


def sections():
    out = {}
    for part in PATCH.read_text().split('diff --git a/')[1:]:
        out[part.split(' ', 1)[0]] = part
    return out


def after(section):
    return '\n'.join(line[1:] for line in section.splitlines() if line[:1] in ('+', ' ') and not line.startswith('+++'))


def removed(section):
    return '\n'.join(line[1:] for line in section.splitlines() if line.startswith('-') and not line.startswith('---'))


class RegexpInterpreterFallback(unittest.TestCase):
    def test_every_desktop_platform_gets_the_patch(self):
        self.assertIn(f'chromium {NAME}', SERIES.read_text().splitlines())

    def test_both_assemblers_give_up_instead_of_ending_the_process(self):
        parts = sections()
        for path in ASSEMBLERS:
            with self.subTest(path):
                text = after(parts[path])
                self.assertIn('.Build();', removed(parts[path]))
                self.assertNotIn('.Build()', text)
                self.assertRegex(text, r'\.TryBuild\(\)\s*\.ToHandle\(&code\)\) \{\s*return \{\};')

    def test_an_expression_without_code_is_compiled_to_bytecode(self):
        text = after(sections()[REGEXP])
        fallback = text[text.index('if (compile_data.code.is_null()) {'):]
        order = ['set_regexp_code_space_full_at_ms_count(', 'InterpretFromNowOn();', 'CompilationTarget::kBytecode']
        found = [fallback.index(step) for step in order]
        self.assertEqual(found, sorted(found))

    def test_the_runner_never_hands_an_interpreted_expression_to_native_code(self):
        text = after(sections()[REGEXP])
        self.assertRegex(text, r'const bool compiled =\s*EnsureCompiledIrregexp\([^;]*;\s*'
                               r'if \(regexp_data->ShouldProduceBytecode\(\)\) \{\s*'
                               r'if \(!compiled\) return RegExp::RE_EXCEPTION;\s*return IrregexpExecRaw\(')

    def test_switching_clears_both_string_widths(self):
        text = after(sections()[OBJECTS])
        body = re.search(r'void IrRegExpData::InterpretFromNowOn\(\) \{(.*?)\n\}', text, re.S).group(1)
        for width in ('latin1', 'uc16'):
            for kind in ('code', 'bytecode'):
                self.assertIn(f'clear_{width}_{kind}();', body)


if __name__ == '__main__':
    unittest.main()
