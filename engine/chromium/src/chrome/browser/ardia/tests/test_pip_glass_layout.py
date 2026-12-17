from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

TESTS = Path(__file__).resolve().parent
PIP = TESTS.parent / 'pip'
NATIVE_UI_TYPES = '''#pragma once
#import <AppKit/AppKit.h>
namespace gfx {
struct NativeWindow {
  NSWindow* window;
  NSWindow* GetNativeNSWindow() const { return window; }
};
}
'''


class PipGlassLayoutTests(unittest.TestCase):
    def test_layout_sizes_controls_and_fits_every_window_size(self):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        with tempfile.TemporaryDirectory(prefix='ardia-pip-glass-') as directory:
            binary = Path(directory) / 'layout'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-I', str(PIP),
                            str(TESTS / 'pip_glass_layout.cc'), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True, timeout=10)

    @unittest.skipUnless(sys.platform == 'darwin' and shutil.which('clang++'), 'macOS AppKit is required')
    def test_overlay_keeps_clear_untinted_glass_active_without_key_focus(self):
        with tempfile.TemporaryDirectory(prefix='ardia-pip-glass-mac-') as directory:
            shim = Path(directory) / 'shim' / 'ui' / 'gfx'
            shim.mkdir(parents=True)
            (shim / 'native_ui_types.h').write_text(NATIVE_UI_TYPES)
            binary = Path(directory) / 'glass'
            build = subprocess.run([
                'clang++', '-std=c++20', '-fobjc-arc', '-Wall', '-Werror',
                '-I', str(TESTS.parents[3]), '-I', str(shim.parents[1]),
                str(TESTS / 'pip_glass_mac.mm'), str(PIP / 'ac_pip_glass_mac.mm'),
                str(PIP / 'ac_pip_glass_controls_mac.mm'),
                '-framework', 'Cocoa', '-framework', 'QuartzCore', '-o', str(binary),
            ], capture_output=True, text=True, timeout=180)
            self.assertEqual(build.returncode, 0, build.stderr)
            result = subprocess.run([str(binary)], capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('pip glass mac passed', result.stdout)


if __name__ == '__main__':
    unittest.main()
