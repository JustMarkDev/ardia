from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
PATCH = REPO / 'engine/patches/chromium-share-picker-finishes-once.patch'
SCENARIOS = ('closed-then-shared', 'failed-then-shared', 'shared-twice', 'cancelled-twice', 'shared', 'failed')


def image(side):
    keep = (' ', side)
    body = PATCH.read_text().split('\n@@ ', 1)[1].split('\n', 1)[1]
    return '\n'.join(line[1:] for line in body.splitlines() if line.startswith(keep)) + '\n'


def implementation(source):
    start = source.index('@implementation SharingServicePicker')
    return source[start:source.index('\n@end', start) + len('\n@end')] + '\n'


FIXTURE = r'''
#import <AppKit/AppKit.h>
#include <cstdio>
#include <cstring>
#include <functional>
#include <utility>

namespace blink::mojom {
enum class ShareError { OK, INTERNAL_ERROR, PERMISSION_DENIED, CANCELED };
}

class OnceShareCallback {
 public:
  OnceShareCallback() = default;
  explicit OnceShareCallback(std::function<void(blink::mojom::ShareError)> run) : run_(std::move(run)) {}
  OnceShareCallback(OnceShareCallback&& other) : run_(std::exchange(other.run_, nullptr)) {}
  OnceShareCallback& operator=(OnceShareCallback&& other) {
    run_ = std::exchange(other.run_, nullptr);
    return *this;
  }
  explicit operator bool() const { return static_cast<bool>(run_); }
  void Run(blink::mojom::ShareError error) && {
    if (!run_) {
      __builtin_trap();
    }
    auto run = std::exchange(run_, nullptr);
    run(error);
  }

 private:
  std::function<void(blink::mojom::ShareError)> run_;
};

namespace remote_cocoa::mojom {
struct RenderWidgetHostNSView {
  using ShowSharingServicePickerCallback = OnceShareCallback;
};
}

@interface SharingServicePicker : NSObject <NSSharingServiceDelegate, NSSharingServicePickerDelegate>
- (instancetype)initWithItems:(NSArray*)items
                     callback:(remote_cocoa::mojom::RenderWidgetHostNSView::ShowSharingServicePickerCallback)cb
                         view:(NSView*)view;
- (void)show;
@end

#include "picker.inc"

int main(int, char** argv) {
  @autoreleasepool {
    int runs = 0;
    blink::mojom::ShareError seen = blink::mojom::ShareError::PERMISSION_DENIED;
    SharingServicePicker* picker = [[SharingServicePicker alloc]
        initWithItems:@[ @"https://example.com" ]
             callback:OnceShareCallback([&](blink::mojom::ShareError error) {
               ++runs;
               seen = error;
             })
                 view:nil];
    NSSharingServicePicker* shown = [[NSSharingServicePicker alloc] initWithItems:@[ @"https://example.com" ]];
    NSSharingService* service = [NSSharingService sharingServiceNamed:NSSharingServiceNameComposeMessage];
    NSError* cancelled = [NSError errorWithDomain:NSCocoaErrorDomain code:NSUserCancelledError userInfo:nil];
    NSError* broken = [NSError errorWithDomain:NSCocoaErrorDomain code:NSFileWriteUnknownError userInfo:nil];
    const char* scenario = argv[1];
    blink::mojom::ShareError expected;
    if (!strcmp(scenario, "closed-then-shared")) {
      [picker sharingServicePicker:shown didChooseSharingService:nil];
      [picker sharingService:service didShareItems:@[]];
      expected = blink::mojom::ShareError::CANCELED;
    } else if (!strcmp(scenario, "failed-then-shared")) {
      [picker sharingService:service didFailToShareItems:@[] error:broken];
      [picker sharingService:service didShareItems:@[]];
      expected = blink::mojom::ShareError::INTERNAL_ERROR;
    } else if (!strcmp(scenario, "shared-twice")) {
      [picker sharingServicePicker:shown didChooseSharingService:service];
      [picker sharingService:service didShareItems:@[]];
      [picker sharingService:service didShareItems:@[]];
      expected = blink::mojom::ShareError::OK;
    } else if (!strcmp(scenario, "cancelled-twice")) {
      [picker sharingService:service didFailToShareItems:@[] error:cancelled];
      [picker sharingService:service didFailToShareItems:@[] error:cancelled];
      expected = blink::mojom::ShareError::CANCELED;
    } else if (!strcmp(scenario, "shared")) {
      [picker sharingService:service didShareItems:@[]];
      expected = blink::mojom::ShareError::OK;
    } else if (!strcmp(scenario, "failed")) {
      [picker sharingService:service didFailToShareItems:@[] error:broken];
      expected = blink::mojom::ShareError::INTERNAL_ERROR;
    } else {
      fprintf(stderr, "unknown scenario %s\n", scenario);
      return 2;
    }
    if (runs != 1 || seen != expected) {
      fprintf(stderr, "%s: callback ran %d times with %d, expected once with %d\n", scenario, runs,
              static_cast<int>(seen), static_cast<int>(expected));
      return 1;
    }
    return 0;
  }
}
'''


@unittest.skipUnless(sys.platform == 'darwin', 'SharingServicePicker is AppKit code')
class SharePickerFinishesOnceTests(unittest.TestCase):
    def build(self, directory, side):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        root = Path(directory) / ('patched' if side == '+' else 'upstream')
        root.mkdir()
        (root / 'picker.inc').write_text(implementation(image(side)))
        (root / 'fixture.mm').write_text(FIXTURE)
        binary = root / 'fixture'
        subprocess.run([compiler, '-std=c++20', '-fobjc-arc', '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter',
                        '-I', str(root), str(root / 'fixture.mm'), '-framework', 'AppKit', '-o', str(binary)],
                       check=True)
        return binary

    def test_upstream_picker_traps_on_a_second_terminal_call(self):
        with tempfile.TemporaryDirectory(prefix='ardia-share-picker-') as directory:
            binary = self.build(directory, '-')
            for scenario in ('closed-then-shared', 'failed-then-shared', 'shared-twice', 'cancelled-twice'):
                with self.subTest(scenario=scenario):
                    ran = subprocess.run([str(binary), scenario], capture_output=True, timeout=10)
                    self.assertLess(ran.returncode, 0, ran.stderr.decode())

    def test_patched_picker_runs_the_callback_once_with_the_first_outcome(self):
        with tempfile.TemporaryDirectory(prefix='ardia-share-picker-') as directory:
            binary = self.build(directory, '+')
            for scenario in SCENARIOS:
                with self.subTest(scenario=scenario):
                    ran = subprocess.run([str(binary), scenario], capture_output=True, timeout=10)
                    self.assertEqual(ran.returncode, 0, ran.stderr.decode())


if __name__ == '__main__':
    unittest.main()
