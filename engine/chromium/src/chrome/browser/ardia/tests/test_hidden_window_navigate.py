from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent.parent
PATCH = ROOT.parents[4] / "patches/chromium-hidden-window-navigate.patch"
EXTENSIONS = ROOT / "ac_extensions.cc"
SEAMS = ROOT.parents[4] / "ardiacore/src/ardia/core/ac_seams.mm"
WINDOW = ROOT.parents[4] / "ardiacore/src/ardia/core/ardiacore_window.mm"
CLOSE = ROOT.parents[4] / "ardiacore/src/ardia/core/ac_window_host_close.mm"


def patched_lines(patch_text):
    return "\n".join(
        line[1:]
        for line in patch_text.splitlines()
        if line.startswith((" ", "+")) and not line.startswith("+++")
    )


def extract_block(source, marker):
    start = source.index(marker)
    opened = source.index("{", start)
    depth = 0
    for index in range(opened, len(source)):
        depth += {"{": 1, "}": -1}.get(source[index], 0)
        if depth == 0:
            return source[start : index + 1]
    raise AssertionError(f"unclosed block for {marker}")


HARNESS = r"""
#include <cassert>
#include <functional>
#include <vector>

struct Profile {};

namespace content {
struct WebContents {
  int id;
};
}

namespace ui::mojom {
enum class WindowOpenDisposition {
  kCurrentTab,
  kNewForegroundTab,
  kNewBackgroundTab,
  kNewWindow,
};
}

struct BrowserWindow {
  bool on_workspace = true;
  bool IsOnCurrentWorkspace() const { return on_workspace; }
  static BrowserWindow* FromBrowser(struct BrowserWindowInterface* b);
};

struct TabStripModel {
  content::WebContents* active = nullptr;
  content::WebContents* GetActiveWebContents() const { return active; }
};

struct BrowserWindowInterface {
  enum Type { TYPE_NORMAL, TYPE_POPUP };
  Profile* profile = nullptr;
  Type type = TYPE_NORMAL;
  bool delete_scheduled = false;
  bool hidden = false;
  bool allow_internal = false;
  BrowserWindow window;
  TabStripModel strip;
  Profile* GetProfile() const { return profile; }
  Type GetType() const { return type; }
  bool IsDeleteScheduled() const { return delete_scheduled; }
  TabStripModel* GetTabStripModel() { return &strip; }
};

BrowserWindow* BrowserWindow::FromBrowser(BrowserWindowInterface* b) {
  return b ? &b->window : nullptr;
}

bool (*g_ardia_hidden_from_extensions)(const BrowserWindowInterface*) = nullptr;
bool (*g_ardia_allows_hidden_navigate)(const BrowserWindowInterface*) = nullptr;

struct BrowserCollection {
  enum class Order { kActivation };
};

static std::vector<BrowserWindowInterface*> g_browsers;
static BrowserWindowInterface* g_created_browser = nullptr;
static int g_created_count = 0;

struct ProfileBrowserCollection {
  static ProfileBrowserCollection* GetForProfile(Profile*) {
    static ProfileBrowserCollection inst;
    return &inst;
  }
  BrowserWindowInterface* FindTabbedBrowser() {
    for (BrowserWindowInterface* b : g_browsers) {
      if (b->GetType() == BrowserWindowInterface::TYPE_NORMAL &&
          !b->IsDeleteScheduled()) {
        return b;
      }
    }
    return nullptr;
  }
  void ForEach(std::function<bool(BrowserWindowInterface*)> cb,
               BrowserCollection::Order) {
    for (BrowserWindowInterface* b : g_browsers) {
      if (!cb(b)) {
        break;
      }
    }
  }
};

static void ForEachCurrentBrowserWindowInterfaceOrderedByActivation(
    std::function<bool(BrowserWindowInterface*)> cb) {
  for (BrowserWindowInterface* b : g_browsers) {
    if (!cb(b)) {
      break;
    }
  }
}

static BrowserWindowInterface* CreateNormalBrowserForNavigation(Profile*,
                                                                bool,
                                                                bool) {
  ++g_created_count;
  return g_created_browser;
}

struct NavigateParams {
  BrowserWindowInterface* browser = nullptr;
  Profile* initiating_profile = nullptr;
  content::WebContents* source_contents = nullptr;
  ui::mojom::WindowOpenDisposition disposition =
      ui::mojom::WindowOpenDisposition::kNewForegroundTab;
  bool user_gesture = false;
  bool should_trigger_session_restore = false;
};

#include "get_or_create.inc"
#include "prompt_tab.inc"

static BrowserWindowInterface* RunNavigateTarget(NavigateParams* params) {
  BrowserWindowInterface* source_browser = params->browser;
  if (source_browser) {
    params->initiating_profile = source_browser->GetProfile();
  }
  assert(params->initiating_profile);
#include "navigate_guard.inc"
  if (!params->source_contents && params->browser) {
    params->source_contents =
        params->browser->GetTabStripModel()->GetActiveWebContents();
  }
  if (!params->browser) {
    params->browser = GetOrCreateBrowser(
        params->initiating_profile, params->user_gesture,
        params->should_trigger_session_restore);
  }
  return params->browser;
}

static bool IsHidden(const BrowserWindowInterface* b) {
  return b && b->hidden;
}

static bool AllowsHidden(const BrowserWindowInterface* b) {
  return b && b->allow_internal;
}

int main() {
  g_ardia_hidden_from_extensions = &IsHidden;
  g_ardia_allows_hidden_navigate = &AllowsHidden;

  Profile profile;
  content::WebContents blocker_tab{1};
  content::WebContents user_tab{2};
  content::WebContents offscreen_tab{3};

  BrowserWindowInterface blocker;
  blocker.profile = &profile;
  blocker.hidden = true;
  blocker.strip.active = &blocker_tab;

  BrowserWindowInterface user;
  user.profile = &profile;
  user.hidden = false;
  user.strip.active = &user_tab;

  BrowserWindowInterface created;
  created.profile = &profile;
  created.hidden = false;
  g_created_browser = &created;

  g_browsers = {&blocker, &user};
  {
    NavigateParams params;
    params.browser = &blocker;
    params.disposition = ui::mojom::WindowOpenDisposition::kNewForegroundTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &user);
    assert(params.source_contents == nullptr);
    assert(g_created_count == 0);
  }

  g_browsers = {&blocker};
  {
    NavigateParams params;
    params.browser = &blocker;
    params.disposition = ui::mojom::WindowOpenDisposition::kNewBackgroundTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &created);
    assert(params.source_contents == nullptr);
    assert(g_created_count == 1);
  }

  g_browsers = {&blocker, &user};
  {
    NavigateParams params;
    params.initiating_profile = &profile;
    params.browser = nullptr;
    params.disposition = ui::mojom::WindowOpenDisposition::kNewForegroundTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &user);
    assert(g_created_count == 1);
  }

  blocker.allow_internal = true;
  {
    NavigateParams params;
    params.browser = &blocker;
    params.disposition = ui::mojom::WindowOpenDisposition::kNewForegroundTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &blocker);
  }
  blocker.allow_internal = false;

  {
    NavigateParams params;
    params.browser = &blocker;
    params.disposition = ui::mojom::WindowOpenDisposition::kCurrentTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &blocker);
  }

  {
    NavigateParams params;
    params.browser = &blocker;
    params.source_contents = &offscreen_tab;
    params.disposition = ui::mojom::WindowOpenDisposition::kNewForegroundTab;
    BrowserWindowInterface* target = RunNavigateTarget(&params);
    assert(target == &blocker);
  }

  g_browsers = {&blocker, &user};
  assert(PromptTab(&profile) == &user_tab);
  g_browsers = {&blocker};
  assert(PromptTab(&profile) == nullptr);
  return 0;
}
"""


class HiddenWindowNavigateTests(unittest.TestCase):
    def test_cdp_and_external_navigations_skip_hidden_internal_windows(self):
        compiler = shutil.which("c++")
        if not compiler:
            self.skipTest("C++ compiler unavailable")
        patched = patched_lines(PATCH.read_text())
        get_or_create = extract_block(
            patched, "BrowserWindowInterface* GetOrCreateBrowser("
        )
        guard = extract_block(
            patched, "if (params->browser && g_ardia_hidden_from_extensions &&"
        )
        prompt_tab = extract_block(
            EXTENSIONS.read_text(), "content::WebContents* PromptTab(Profile* profile)"
        )
        with tempfile.TemporaryDirectory(prefix="ardia-hidden-nav-") as directory:
            root = Path(directory)
            (root / "get_or_create.inc").write_text(get_or_create + "\n")
            (root / "navigate_guard.inc").write_text(guard + "\n")
            (root / "prompt_tab.inc").write_text(prompt_tab + "\n")
            source = root / "harness.cc"
            source.write_text(HARNESS)
            binary = root / "harness"
            subprocess.run(
                [
                    compiler,
                    "-std=c++20",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-I",
                    directory,
                    str(source),
                    "-o",
                    str(binary),
                ],
                check=True,
            )
            subprocess.run([str(binary)], check=True, timeout=5)

    def test_navigate_guard_precedes_source_contents_fallback(self):
        patch_text = PATCH.read_text()
        patched = patched_lines(patch_text)
        init_idx = patched.index("  DCHECK(params->initiating_profile);")
        guard_idx = patched.index(
            "  if (params->browser && g_ardia_hidden_from_extensions &&"
        )
        chromeos_idx = patched.index("#if BUILDFLAG(IS_CHROMEOS)", init_idx)
        self.assertLess(init_idx, guard_idx)
        self.assertLess(guard_idx, chromeos_idx)
        between = patched[init_idx:guard_idx]
        self.assertNotIn("params->source_contents =", between)
        self.assertNotIn("GetActiveWebContents()", between)

    def test_ardiacore_wires_hidden_navigate_opt_in_and_skips_internal_quit_host(self):
        seams = SEAMS.read_text()
        self.assertIn("g_ardia_allows_hidden_navigate = &AllowsHiddenNavigate;", seams)
        self.assertIn("host->allowing_internal_navigate()", seams)
        window = WINDOW.read_text()
        self.assertIn("ScopedAllowInternalNavigate()", window)
        close = CLOSE.read_text()
        quit_fn = extract_block(close, "void ConfirmQuitWithDownloads(")
        self.assertIn("host->internal()", quit_fn)
        self.assertIn("(*it)->internal()", quit_fn)


if __name__ == "__main__":
    unittest.main()
