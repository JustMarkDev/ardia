from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
PATCH = REPO / 'engine/patches/chromium-zombie-dealloc-tagged-pointers.patch'
CPUS = {'arm64': ['-arch', 'arm64', '-DARCH_CPU_ARM64'], 'x86_64': ['-arch', 'x86_64']}

FIXTURE = r'''
#import <Foundation/Foundation.h>
#import <objc/runtime.h>
#include <malloc/malloc.h>
#include <cstdint>
#include <cstdio>
#include <cstdlib>

using RealIMP = void (*)(id, SEL);
static RealIMP g_runtimeDealloc;
static int g_original, g_destroyed;

static void CountedOriginal(id self, SEL _cmd) {
  ++g_original;
  g_runtimeDealloc(self, _cmd);
}
static RealIMP g_originalDeallocIMP = CountedOriginal;

#include "helper.inc"

static void ZombieDealloc(id self, SEL _cmd) {
#include "guard.inc"
  objc_destructInstance(self);
  ++g_destroyed;
  free(self);
}

@interface Plain : NSObject
@end
@implementation Plain
@end

int main() {
  id tagged = [[NSNumber alloc] initWithInt:7];
  id plain = [[Plain alloc] init];
  Method dealloc = class_getInstanceMethod([NSObject class], @selector(dealloc));
  g_runtimeDealloc = reinterpret_cast<RealIMP>(method_getImplementation(dealloc));
  if (malloc_size((const void*)tagged) != 0) {
    fputs("the number isn't a tagged pointer, so this proves nothing\n", stderr);
    return 2;
  }
  ZombieDealloc(tagged, @selector(dealloc));
  const bool left_alone = g_original == 1 && g_destroyed == 0 && [tagged intValue] == 7;
  ZombieDealloc(plain, @selector(dealloc));
  const bool still_zombied = g_original == 1 && g_destroyed == 1;
  if (!left_alone || !still_zombied) {
    fprintf(stderr, "tagged left alone %d, plain object zombied %d\n", left_alone, still_zombied);
    return 1;
  }
  return 0;
}
'''


def added_blocks():
    body = PATCH.read_text().split('\n@@ ', 1)[1].split('\n', 1)[1]
    blocks, current = [], []
    for line in body.splitlines() + [' ']:
        if line.startswith('+'):
            current.append(line[1:])
        elif current:
            blocks.append('\n'.join(current).strip() + '\n')
            current = []
    return blocks


class ZombieDeallocTaggedPointerTests(unittest.TestCase):
    def test_the_patch_only_adds_the_check_ahead_of_everything_that_reads_the_object(self):
        text = PATCH.read_text()
        self.assertFalse(re.findall(r'^-(?!--)', text, re.M))
        helper, guard = added_blocks()
        self.assertIn('bool IsTaggedPointer(id object) {', helper)
        self.assertEqual(guard, 'if (IsTaggedPointer(self)) {\n    g_originalDeallocIMP(self, _cmd);\n    return;\n  }\n')
        self.assertRegex(text, r' {3}DCHECK_EQ\(_cmd, @selector\(dealloc\)\);\n\+\n\+  if \(IsTaggedPointer\(self\)\)')

    def run_fixture(self, cpu, guarded):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        helper, guard = added_blocks()
        with tempfile.TemporaryDirectory(prefix='ardia-zombie-dealloc-') as directory:
            root = Path(directory)
            (root / 'helper.inc').write_text(helper)
            (root / 'guard.inc').write_text(guard if guarded else '(void)IsTaggedPointer;\n(void)_cmd;\n(void)g_originalDeallocIMP;\n')
            (root / 'fixture.mm').write_text(FIXTURE)
            binary = root / 'fixture'
            built = subprocess.run([compiler, '-std=c++20', '-fno-objc-arc', '-Wall', '-Wextra', '-Werror', *CPUS[cpu], '-I', str(root),
                                    str(root / 'fixture.mm'), '-framework', 'Foundation', '-o', str(binary)],
                                   capture_output=True, text=True)
            self.assertEqual(built.returncode, 0, built.stderr)
            try:
                return subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            except OSError as problem:
                self.skipTest(f'this Mac cannot run {cpu}: {problem}')

    @unittest.skipUnless(sys.platform == 'darwin', 'tagged pointers are the Objective-C runtime\'s')
    def test_a_tagged_pointer_reaches_the_original_dealloc_and_a_real_object_still_becomes_a_zombie(self):
        for cpu in CPUS:
            with self.subTest(cpu=cpu):
                ran = self.run_fixture(cpu, guarded=True)
                self.assertEqual(ran.returncode, 0, ran.stderr)

    @unittest.skipUnless(sys.platform == 'darwin', 'tagged pointers are the Objective-C runtime\'s')
    def test_without_the_check_a_tagged_pointer_crashes(self):
        for cpu in CPUS:
            with self.subTest(cpu=cpu):
                ran = self.run_fixture(cpu, guarded=False)
                self.assertLess(ran.returncode, 0, ran.stderr)


if __name__ == '__main__':
    unittest.main()
