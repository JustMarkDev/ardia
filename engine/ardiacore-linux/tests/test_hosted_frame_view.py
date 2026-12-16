import os
import re
import unittest
from pathlib import Path
from support import LINUX

HEADER = LINUX / 'ac_linux_hosted_frame_view.h'
SOURCE = LINUX / 'ac_linux_hosted_frame_view.cc'
BASE = 'chrome/browser/ui/views/frame/browser_frame_view.cc'
REQUIRE_TREE = 'ARDIA_REQUIRE_CHROMIUM_SRC'

TRAPS_THE_LINUX_HOST_REACHES = (
    ('RestoredMirroredFrameBorderInsets', '() const'),
    ('GetInputInsets', '() const'),
    ('GetRestoredClipRegion', '() const'),
)
BUILTIN_WORDS = {'int', 'char', 'long', 'short', 'double', 'float', 'bool', 'unsigned', 'signed', 'const', 'volatile', 'auto'}
QUALIFIER_WORDS = {'const', 'volatile', 'struct', 'class', 'enum', 'union', 'typename'}

TRAP = re.compile(r'(?<![A-Za-z0-9_])NOTREACHED\s*\(')
RAW_STRING = re.compile(r'(?<![A-Za-z0-9_])(?:u8|u|U|L)?R"([^\s()\\]{0,16})\(')
NUMBER_CHARS = set('0123456789abcdefABCDEFxXbBpP._\'')
HEX_DIGITS = set('0123456789abcdefABCDEF')
TEMPLATE_ARGUMENT_OPERATORS = ('<=>', '<<=', '>>=', '->', '<<', '<=', '>=', '==', '!=')


def digit_separator(text, i):
    if i == 0 or i + 1 >= len(text) or text[i - 1] not in HEX_DIGITS or text[i + 1] not in HEX_DIGITS:
        return False
    j = i - 1
    while j >= 0 and text[j] in NUMBER_CHARS:
        j -= 1
    token = text[j + 1:i]
    numeric = bool(token) and (token[0].isdigit() or (token[0] == '.' and len(token) > 1 and token[1].isdigit()))
    return numeric and (j < 0 or not (text[j].isalnum() or text[j] == '_'))


def code_only(text):
    kept = []
    i = 0
    length = len(text)
    while i < length:
        char = text[i]
        pair = text[i:i + 2]
        if pair == '//':
            end = text.find('\n', i)
            end = length if end == -1 else end
            kept.append(' ' * (end - i))
            i = end
        elif pair == '/*':
            end = text.find('*/', i + 2)
            end = length if end == -1 else end + 2
            kept.append(re.sub(r'[^\n]', ' ', text[i:end]))
            i = end
        elif RAW_STRING.match(text, i):
            raw = RAW_STRING.match(text, i)
            delimiter = raw.group(1)
            end = text.find(')' + delimiter + '"', raw.end())
            end = length if end == -1 else end + len(delimiter) + 2
            kept.append(re.sub(r'[^\n]', ' ', text[i:end]))
            i = end
        elif char == "'" and digit_separator(text, i):
            kept.append(char)
            i += 1
        elif char in '"\'':
            j = i + 1
            while j < length and text[j] != char:
                j += 2 if text[j] == '\\' else 1
            end = min(j + 1, length)
            kept.append(char + ' ' * (end - i - 2) + char if end - i >= 2 else text[i:end])
            i = end
        else:
            kept.append(char)
            i += 1
    return ''.join(kept)


def matching(text, start, opening, closing):
    depth = 0
    for i in range(start, len(text)):
        if text[i] == opening:
            depth += 1
        elif text[i] == closing:
            depth -= 1
            if depth == 0:
                return i
    return -1


def template_close(text, opening):
    before = text[:opening].rstrip()
    if not before or not (before[-1].isalnum() or before[-1] == '_'):
        return -1
    if text[opening + 1:opening + 2] == '=':
        return -1
    angles = 0
    depth = 0
    i = opening
    while i < len(text):
        char = text[i]
        operator = next((op for op in TEMPLATE_ARGUMENT_OPERATORS if text.startswith(op, i)), None)
        if operator:
            i += len(operator)
            continue
        if char in '([{':
            depth += 1
        elif char in ')]}':
            if depth == 0:
                return -1
            depth -= 1
        elif char == ';' or (depth == 0 and char == '='):
            return -1
        elif depth == 0 and char == '<':
            angles += 1
        elif depth == 0 and char == '>':
            angles -= 1
            if angles == 0:
                rest = text[i + 1:].lstrip()
                return i if not rest or rest[0] in '({,)>' or rest.startswith('::') else -1
        i += 1
    return -1


def parameters_of(text):
    parts = []
    depth = 0
    angles = 0
    in_default = False
    start = 0
    i = 0
    while i < len(text):
        char = text[i]
        if char in '([{':
            depth += 1
        elif char in ')]}':
            depth -= 1
        elif depth == 0 and in_default and char == '<':
            close = template_close(text, i)
            if close != -1:
                i = close
        elif depth == 0 and not in_default and char == '<':
            angles += 1
        elif depth == 0 and not in_default and char == '>':
            angles -= 1
        elif depth == 0 and angles == 0 and char == '=':
            in_default = True
        elif depth == 0 and (angles == 0 or in_default) and char == ',':
            parts.append(text[start:i])
            start = i + 1
            angles = 0
            in_default = False
        i += 1
    parts.append(text[start:])
    return parts


def without_default(parameter):
    depth = 0
    angles = 0
    for i, char in enumerate(parameter):
        if char in '([{':
            depth += 1
        elif char in ')]}':
            depth -= 1
        elif depth == 0 and char == '<':
            angles += 1
        elif depth == 0 and char == '>':
            angles -= 1
        elif depth == 0 and angles == 0 and char == '=':
            return parameter[:i]
    return parameter


def parameter_type(parameter):
    parameter = ' '.join(without_default(parameter).split())
    parameter = re.sub(r'\(\s*((?:[A-Za-z_]\w*\s*::\s*)*[*&]+)\s*[A-Za-z_]\w*\s*\)', r'(\1)', parameter)
    if parameter == 'void':
        return ''
    named = re.match(r'^(.*?[\s*&>\]])([A-Za-z_]\w*)(\s*\[[^\]]*\])?$', parameter)
    if named:
        prefix = named.group(1).strip()
        words = re.findall(r'[A-Za-z_]\w*', prefix)
        names_a_type = any(word not in QUALIFIER_WORDS for word in words) or prefix.endswith(('*', '&', '>', ']'))
        if prefix and names_a_type and named.group(2) not in BUILTIN_WORDS and not prefix.endswith('::'):
            parameter = named.group(1) + (named.group(3) or '')
    return re.sub(r'\s*([*&<>,():\[\]])\s*', r'\1', parameter.strip())


def signature(parameters, qualifiers):
    types = [parameter_type(part) for part in parameters_of(parameters)]
    listed = ','.join(kind for kind in types if kind)
    return f'({listed})' + (' const' if re.match(r'\s*const\b', qualifiers) else '')


def definitions(text, owner):
    code = code_only(text)
    found = {}
    for header in re.finditer(rf'(?<![A-Za-z0-9_:~])(?:{re.escape(owner)}::)(~?\w+)\s*\(', code):
        name = header.group(1)
        if name in (owner, f'~{owner}'):
            continue
        close = matching(code, header.end() - 1, '(', ')')
        if close == -1:
            continue
        rest = re.match(r'\s*(?:const\s*)?(?:noexcept\s*)?(?:override\s*)?(?:final\s*)?\{', code[close + 1:])
        if not rest:
            continue
        opening = close + 1 + rest.end() - 1
        end = matching(code, opening, '{', '}')
        if end != -1:
            shape = signature(code[header.end():close], code[close + 1:opening])
            found.setdefault(name, []).append((shape, code[opening + 1:end]))
    return found


def declared_overrides(text, name):
    code = code_only(text)
    shapes = set()
    for header in re.finditer(rf'(?<![A-Za-z0-9_:~]){re.escape(name)}\s*\(', code):
        close = matching(code, header.end() - 1, '(', ')')
        if close == -1:
            continue
        rest = re.match(r'(\s*(?:const\s*)?)(?:noexcept\s*)?override\s*;', code[close + 1:])
        if rest:
            shapes.add(signature(code[header.end():close], rest.group(1)))
    return shapes


def trap_signatures(text, owner='BrowserFrameView'):
    return sorted(
        (name, shape)
        for name, overloads in definitions(text, owner).items()
        for shape, body in overloads
        if TRAP.search(body)
    )


def traps(text, owner='BrowserFrameView'):
    return sorted({name for name, _ in trap_signatures(text, owner)})


def overridden(name, shape, header=None, source=None):
    header = HEADER.read_text() if header is None else header
    source = SOURCE.read_text() if source is None else source
    bodies = [body for found, body in definitions(source, 'LinuxHostedFrameView').get(name, []) if found == shape]
    return shape in declared_overrides(header, name) and bool(bodies) and not any(TRAP.search(body) for body in bodies)


class TrapParserTest(unittest.TestCase):
    def test_a_bare_trap_is_found(self):
        self.assertEqual(traps('gfx::Insets BrowserFrameView::GetInputInsets() const {\n  NOTREACHED();\n}\n'), ['GetInputInsets'])

    def test_a_trap_with_streamed_diagnostics_is_found(self):
        text = 'int BrowserFrameView::Streamed(int a) const {\n  NOTREACHED() << "unexpected " << a;\n}\n'
        self.assertEqual(traps(text), ['Streamed'])

    def test_a_trap_inside_a_conditional_body_is_found(self):
        text = (
            'SkRRect BrowserFrameView::Conditional() const {\n'
            '  if (frame_ && frame_->IsMaximized()) {\n'
            '    return SkRRect();\n'
            '  } else {\n'
            '    NOTREACHED();\n'
            '  }\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Conditional'])

    def test_comments_before_and_inside_a_definition_neither_hide_nor_fake_a_trap(self):
        text = (
            '// gfx::Insets BrowserFrameView::Fake() const { NOTREACHED(); }\n'
            '/* An old note } { */\n'
            'gfx::Insets BrowserFrameView::Commented() const {\n'
            '  // } closing brace in a comment\n'
            '  /* { */ NOTREACHED();\n'
            '}\n'
            '/* int BrowserFrameView::AlsoFake() { NOTREACHED(); } */\n'
            'int BrowserFrameView::Quiet() const {\n'
            '  // NOTREACHED() only in a comment\n'
            '  return 0;\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Commented'])

    def test_strings_calls_declarations_and_non_fatal_macros_are_not_traps(self):
        text = (
            'void BrowserFrameView::Logs() {\n'
            '  LOG(ERROR) << "NOTREACHED() { // not code";\n'
            '  const char* raw = R"x(NOTREACHED() })x";\n'
            '  DUMP_WILL_BE_NOTREACHED();\n'
            '  BrowserFrameView::GetInputInsets();\n'
            '}\n'
            'gfx::Insets BrowserFrameView::Declared() const;\n'
            'BrowserFrameView::BrowserFrameView(BrowserWidget* widget) : widget_(widget) {\n'
            '  NOTREACHED();\n'
            '}\n'
            'void BrowserFrameView::Nested(base::OnceCallback<void(int)> done) {\n'
            '  NOTREACHED();\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Nested'])


    def test_prefixed_raw_strings_are_not_code(self):
        for prefix in ('', 'u8', 'u', 'U', 'L'):
            text = (
                'void BrowserFrameView::Docs() {\n'
                f'  auto note = {prefix}R"doc( a"b }} int BrowserFrameView::Fake() {{ NOTREACHED(); }} )doc";\n'
                '}\n'
                'int BrowserFrameView::Real() const {\n'
                '  NOTREACHED();\n'
                '}\n'
            )
            with self.subTest(prefix=prefix):
                self.assertEqual(traps(text), ['Real'])

    def test_digit_separators_are_not_character_literals(self):
        text = (
            "int BrowserFrameView::Counted() const {\n"
            "  int limit = 1'000;\n"
            "  if (limit > 0x1'F'00 && limit < 2'000'000) {\n"
            "    NOTREACHED();\n"
            "  }\n"
            "  return limit;\n"
            "}\n"
            "int BrowserFrameView::After() const {\n"
            "  char quote = '\\'';\n"
            "  return quote + 0b1'0;\n"
            "}\n"
        )
        self.assertEqual(traps(text), ['Counted'])
        self.assertEqual(sorted(definitions(text, 'BrowserFrameView')), ['After', 'Counted'])

    def test_every_overload_counts_not_only_the_last(self):
        text = (
            'gfx::Size BrowserFrameView::Measure() const {\n'
            '  NOTREACHED();\n'
            '}\n'
            'gfx::Size BrowserFrameView::Measure(int width) const {\n'
            '  return gfx::Size(width, 0);\n'
            '}\n'
        )
        self.assertEqual(traps(text), ['Measure'])
        self.assertEqual(len(definitions(text, 'BrowserFrameView')['Measure']), 2)
        self.assertEqual(trap_signatures(text), [('Measure', '() const')])

    def test_an_override_must_match_the_trapping_overloads_signature(self):
        base = 'gfx::Insets BrowserFrameView::GetInputInsets(int edge) const {\n  NOTREACHED();\n}\n'
        self.assertEqual(trap_signatures(base), [('GetInputInsets', '(int) const')])
        other_header = 'class LinuxHostedFrameView {\n  gfx::Insets GetInputInsets() const override;\n};\n'
        other_source = 'gfx::Insets LinuxHostedFrameView::GetInputInsets() const {\n  return gfx::Insets();\n}\n'
        self.assertFalse(overridden('GetInputInsets', '(int) const', other_header, other_source))
        matching_header = 'class LinuxHostedFrameView {\n  gfx::Insets GetInputInsets(int) const override;\n};\n'
        matching_source = 'gfx::Insets LinuxHostedFrameView::GetInputInsets(int e) const {\n  return gfx::Insets();\n}\n'
        self.assertTrue(overridden('GetInputInsets', '(int) const', matching_header, matching_source))
        not_const = 'gfx::Insets LinuxHostedFrameView::GetInputInsets(int e) {\n  return gfx::Insets();\n}\n'
        self.assertFalse(overridden('GetInputInsets', '(int) const', matching_header, not_const))

    def test_parameter_names_defaults_and_spacing_dont_change_a_signature(self):
        self.assertEqual(signature('const gfx::Rect& client_bounds', ''), '(const gfx::Rect&)')
        self.assertEqual(signature('const gfx::Rect &bounds, bool restored = false', ' const '), '(const gfx::Rect&,bool) const')
        self.assertEqual(signature('base::OnceCallback<void(int, bool)> done', ''), '(base::OnceCallback<void(int,bool)>)')
        self.assertEqual(signature('void', ' const'), '() const')
        self.assertEqual(signature('unsigned int', ''), '(unsigned int)')
        self.assertEqual(signature('int values[4]', ''), '(int[4])')

    def test_an_unnamed_parameter_keeps_its_type(self):
        self.assertEqual(signature('const Widget', ''), '(const Widget)')
        self.assertNotEqual(signature('const Widget', ''), signature('const Other', ''))
        self.assertEqual(signature('const Widget', ''), signature('const Widget w', ''))
        self.assertEqual(signature('Widget', ''), '(Widget)')
        self.assertEqual(signature('struct Widget', ''), '(struct Widget)')

    def test_a_function_pointer_parameter_loses_only_its_name(self):
        self.assertEqual(signature('void (*done)(int)', ''), '(void(*)(int))')
        self.assertEqual(signature('void (*)(int)', ''), '(void(*)(int))')
        self.assertEqual(signature('int (Widget::*method)(bool) const', ''), '(int(Widget::*)(bool)const)')
        self.assertNotEqual(signature('void (*done)(int)', ''), signature('void (*done)(bool)', ''))

    def test_a_comparison_in_a_default_value_doesnt_merge_parameters(self):
        self.assertEqual(signature('int x = a < b, int y', ''), '(int,int)')
        self.assertEqual(signature('bool small = width < 10, std::vector<int> sizes = {}', ''), '(bool,std::vector<int>)')
        self.assertEqual(signature('std::map<int, bool> flags, int count = (a > b)', ''), '(std::map<int,bool>,int)')

    def test_a_template_call_in_a_default_value_stays_one_parameter(self):
        self.assertEqual(signature('int edge = Pick<int, bool>(), int flags = 0', ''), signature('int edge, int flags', ''))
        self.assertEqual(signature('int edge = Pick<int, bool>(), int flags = 0', ''), '(int,int)')
        self.assertEqual(signature('Size size = Size::Make<int, int>{1, 2}, bool wide = std::is_same<A, B>::value', ''), '(Size,bool)')
        self.assertEqual(signature('int x = a<b, int y', ''), '(int,int)')
        self.assertEqual(signature('int x = a < b, int y', ''), '(int,int)')
        self.assertEqual(signature('bool small = width<limit, int count = 3', ''), '(bool,int)')

    def test_a_comparison_pair_across_two_defaults_isnt_a_template_and_spacing_doesnt_hide_one(self):
        self.assertEqual(signature('bool small = width<limit, bool large = height>(threshold)', ''), '(bool,bool)')
        self.assertEqual(signature('bool small = width < limit, bool large = height > (threshold)', ''), '(bool,bool)')
        self.assertEqual(signature('int edge = Pick <int, bool>(), int flags = 0', ''), '(int,int)')
        self.assertEqual(signature('int edge = Pick <int, bool>(), int flags = 0', ''), signature('int edge, int flags', ''))

    def test_comparisons_inside_template_arguments_dont_end_the_list(self):
        for comparison in ('1 == 1', 'a != b', 'a <= b', 'a >= b'):
            with self.subTest(comparison=comparison):
                self.assertEqual(signature(f'int edge = Pick<{comparison}, bool>(), int flags = 0', ''), '(int,int)')
        self.assertEqual(signature('bool small = width<limit, bool large = height>(threshold)', ''), '(bool,bool)')
        self.assertEqual(signature('bool less = a <= b, int count = 0', ''), '(bool,int)')

    def test_longer_operators_and_nested_closers_inside_template_arguments(self):
        for argument in ('1 <=> 2 == 0', 'pointer->size', '1 << 2', 'flags <<= 1', 'flags >>= 1'):
            with self.subTest(argument=argument):
                self.assertEqual(signature(f'int edge = Pick<{argument}, bool>(), int flags = 0', ''), '(int,int)')
        self.assertEqual(signature('int edge = Pick<Vec<Vec<int>>, bool>(), int flags = 0', ''), '(int,int)')
        self.assertEqual(signature('Vec<Vec<int>> rows, int count = Size<Vec<int>>()', ''), '(Vec<Vec<int>>,int)')

    def test_a_leading_dot_float_separator_is_not_a_character_literal(self):
        text = (
            "double BrowserFrameView::Ratio() const {\n"
            "  double ratio = .1'25;\n"
            "  if (ratio > 1) {\n"
            "    NOTREACHED();\n"
            "  }\n"
            "  char unit = 'x';\n"
            "  return ratio + unit;\n"
            "}\n"
            "int BrowserFrameView::After() const {\n"
            "  return 0;\n"
            "}\n"
        )
        self.assertEqual(traps(text), ['Ratio'])
        self.assertEqual(sorted(definitions(text, 'BrowserFrameView')), ['After', 'Ratio'])


class HostedFrameViewTest(unittest.TestCase):
    def test_the_frame_hints_a_compositing_desktop_asks_for_are_answered(self):
        for name, shape in TRAPS_THE_LINUX_HOST_REACHES:
            with self.subTest(name=name):
                self.assertTrue(overridden(name, shape), f'LinuxHostedFrameView must override {name}{shape}: BrowserFrameView traps it')

    def test_the_hosted_page_window_is_an_unrounded_opaque_rectangle(self):
        source = SOURCE.read_text()
        self.assertIn('SkRRect::MakeRect(SkRect::MakeWH(width(), height()))', source)
        self.assertEqual(traps(source, 'LinuxHostedFrameView'), [])

    def test_every_trap_in_the_real_base_class_is_overridden_when_a_tree_is_at_hand(self):
        tree = Path(os.environ.get('CHROMIUM_SRC', ''))
        if not os.environ.get('CHROMIUM_SRC') or not (tree / BASE).exists():
            if os.environ.get(REQUIRE_TREE) == '1':
                self.fail(f'{REQUIRE_TREE}=1 but CHROMIUM_SRC holds no {BASE}')
            self.skipTest('set CHROMIUM_SRC to a Chromium tree to check every NOTREACHED in BrowserFrameView')
        found = trap_signatures((tree / BASE).read_text())
        self.assertTrue(found, f'no NOTREACHED virtuals found in {BASE}; the parser needs updating')
        for name, shape in found:
            with self.subTest(name=name, shape=shape):
                self.assertTrue(overridden(name, shape), f'LinuxHostedFrameView must override {name}{shape}: BrowserFrameView traps it')


if __name__ == '__main__':
    unittest.main()
