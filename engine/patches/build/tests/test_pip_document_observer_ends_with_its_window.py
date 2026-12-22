from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-pip-document-observer-ends-with-its-window.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
WINDOWS_ACCEPTED = REPO / 'scripts/windows/engine/accepted-patches.txt'
ENV = REPO / 'engine/patches/build/env.sh'
FIXTURE = Path(__file__).resolve().parent / 'fixtures/pip-window-manager'
SOURCE = 'chrome/browser/picture_in_picture/picture_in_picture_window_manager.cc'
COMPILER = shutil.which('clang++') or shutil.which('g++')
OWNER = 'PictureInPictureWindowManager'
FUNCTIONS = ['EnterPictureInPictureWithController', 'EnterDocumentPictureInPicture', 'EnterVideoPictureInPicture',
             'ExitPictureInPictureViaWindowUi', 'ExitPictureInPicture', 'CreateWindowInternal', 'CloseWindowInternal',
             'DocumentWebContentsDestroyed']

HARNESS = r'''#include <algorithm>
#include <cstdio>
#include <map>
#include <memory>
#include <string>
#include <vector>

#define BUILDFLAG(flag) (flag())
#define IS_ANDROID() 0

namespace base {
template <class T>
using raw_ptr = T*;
template <class T>
struct WeakPtr {
  T* p;
  explicit operator bool() const { return p; }
};
struct Bound {};
template <class... A>
Bound BindOnce(A...) { return {}; }
template <class T>
T* Unretained(T* p) { return p; }
}
using base::raw_ptr;

namespace content {
struct Page {};
class WebContents;
class WebContentsObserver {
 public:
  explicit WebContentsObserver(WebContents* contents);
  virtual ~WebContentsObserver();
  virtual void PrimaryPageChanged(Page&) {}
  virtual void WebContentsDestroyed() {}

 private:
  WebContents* contents_;
};
class PictureInPictureWindowController;
class WebContents {
 public:
  base::WeakPtr<WebContents> GetWeakPtr() { return {this}; }
  bool HasPictureInPictureVideo();
  std::vector<WebContentsObserver*> observers;
  std::unique_ptr<PictureInPictureWindowController> video;
  std::unique_ptr<PictureInPictureWindowController> document;
};
WebContentsObserver::WebContentsObserver(WebContents* contents) : contents_(contents) {
  contents_->observers.push_back(this);
}
WebContentsObserver::~WebContentsObserver() {
  auto& all = contents_->observers;
  all.erase(std::remove(all.begin(), all.end(), this), all.end());
}
class PictureInPictureWindowController {
 public:
  explicit PictureInPictureWindowController(WebContents* contents) : contents_(contents) {}
  static PictureInPictureWindowController* GetOrCreateVideoPictureInPictureController(WebContents* contents) {
    if (!contents->video) contents->video = std::make_unique<PictureInPictureWindowController>(contents);
    return contents->video.get();
  }
  static PictureInPictureWindowController* GetOrCreateDocumentPictureInPictureController(WebContents* contents) {
    if (!contents->document) contents->document = std::make_unique<PictureInPictureWindowController>(contents);
    return contents->document.get();
  }
  void SetChildWebContents(WebContents*) {}
  void SetOnWindowCreatedNotifyObserversCallback(base::Bound) { shown = true; }
  void Show() { shown = true; }
  void Close(bool) { shown = false; }
  void CloseAndFocusInitiator() { shown = false; }
  WebContents* GetWebContents() { return contents_; }
  bool shown = false;

 private:
  WebContents* contents_;
};
bool WebContents::HasPictureInPictureVideo() { return video && video->shown; }
enum class PictureInPictureResult { kSuccess, kNotSupported };
}

struct AutoPictureInPictureTabHelper {
  static AutoPictureInPictureTabHelper* FromWebContents(content::WebContents*) { return nullptr; }
  void OnUserClosedWindow() {}
};
struct Host {
  void Close() {}
};
struct Display {
  void reset() {}
};

class PictureInPictureWindowManager {
 public:
  enum class UiBehavior { kCloseWindowOnly, kCloseWindowAndPauseVideo, kCloseWindowAndFocusOpener };
  enum class PictureInPictureDisallowedType { kNewWindowClosed };
  class VideoWebContentsObserver;
  class DocumentWebContentsObserver;
  void EnterPictureInPictureWithController(content::PictureInPictureWindowController*);
  void EnterDocumentPictureInPicture(content::WebContents*, content::WebContents*);
  content::PictureInPictureResult EnterVideoPictureInPicture(content::WebContents*);
  bool ExitPictureInPictureViaWindowUi(UiBehavior);
  bool ExitPictureInPicture();
  void CreateWindowInternal(content::WebContents*);
  void CloseWindowInternal();
  void DocumentWebContentsDestroyed();
  content::WebContents* GetChildWebContents() { return nullptr; }
  void NotifyObserversOnEnterPictureInPicture() {}
  void NotifyObserversOnExitPictureInPicture() {}
  void MaybeRecordPictureInPictureChanged(bool) {}
  void ExitPictureInPictureSoon() {}
  void RecordPictureInPictureDisallowed(PictureInPictureDisallowedType) {}
  int number_of_existing_scoped_disallow_picture_in_pictures_ = 0;
  Host* document_pip_host_ = nullptr;
  Display opener_display_;
  std::unique_ptr<VideoWebContentsObserver> video_web_contents_observer_;
  std::unique_ptr<DocumentWebContentsObserver> document_web_contents_observer_;
  content::PictureInPictureWindowController* pip_window_controller_ = nullptr;
};

SOURCE_PARTS

constexpr int kSteps = 6;
constexpr int kActions = 7;
const char* kNames[] = {"documentA", "videoA", "videoB", "closeButton", "exit", "destroyA", "destroyB"};

struct World {
  content::WebContents child;
  std::unique_ptr<content::WebContents> tabs[2] = {std::make_unique<content::WebContents>(),
                                                   std::make_unique<content::WebContents>()};
  PictureInPictureWindowManager manager;

  bool Shown() const {
    for (const auto& tab : tabs)
      if (tab && ((tab->video && tab->video->shown) || (tab->document && tab->document->shown))) return true;
    return false;
  }
  void Destroy(int index) {
    content::WebContents* tab = tabs[index].get();
    const auto observers = tab->observers;
    for (auto* observer : observers)
      if (std::count(tab->observers.begin(), tab->observers.end(), observer)) observer->WebContentsDestroyed();
    tabs[index].reset();
  }
  bool Take(int action) {
    switch (action) {
      case 0:
        if (!tabs[0]) return false;
        manager.EnterDocumentPictureInPicture(tabs[0].get(), &child);
        return true;
      case 1:
      case 2:
        if (!tabs[action - 1]) return false;
        manager.EnterVideoPictureInPicture(tabs[action - 1].get());
        return true;
      case 3:
        if (!Shown()) return false;
        manager.ExitPictureInPictureViaWindowUi(
            PictureInPictureWindowManager::UiBehavior::kCloseWindowAndPauseVideo);
        return true;
      case 4:
        manager.ExitPictureInPicture();
        return true;
      default:
        if (!tabs[action - 5]) return false;
        Destroy(action - 5);
        return true;
    }
  }
};

int main() {
  int walked = 0;
  int stuck = 0;
  std::string first;
  for (int length = 1; length <= kSteps; ++length) {
    int total = 1;
    for (int i = 0; i < length; ++i) total *= kActions;
    for (int code = 0; code < total; ++code) {
      World world;
      std::string path;
      int rest = code;
      bool possible = true;
      for (int i = 0; i < length && possible; ++i, rest /= kActions) {
        possible = world.Take(rest % kActions);
        path += (path.empty() ? "" : ",") + std::string(kNames[rest % kActions]);
      }
      if (!possible || !world.Shown()) continue;
      ++walked;
      world.manager.ExitPictureInPictureViaWindowUi(
          PictureInPictureWindowManager::UiBehavior::kCloseWindowAndPauseVideo);
      if (world.Shown()) {
        ++stuck;
        if (first.empty()) first = path;
      }
    }
  }
  std::printf("walked=%d stuck=%d first=%s\n", walked, stuck, first.c_str());
}
'''


def closing(text, start):
    depth = 0
    for index in range(text.index('{', start), len(text)):
        if text[index] == '{':
            depth += 1
        elif text[index] == '}':
            depth -= 1
            if depth == 0:
                return index + 1
    raise AssertionError(f'unbalanced braces after {start}')


def function(text, name):
    found = re.search(rf'^(?:[\w:]+ )?(?:[\w:]+\n)?{OWNER}::{name}\(', text, re.M)
    return text[found.start():closing(text, found.start())]


def observer(text, name):
    start = text.index(f'class {OWNER}::{name} final')
    return text[start:closing(text, start)] + ';'


def outcome(scratch, patched):
    root = scratch / ('patched' if patched else 'upstream') / 'src'
    shutil.copytree(FIXTURE, root, ignore=shutil.ignore_patterns('CHROMIUM_VERSION'))
    if patched:
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(root.parent))
        subprocess.run(['git', 'apply', str(PATCH)], cwd=root, check=True, capture_output=True, env=env)
    text = (root / SOURCE).read_text()
    parts = [observer(text, 'VideoWebContentsObserver'), observer(text, 'DocumentWebContentsObserver')]
    parts += [function(text, name) for name in FUNCTIONS]
    source = root.parent / 'harness.cc'
    source.write_text(HARNESS.replace('SOURCE_PARTS', '\n\n'.join(parts)))
    binary = root.parent / 'harness'
    compiled = subprocess.run([COMPILER, '-std=c++20', '-w', '-o', str(binary), str(source)], capture_output=True,
                              text=True)
    if compiled.returncode:
        raise AssertionError(compiled.stderr)
    ran = subprocess.run([str(binary)], capture_output=True, text=True, timeout=60)
    if ran.returncode:
        raise AssertionError(f'the walk exited {ran.returncode}: {ran.stderr}')
    return dict(field.split('=', 1) for field in ran.stdout.split())


class Structure(unittest.TestCase):
    def test_series_applies_it_on_every_platform_before_the_layers(self):
        lines = [raw.split() for raw in SERIES.read_text().splitlines()]
        names = [fields[1] for fields in lines if len(fields) >= 2]
        self.assertIn(['chromium', NAME], lines)
        self.assertLess(names.index(NAME), names.index('engine/chromium'))

    def test_windows_accepts_it(self):
        self.assertIn(NAME, WINDOWS_ACCEPTED.read_text().split())

    def test_the_fixture_is_the_pinned_chromium(self):
        pinned = re.search(r'CHROMIUM_VERSION=(\S+)', ENV.read_text()).group(1)
        self.assertEqual((FIXTURE / 'CHROMIUM_VERSION').read_text().strip(), pinned,
                         'refresh the pip-window-manager fixture, and drop the patch once Chromium has the line')


@unittest.skipUnless(COMPILER, 'requires a C++ compiler')
class Walk(unittest.TestCase):
    def test_every_window_on_screen_can_be_closed(self):
        with tempfile.TemporaryDirectory() as scratch:
            patched = outcome(Path(scratch), True)
            upstream = outcome(Path(scratch), False)
        self.assertGreater(int(patched['walked']), 1000)
        self.assertEqual((patched['stuck'], patched['first']), ('0', ''))
        self.assertGreater(int(upstream['stuck']), 0)


if __name__ == '__main__':
    unittest.main()
