#include <cstdio>
#include <cstdlib>
#include <functional>
#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#define CHECK(cond)                                                          \
  do {                                                                       \
    if (!(cond)) {                                                           \
      std::fprintf(stderr, "CHECK failed at %s:%d: %s\n", __FILE__, __LINE__, \
                   #cond);                                                   \
      std::abort();                                                          \
    }                                                                        \
  } while (0)

#include "base/functional/bind.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_devtools_sessions.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_screenshot.h"
#include "chrome/browser/ardia/ac_cli_screenshot_som.h"
#include "chrome/browser/ardia/ac_cli_visible_tabs.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "ui/gfx/codec/webp_codec.h"

AC_ARGS_CALL(ac_cli_devtools_open);
AC_ARGS_CALL(ac_cli_devtools_send);

namespace ardia {

static bool g_any_frame_refused = false;
static std::map<CliPolicyWatch*, std::function<void()>> g_policy_watches;

EngineCliCounts& CliCounts() {
  static EngineCliCounts c;
  return c;
}
base::DictValue EngineCliTotals() { return base::DictValue(); }
struct FakeCliOp {
  std::string owner;
  base::OnceClosure cancel;
};
static std::map<int, FakeCliOp> g_cli_ops;
static int g_next_cli_op = 1;

int RegisterCliOp(std::string_view owner, base::OnceClosure cancel) {
  const int id = g_next_cli_op++;
  g_cli_ops.emplace(id, FakeCliOp{std::string(owner), std::move(cancel)});
  return id;
}
void FinishCliOp(int id) { g_cli_ops.erase(id); }
int CancelCliOps(std::string_view owner) {
  std::vector<base::OnceClosure> cancels;
  for (auto it = g_cli_ops.begin(); it != g_cli_ops.end();) {
    if (it->second.owner == owner) {
      cancels.push_back(std::move(it->second.cancel));
      it = g_cli_ops.erase(it);
    } else {
      ++it;
    }
  }
  for (auto& fn : cancels) std::move(fn).Run();
  return static_cast<int>(cancels.size());
}
int CancelAllCliOps() {
  std::vector<base::OnceClosure> cancels;
  for (auto& [id, op] : g_cli_ops) cancels.push_back(std::move(op.cancel));
  g_cli_ops.clear();
  for (auto& fn : cancels) std::move(fn).Run();
  return static_cast<int>(cancels.size());
}
std::optional<std::string> CliTabRefusal(content::WebContents*) { return std::nullopt; }
bool CliFrameRefused(content::RenderFrameHost*) { return false; }
bool CliAnyFrameRefused(content::WebContents*) { return g_any_frame_refused; }
bool CliShowsLocalFile(content::WebContents* contents) {
  return contents && !contents->IsBeingDestroyed() &&
         (contents->GetVisibleURL().SchemeIsFile() ||
          contents->GetLastCommittedURL().SchemeIsFile());
}
bool CliRefusedUrl(const GURL& url) {
  return url.SchemeIs("chrome") || url.SchemeIs("chrome-untrusted") ||
         url.SchemeIs("devtools") || url.SchemeIs("chrome-search");
}
bool CliPluginRefusedUrl(const GURL& url) {
  if (url.SchemeIs("blob") && url.spec().size() > 5) {
    GURL inner(url.spec().substr(5));
    return inner.SchemeIsFile() || CliPluginRefusedUrl(inner);
  }
  if (url.SchemeIs("filesystem") && url.spec().size() > 11) {
    GURL inner(url.spec().substr(11));
    return inner.SchemeIsFile() || CliPluginRefusedUrl(inner);
  }
  return CliRefusedUrl(url) || url.SchemeIs("ardia") ||
         url.SchemeIs("chrome-native") || url.SchemeIs("chrome-extension") ||
         url.SchemeIs("view-source");
}
bool CliShowsPluginRefusedUrl(content::WebContents* contents) {
  return contents && !contents->IsBeingDestroyed() &&
         (CliPluginRefusedUrl(contents->GetVisibleURL()) ||
          CliPluginRefusedUrl(contents->GetLastCommittedURL()));
}
bool CliRemoteDebuggingAllowed() { return true; }
bool ValidCliOwner(std::string_view) { return true; }
CliPolicyWatch::CliPolicyWatch(content::WebContents*, base::RepeatingClosure changed)
    : changed_(std::move(changed)) {
  g_policy_watches[this] = [this]() { this->Changed(); };
}
CliPolicyWatch::~CliPolicyWatch() {
  g_policy_watches.erase(this);
}
void CliPolicyWatch::Changed() {
  changed_.Run();
  ++pending_rechecks_;
}
void CliPolicyWatch::MatcherInstalled() {}
void CliPolicyWatch::Settled() {
  if (pending_rechecks_ > 0) --pending_rechecks_;
}

base::ScopedClosureRunner KeepTabVisible(content::WebContents*) {
  return base::ScopedClosureRunner();
}

base::ScopedClosureRunner RefreshScreenshotGeometry(
    content::WebContents* contents,
    const ScreenshotOptions& options,
    ScreenshotGeometryDone done) {
  RefreshedScreenshotGeometry geo;
  geo.main_nav_seq = RefStore::MainNavSeqOf(contents);
  if (const PageDeltaCache* cache = PageDeltaCache::FromWebContents(contents)) {
    if (const PageSnapshotRecord* latest = cache->latest()) {
      geo.viewport = latest->viewport;
    }
  }
  if (!options.ref.empty()) {
    if (const RefStore* store = RefStore::FromWebContents(contents)) {
      geo.ref_box = store->LookupBox(options.ref);
    }
    if (!geo.ref_box) {
      std::move(done).Run(base::unexpected("unknown ref; take a new snapshot"));
      return base::ScopedClosureRunner();
    }
  }
  if (options.marks) {
    geo.som_items = PageDeltaCache::LatestVisibleInteractiveOf(contents);
  }
  std::move(done).Run(std::move(geo));
  return base::ScopedClosureRunner();
}

std::string ClippedUtf8(const std::string& text, size_t max_bytes) {
  return text.size() <= max_bytes ? text : text.substr(0, max_bytes);
}

RefStore::RefStore(content::WebContents* contents)
    : content::WebContentsUserData<RefStore>(*contents),
      content::WebContentsObserver(contents) {}
RefStore::~RefStore() = default;
void RefStore::DidFinishNavigation(content::NavigationHandle*) {}
std::optional<gfx::RectF> RefStore::LookupBox(std::string_view) const {
  return std::nullopt;
}
uint64_t RefStore::MainNavSeqOf(content::WebContents*) { return 1; }
WEB_CONTENTS_USER_DATA_KEY_IMPL(RefStore);

PageDeltaHistory::PageDeltaHistory() = default;
PageDeltaHistory::~PageDeltaHistory() = default;
const PageSnapshotRecord* PageDeltaHistory::Latest() const { return nullptr; }
const PageSnapshotRecord* PageDeltaHistory::LatestGeometry() const {
  return nullptr;
}
PageDeltaCache::PageDeltaCache(content::WebContents* contents)
    : content::WebContentsUserData<PageDeltaCache>(*contents),
      content::WebContentsObserver(contents) {}
PageDeltaCache::~PageDeltaCache() = default;
void PageDeltaCache::DidFinishNavigation(content::NavigationHandle*) {}
void PageDeltaCache::PrimaryPageChanged(content::Page&) {}
void PageDeltaCache::RenderFrameHostChanged(content::RenderFrameHost*,
                                            content::RenderFrameHost*) {}
WEB_CONTENTS_USER_DATA_KEY_IMPL(PageDeltaCache);

std::vector<PageSnapshotItem> PageDeltaCache::LatestVisibleInteractiveOf(
    content::WebContents*) {
  return {};
}

static void TriggerAllPolicyWatches() {
  std::vector<CliPolicyWatch*> keys;
  for (const auto& [k, v] : g_policy_watches) keys.push_back(k);
  for (CliPolicyWatch* k : keys) {
    auto it = g_policy_watches.find(k);
    if (it != g_policy_watches.end()) it->second();
  }
}

}

namespace {

using CopyDone = base::OnceCallback<void(const content::CopyFromSurfaceResult&)>;
using ShotResult = base::expected<base::DictValue, std::string>;

void CountShot(int* ok, ShotResult res) {
  CHECK(res.has_value());
  ++(*ok);
}

void FinishCopy(CopyDone done, int width, int height) {
  content::CopyFromSurfaceSuccess ok;
  ok.bitmap = {width, height};
  std::move(done).Run(ok);
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
}

void CommitNextFrame(content::RenderFrameHost& frame) {
  CHECK(frame.visual_callbacks.size() == 1);
  auto cb = std::move(frame.visual_callbacks[0]);
  frame.visual_callbacks.clear();
  std::move(cb).Run(true);
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
}

void TestFrameReadyAloneNeverMakesAFrameReusable() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_REUSE";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  std::vector<CopyDone> pending;
  wc.view.async_copy_handler = [&](const gfx::Rect&, const gfx::Size&,
                                   CopyDone cb) {
    pending.push_back(std::move(cb));
  };
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(pending.size() == 1);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  CommitNextFrame(main_rfh);
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  CHECK(ok == 2);

  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  CHECK(ok == 3);

  content::NavigationHandle subframe_nav;
  subframe_nav.primary_main = false;
  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(pending.size() == 1);
  wc.NotifyDidFinishNavigation(&subframe_nav);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  CHECK(ok == 4);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  CHECK(ok == 5);

  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  pending.clear();
  wc.NotifyDidFinishNavigation(&subframe_nav);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(pending.size() == 1);
  FinishCopy(std::move(pending[0]), 800, 600);
  CHECK(ok == 7);
  base::OneShotTimer::ClearAll();
}

void TestReuseNeedsTheGeometryItsFrameWasCopiedAt() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_REUSE_GEOMETRY";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  std::vector<CopyDone> pending;
  wc.view.async_copy_handler = [&](const gfx::Rect&, const gfx::Size&,
                                   CopyDone cb) {
    pending.push_back(std::move(cb));
  };
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;
  auto finish = [&](int width, int height) {
    CHECK(pending.size() == 1);
    FinishCopy(std::move(pending[0]), width, height);
    pending.clear();
  };

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  finish(800, 600);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  finish(800, 600);
  CHECK(ok == 2);

  wc.view.view_bounds = gfx::Rect(0, 0, 1000, 700);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CHECK(pending.empty());
  CommitNextFrame(main_rfh);
  finish(1000, 700);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  finish(1000, 700);
  CHECK(ok == 4);

  wc.view.dsf = 2.0;
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CHECK(pending.empty());
  CommitNextFrame(main_rfh);
  finish(2000, 1400);
  CHECK(ok == 5);
  base::OneShotTimer::ClearAll();
}

void PresentHeldFrames(content::RenderFrameHost& frame,
                       const gfx::PresentationFeedback& feedback) {
  auto held = std::move(frame.widget.presentations);
  frame.widget.presentations.clear();
  for (auto& cb : held) {
    blink::ReportForcedRedrawPresentation(std::move(cb), feedback);
  }
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
}

void TestDiscardedPresentationNeverEnablesReuse() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_DISCARDED";
  main_rfh.widget.auto_present = false;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(ok == 1);
  CHECK(main_rfh.widget.presentations.size() == 1);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Failure());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 2);
  CHECK(main_rfh.widget.presentation_requests == 2);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 3);
  base::OneShotTimer::ClearAll();
}

void TestAResizeNeedsAPresentationAtTheNewGeometry() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_RESIZE_PRESENT";
  main_rfh.widget.auto_present = false;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(ok == 1);
  CHECK(main_rfh.widget.presentation_requests == 1);
  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 2);

  wc.view.view_bounds = gfx::Rect(0, 0, 1000, 700);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CHECK(main_rfh.widget.presentation_requests == 2);
  CommitNextFrame(main_rfh);
  CHECK(ok == 3);

  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 4);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 5);
  base::OneShotTimer::ClearAll();
}

void TestCopyBeforePresentationNeverEnablesReuse() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_PRESENT";
  main_rfh.widget.auto_present = false;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(ok == 1);

  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 2);
  CHECK(main_rfh.widget.presentations.size() == 1);
  CHECK(main_rfh.widget.presentation_requests == 1);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 3);

  content::NavigationHandle subframe_nav;
  subframe_nav.primary_main = false;
  wc.NotifyDidFinishNavigation(&subframe_nav);
  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(ok == 4);
  CHECK(main_rfh.widget.presentations.size() == 1);
  wc.NotifyDidFinishNavigation(&subframe_nav);
  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 5);
  CHECK(main_rfh.widget.presentations.size() == 1);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Failure());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 6);
  CHECK(main_rfh.widget.presentations.size() == 1);

  PresentHeldFrames(main_rfh, gfx::PresentationFeedback::Presented());
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 7);

  const int requests = main_rfh.widget.presentation_requests;
  wc.NotifyVisibilityChanged(content::Visibility::HIDDEN);
  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  CHECK(ok == 8);
  CHECK(main_rfh.widget.presentation_requests == requests);
  base::OneShotTimer::ClearAll();
}

void TestCrossProcessFrameForcesAFreshCapture() {
  content::RenderProcessHost page_process;
  content::RenderProcessHost iframe_process;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_OOPIF";
  main_rfh.process = &page_process;
  content::RenderFrameHost child_rfh;
  child_rfh.token = "CHILD_OOPIF";
  child_rfh.parent = &main_rfh;
  child_rfh.process = &iframe_process;
  main_rfh.children = {&child_rfh};
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  ardia::ScreenshotOptions fresh;
  ardia::ScreenshotOptions reuse;
  reuse.fresh_frame = false;
  int ok = 0;

  ardia::CaptureTabScreenshot(&wc, fresh, base::BindOnce(&CountShot, &ok));
  CommitNextFrame(main_rfh);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  CHECK(ok == 3);

  child_rfh.process = &page_process;
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 4);

  main_rfh.children.clear();
  wc.NotifyRenderFrameDeleted(&child_rfh);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.size() == 1);
  CommitNextFrame(main_rfh);
  ardia::CaptureTabScreenshot(&wc, reuse, base::BindOnce(&CountShot, &ok));
  CHECK(main_rfh.visual_callbacks.empty());
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ok == 6);
  base::OneShotTimer::ClearAll();
}

void SendCdpScreenshot(int session,
                       std::optional<base::DictValue>* sent,
                       std::optional<std::string>* failed) {
  ardia::ArgsCall call;
  call.args_.Set("owner", std::string("cdp-owner"))
      .Set("session", session)
      .Set("method", std::string("Page.captureScreenshot"));
  call.reply_.on_ok = [sent](base::DictValue value) { *sent = std::move(value); };
  call.reply_.on_err = [failed](std::string error) { *failed = std::move(error); };
  ac_cli_devtools_send(call);
}

void TestOffscreenCdpScreenshotKeepsTheQueueCap() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_CDP";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  wc.visibility = content::Visibility::HIDDEN;
  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;
  ardia::StubTab() = &wc;
  ardia::CdpSession::Forwarded().clear();

  std::optional<int> session;
  ardia::ArgsCall open;
  open.args_.Set("owner", std::string("cdp-owner"))
      .Set("tab", 1)
      .Set("scope", std::string("full"));
  open.reply_.on_ok = [&](base::DictValue value) {
    session = value.FindInt("session");
  };
  ac_cli_devtools_open(open);
  CHECK(session.has_value());

  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    SendCdpScreenshot(*session, &sent, &failed);
    CommitNextFrame(main_rfh);
    CHECK(sent.has_value());
    CHECK(sent->FindBool("offscreen") == true);
  }

  int fillers = 0;
  auto fill = [&](size_t count) {
    for (size_t i = 0; i < count; ++i) {
      ardia::ScreenshotOptions opts;
      opts.owner = "filler";
      ardia::CaptureTabScreenshot(&wc, opts,
                                  base::BindOnce(&CountShot, &fillers));
    }
  };
  auto drain_fillers = [&]() {
    while (!main_rfh.visual_callbacks.empty()) {
      auto cbs = std::move(main_rfh.visual_callbacks);
      main_rfh.visual_callbacks.clear();
      for (auto& cb : cbs) {
        std::move(cb).Run(true);
      }
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    }
  };

  fill(4 + 16);
  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    SendCdpScreenshot(*session, &sent, &failed);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed == std::string(ardia::kScreenshotQueueFull));
  }
  drain_fillers();
  CHECK(fillers == 20);

  fill(4);
  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    SendCdpScreenshot(*session, &sent, &failed);
    ardia::CancelCliOps("cdp-owner");
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed == std::string(ardia::kScreenshotCancelled));
  }
  drain_fillers();
  CHECK(fillers == 24);

  fill(4);
  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    SendCdpScreenshot(*session, &sent, &failed);
    base::OneShotTimer::AdvanceAndRun(base::Seconds(10));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed == std::string(ardia::kScreenshotQueueTimedOut));
  }
  drain_fillers();
  CHECK(fillers == 28);

  CHECK(ardia::CdpSession::Forwarded().empty());

  {
    const std::string over_cap = "the reply is 1200000" +
                                 std::string(ardia::kCdpReplyOverCap) +
                                 "; ask for less";
    ardia::CdpSession::NextError() = over_cap;
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("cdp-owner"))
        .Set("session", *session)
        .Set("method", std::string("DOM.getDocument"));
    call.reply_.on_ok = [&](base::DictValue value) { sent = std::move(value); };
    call.reply_.on_err = [&](std::string error) { failed = std::move(error); };
    ac_cli_devtools_send(call);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!failed.has_value());
    CHECK(sent.has_value());
    CHECK(sent->FindString("refused") &&
          *sent->FindString("refused") == "reply_too_large");
    CHECK(sent->FindString("message") &&
          *sent->FindString("message") == over_cap);
    CHECK(!sent->Find("result"));
  }
  {
    ardia::CdpSession::NextError() = std::string("No node with given id");
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("cdp-owner"))
        .Set("session", *session)
        .Set("method", std::string("DOM.describeNode"));
    call.reply_.on_ok = [&](base::DictValue value) { sent = std::move(value); };
    call.reply_.on_err = [&](std::string error) { failed = std::move(error); };
    ac_cli_devtools_send(call);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed == std::string("No node with given id"));
  }
  auto send_webp_shot = [&](size_t encoded_bytes, std::optional<base::DictValue>* sent,
                            std::optional<std::string>* failed) {
    gfx::WebpCodec::ResetCalls();
    gfx::WebpCodec::override_encode = [encoded_bytes](const SkBitmap&, int, int)
        -> std::optional<std::vector<uint8_t>> {
      return std::vector<uint8_t>(encoded_bytes, 0x42);
    };
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("cdp-owner"))
        .Set("session", *session)
        .Set("method", std::string("Page.captureScreenshot"))
        .Set("params", base::DictValue().Set("format", std::string("webp")));
    call.reply_.on_ok = [sent](base::DictValue value) { *sent = std::move(value); };
    call.reply_.on_err = [failed](std::string error) { *failed = std::move(error); };
    ac_cli_devtools_send(call);
    CommitNextFrame(main_rfh);
    gfx::WebpCodec::ResetCalls();
  };
  for (size_t encoded : {size_t{2 * 1024 * 1024}, size_t{700 * 1024}}) {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    send_webp_shot(encoded, &sent, &failed);
    CHECK(!failed.has_value());
    CHECK(sent.has_value());
    CHECK(sent->FindString("refused") &&
          *sent->FindString("refused") == "reply_too_large");
    CHECK(sent->FindString("message") &&
          *sent->FindString("message") == ardia::kScreenshotTooBig);
  }
  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    send_webp_shot(650 * 1024, &sent, &failed);
    CHECK(!failed.has_value());
    CHECK(sent.has_value());
    CHECK(sent->FindBool("offscreen") == true);
    const base::DictValue* result = sent->FindDict("result");
    CHECK(result && result->FindString("data"));
    CHECK(result->FindString("data")->size() <= 900 * 1024 - 1024);
  }
  ardia::CdpSession::Forwarded().clear();
  CHECK(ardia::ScreenshotFailureIsFinal(ardia::kScreenshotTooBig));
  CHECK(!ardia::ScreenshotFailureIsFinal("the tab lost its page view"));
  ardia::CloseAllCliDevToolsSessions();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(ardia::LiveCliDevToolsSessions() == 0);
  content::DevToolsAgentHost::g_instance = nullptr;
  ardia::StubTab() = nullptr;
  base::OneShotTimer::ClearAll();
}

void TestAnUncopyableSurfaceIsNeverForwardedToChromium() {
  for (content::Visibility visibility :
       {content::Visibility::HIDDEN, content::Visibility::OCCLUDED}) {
    content::RenderFrameHost main_rfh;
    main_rfh.token = "MAIN_STUCK";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
    wc.visibility = visibility;
    int copies = 0;
    wc.view.copy_handler = [&](const gfx::Rect&, const gfx::Size&)
        -> content::CopyFromSurfaceResult {
      ++copies;
      return base::unexpected(content::CopyFromSurfaceError::kTimeout);
    };
    content::DevToolsAgentHost host;
    host.contents = &wc;
    content::DevToolsAgentHost::g_instance = &host;
    ardia::StubTab() = &wc;
    ardia::CdpSession::Forwarded().clear();

    std::optional<int> session;
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("cdp-owner"))
        .Set("tab", 1)
        .Set("scope", std::string("full"));
    open.reply_.on_ok = [&](base::DictValue value) {
      session = value.FindInt("session");
    };
    ac_cli_devtools_open(open);
    CHECK(session.has_value());

    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    SendCdpScreenshot(*session, &sent, &failed);
    CommitNextFrame(main_rfh);
    CommitNextFrame(main_rfh);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(copies == 2);
    CHECK(ardia::CdpSession::Forwarded().empty());
    CHECK(!sent.has_value());
    CHECK(failed == std::string("the page's surface couldn't be copied (timeout)"));
    CHECK(ardia::ScreenshotSlotsInUseForTesting() == 0);

    ardia::CloseAllCliDevToolsSessions();
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::LiveCliDevToolsSessions() == 0);
    content::DevToolsAgentHost::g_instance = nullptr;
    ardia::StubTab() = nullptr;
    base::OneShotTimer::ClearAll();
  }
  CHECK(ardia::ScreenshotFailureIsFinal(
      "the page's surface couldn't be copied (timeout)"));
  CHECK(ardia::ScreenshotFailureIsFinal(
      "the page's surface couldn't be copied (empty)"));
  CHECK(!ardia::ScreenshotFailureIsFinal("the tab lost its page view"));
}

void TestScreenshotMaxEdgeAndFreshFrame() {
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(1440, 900), 2.0f, 1024);
    CHECK(out.width() == 1024);
    CHECK(out.height() == 640);
  }
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(800, 1600), 1.0f, 800);
    CHECK(out.width() == 400);
    CHECK(out.height() == 800);
  }
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(82, 41), 1.0f, 64);
    CHECK(out.width() == 64);
    CHECK(out.height() == 32);
  }
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(1920, 1080), 1.0f, 1000);
    CHECK(out.width() == 1000);
    CHECK(out.height() == 562);
  }
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(1080, 1920), 1.0f, 1000);
    CHECK(out.width() == 562);
    CHECK(out.height() == 1000);
  }
  {
    const gfx::Size out =
        ardia::ComputeScreenshotOutputSize(gfx::Size(640, 480), 1.0f, 1024);
    CHECK(out.width() == 640);
    CHECK(out.height() == 480);
  }
  {
    std::string err;
    base::DictValue good;
    good.Set("maxEdge", 1024).Set("freshFrame", false);
    auto parsed = ardia::ScreenshotOptionsFromArgs(good, &err);
    CHECK(parsed.has_value());
    CHECK(parsed->max_edge == 1024);
    CHECK(parsed->fresh_frame == false);

    base::DictValue whole_double;
    whole_double.Set("maxEdge", 640.0);
    auto parsed_double = ardia::ScreenshotOptionsFromArgs(whole_double, &err);
    CHECK(parsed_double.has_value());
    CHECK(parsed_double->max_edge == 640);

    base::DictValue fractional_double;
    fractional_double.Set("maxEdge", 640.5);
    CHECK(!ardia::ScreenshotOptionsFromArgs(fractional_double, &err).has_value());

    base::DictValue too_small;
    too_small.Set("maxEdge", 32);
    CHECK(!ardia::ScreenshotOptionsFromArgs(too_small, &err).has_value());

    base::DictValue too_big;
    too_big.Set("maxEdge", 9000);
    CHECK(!ardia::ScreenshotOptionsFromArgs(too_big, &err).has_value());

    base::DictValue bad_fresh;
    bad_fresh.Set("freshFrame", "no");
    CHECK(!ardia::ScreenshotOptionsFromArgs(bad_fresh, &err).has_value());
  }

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_SHOT";
  content::RenderFrameHost child_rfh;
  child_rfh.token = "CHILD_SHOT";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.dsf = 2.0;
  wc.view.view_bounds = gfx::Rect(0, 0, 1440, 900);
  wc.visibility = content::Visibility::VISIBLE;
  auto& view = wc.view;

  const auto start_downscaled = ardia::CliCounts().screenshots_downscaled;
  const auto start_instant = ardia::CliCounts().screenshots_instant;
  const auto start_fallbacks = ardia::CliCounts().screenshots_instant_fallbacks;

  {
    ardia::ScreenshotOptions opts;
    opts.max_edge = 1024;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindInt("width") == 1024);
    CHECK(got->FindInt("height") == 640);
    CHECK(got->FindBool("freshFrame") == true);
    CHECK(ardia::CliCounts().screenshots_instant_fallbacks == start_fallbacks + 1);
    CHECK(ardia::CliCounts().screenshots_downscaled == start_downscaled + 1);
  }

  {
    view.copy_requests.clear();
    ardia::ScreenshotOptions opts;
    opts.max_edge = 1024;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.empty());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindInt("width") == 1024);
    CHECK(got->FindInt("height") == 640);
    CHECK(got->FindBool("freshFrame") == false);
    CHECK(view.copy_requests.size() == 1);
    CHECK(view.copy_requests[0].second.width() == 1024);
    CHECK(ardia::CliCounts().screenshots_instant == start_instant + 1);
    CHECK(ardia::CliCounts().screenshots_downscaled == start_downscaled + 2);
  }

  {
    wc.NotifyRenderFrameDeleted(&child_rfh);
    ardia::ScreenshotOptions opts;
    opts.max_edge = 800;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindBool("freshFrame") == true);
    CHECK(ardia::CliCounts().screenshots_instant_fallbacks == start_fallbacks + 2);
  }

  {
    content::NavigationHandle nav;
    wc.NotifyDidFinishNavigation(&nav);
    ardia::ScreenshotOptions opts;
    opts.max_edge = 800;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindBool("freshFrame") == true);
    CHECK(ardia::CliCounts().screenshots_instant_fallbacks == start_fallbacks + 3);
  }

  {
    view.copy_requests.clear();
    int attempts = 0;
    view.copy_handler = [&](const gfx::Rect&, const gfx::Size& output)
        -> content::CopyFromSurfaceResult {
      ++attempts;
      if (attempts == 1) {
        return base::unexpected(
            content::CopyFromSurfaceError::kVizSentEmptyBitmap);
      }
      content::CopyFromSurfaceSuccess ok;
      ok.bitmap = {output.width(), output.height()};
      return ok;
    };
    ardia::ScreenshotOptions opts;
    opts.max_edge = 800;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindInt("width") == 800);
    CHECK(got->FindBool("freshFrame") == true);
    CHECK(attempts == 2);
    CHECK(ardia::CliCounts().screenshots_instant_fallbacks == start_fallbacks + 4);
    view.copy_handler = nullptr;
  }

  {
    wc.NotifyVisibilityChanged(content::Visibility::HIDDEN);
    ardia::ScreenshotOptions opts;
    opts.max_edge = 640;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindBool("hidden") == true);
    CHECK(got->FindInt("width") == 640);
  }

  {
    wc.NotifyVisibilityChanged(content::Visibility::VISIBLE);
    ardia::ScreenshotOptions prime;
    prime.fresh_frame = true;
    std::optional<base::DictValue> primed;
    ardia::CaptureTabScreenshot(
        &wc, prime,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &primed));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto prime_cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(prime_cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(primed.has_value());

    std::vector<base::OnceCallback<void(const content::CopyFromSurfaceResult&)>>
        pending_copies;
    size_t peak_inflight = 0;
    view.async_copy_handler =
        [&](const gfx::Rect&, const gfx::Size&,
            base::OnceCallback<void(const content::CopyFromSurfaceResult&)> cb) {
          pending_copies.push_back(std::move(cb));
          if (pending_copies.size() > peak_inflight) {
            peak_inflight = pending_copies.size();
          }
        };
    int succeeded = 0;
    int cancelled = 0;
    for (int i = 0; i < 6; ++i) {
      ardia::ScreenshotOptions opts;
      opts.max_edge = 512;
      opts.fresh_frame = false;
      opts.owner = i == 4 ? "cancel-me" : "keep-me";
      ardia::CaptureTabScreenshot(
          &wc, opts,
          base::BindOnce(
              [](int* ok_count, int* cancel_count,
                 base::expected<base::DictValue, std::string> res) {
                if (res.has_value()) {
                  ++(*ok_count);
                } else {
                  CHECK(res.error() == "cancelled");
                  ++(*cancel_count);
                }
              },
              &succeeded, &cancelled));
    }
    CHECK(pending_copies.size() == 4);
    CHECK(peak_inflight == 4);
    ardia::CancelCliOps("cancel-me");
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(cancelled == 1);
    while (!pending_copies.empty()) {
      auto batch = std::move(pending_copies);
      pending_copies.clear();
      for (auto& cb : batch) {
        content::CopyFromSurfaceSuccess ok;
        ok.bitmap = {512, 320};
        std::move(cb).Run(ok);
      }
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    }
    CHECK(peak_inflight == 4);
    CHECK(succeeded == 5);
    CHECK(cancelled == 1);
    view.async_copy_handler = nullptr;
  }

  {
    std::vector<base::OnceCallback<void(const content::CopyFromSurfaceResult&)>>
        pending_copies;
    size_t peak_inflight = 0;
    view.async_copy_handler =
        [&](const gfx::Rect&, const gfx::Size&,
            base::OnceCallback<void(const content::CopyFromSurfaceResult&)> cb) {
          pending_copies.push_back(std::move(cb));
          if (pending_copies.size() > peak_inflight) {
            peak_inflight = pending_copies.size();
          }
        };
    int succeeded = 0;
    int cancelled = 0;
    for (int i = 0; i < 5; ++i) {
      ardia::ScreenshotOptions opts;
      opts.max_edge = 512;
      opts.fresh_frame = false;
      opts.owner = i == 0 ? "cancel-active" : "keep-active";
      ardia::CaptureTabScreenshot(
          &wc, opts,
          base::BindOnce(
              [](int* ok_count, int* cancel_count,
                 base::expected<base::DictValue, std::string> res) {
                if (res.has_value()) {
                  ++(*ok_count);
                } else {
                  CHECK(res.error() == "cancelled");
                  ++(*cancel_count);
                }
              },
              &succeeded, &cancelled));
    }
    CHECK(pending_copies.size() == 4);
    const int64_t one_copy = ardia::ScreenshotReservationBytes(gfx::Size(512, 320));
    CHECK(ardia::ScreenshotBytesInFlightForTesting() == 4 * one_copy);
    ardia::CancelCliOps("cancel-active");
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(cancelled == 1);
    CHECK(pending_copies.size() == 5);
    CHECK(ardia::ScreenshotBytesInFlightForTesting() == 5 * one_copy);
    auto first = std::move(pending_copies[0]);
    pending_copies.erase(pending_copies.begin());
    {
      content::CopyFromSurfaceSuccess ok;
      ok.bitmap = {512, 320};
      std::move(first).Run(ok);
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(pending_copies.size() == 4);
    CHECK(ardia::ScreenshotBytesInFlightForTesting() == 4 * one_copy);
    while (!pending_copies.empty()) {
      auto batch = std::move(pending_copies);
      pending_copies.clear();
      for (auto& cb : batch) {
        content::CopyFromSurfaceSuccess ok;
        ok.bitmap = {512, 320};
        std::move(cb).Run(ok);
      }
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    }
    CHECK(peak_inflight == 5);
    CHECK(succeeded == 4);
    CHECK(cancelled == 1);
    CHECK(ardia::ScreenshotBytesInFlightForTesting() == 0);
    view.async_copy_handler = nullptr;
  }

  {
    ardia::TriggerAllPolicyWatches();
    ardia::ScreenshotOptions opts;
    opts.max_edge = 512;
    opts.fresh_frame = false;
    std::optional<base::DictValue> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::DictValue>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(res.has_value());
              *out = std::move(*res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    CHECK(got->FindBool("freshFrame") == true);
  }

  {
    std::optional<std::string> err_out;
    ardia::ScreenshotOptions opts;
    opts.fresh_frame = true;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<std::string>* out,
               base::expected<base::DictValue, std::string> res) {
              CHECK(!res.has_value());
              *out = res.error();
            },
            &err_out));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    ardia::g_any_frame_refused = true;
    ardia::TriggerAllPolicyWatches();
    ardia::g_any_frame_refused = false;
    auto stale_cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(stale_cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(err_out.has_value());
    CHECK(*err_out == "a frame in this tab can't be captured");
  }
  base::OneShotTimer::ClearAll();
}


void TestScreenshotWebpQueueCapAndDeadline() {
  {
    std::string err;
    base::DictValue webp_args;
    webp_args.Set("format", "webp").Set("quality", 75);
    auto parsed = ardia::ScreenshotOptionsFromArgs(webp_args, &err);
    CHECK(parsed.has_value());
    CHECK(parsed->format == ardia::ScreenshotFormat::kWebp);
    CHECK(parsed->quality == 75);

    base::DictValue cdp_webp;
    cdp_webp.Set("format", "webp").Set("quality", 60);
    auto parsed_cdp = ardia::ScreenshotOptionsFromCdp(cdp_webp);
    CHECK(parsed_cdp.has_value());
    CHECK(parsed_cdp->format == ardia::ScreenshotFormat::kWebp);

    base::DictValue bad_fmt;
    bad_fmt.Set("format", "bmp");
    CHECK(!ardia::ScreenshotOptionsFromArgs(bad_fmt, &err).has_value());
    CHECK(err == "format must be png, jpeg or webp");
  }

  {
    content::RenderFrameHost main_rfh;
    main_rfh.token = "MAIN_W18_SHOT";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    wc.view.dsf = 1.0;
    wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
    wc.visibility = content::Visibility::VISIBLE;

    {
      ardia::ScreenshotOptions opts;
      opts.format = ardia::ScreenshotFormat::kWebp;
      opts.quality = 75;
      std::optional<base::DictValue> got;
      ardia::CaptureTabScreenshot(
          &wc, opts,
          base::BindOnce(
              [](std::optional<base::DictValue>* out,
                 base::expected<base::DictValue, std::string> res) {
                CHECK(res.has_value());
                *out = std::move(*res);
              },
              &got));
      CHECK(main_rfh.visual_callbacks.size() == 1);
      auto cb = std::move(main_rfh.visual_callbacks[0]);
      main_rfh.visual_callbacks.clear();
      std::move(cb).Run(true);
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(got.has_value());
      CHECK(got->FindString("format") && *got->FindString("format") == "webp");
    }

    {
      int attempts = 0;
      wc.view.copy_handler = [&](const gfx::Rect&, const gfx::Size& output)
          -> content::CopyFromSurfaceResult {
        ++attempts;
        if (attempts <= 2) {
          return base::unexpected(
              content::CopyFromSurfaceError::kVizSentEmptyBitmap);
        }
        content::CopyFromSurfaceSuccess ok;
        ok.bitmap = {output.width(), output.height()};
        return ok;
      };
      ardia::ScreenshotOptions opts;
      opts.format = ardia::ScreenshotFormat::kWebp;
      opts.fresh_frame = false;
      std::optional<base::DictValue> got;
      ardia::CaptureTabScreenshot(
          &wc, opts,
          base::BindOnce(
              [](std::optional<base::DictValue>* out,
                 base::expected<base::DictValue, std::string> res) {
                CHECK(res.has_value());
                *out = std::move(*res);
              },
              &got));
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(main_rfh.visual_callbacks.size() == 1);
      auto cb1 = std::move(main_rfh.visual_callbacks[0]);
      main_rfh.visual_callbacks.clear();
      std::move(cb1).Run(true);
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(main_rfh.visual_callbacks.size() == 1);
      auto cb2 = std::move(main_rfh.visual_callbacks[0]);
      main_rfh.visual_callbacks.clear();
      std::move(cb2).Run(true);
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(attempts == 3);
      CHECK(got.has_value());
      CHECK(got->FindString("format") && *got->FindString("format") == "webp");
      wc.view.copy_handler = nullptr;
    }

    {
      int rejected = 0;
      int succeeded = 0;
      std::string last_err;
      for (int i = 0; i < 21; ++i) {
        ardia::ScreenshotOptions opts;
        opts.fresh_frame = true;
        ardia::CaptureTabScreenshot(
            &wc, opts,
            base::BindOnce(
                [](int* ok, int* fail, std::string* err,
                   base::expected<base::DictValue, std::string> res) {
                  if (res.has_value()) {
                    ++(*ok);
                  } else {
                    ++(*fail);
                    *err = res.error();
                  }
                },
                &succeeded, &rejected, &last_err));
      }
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(rejected == 1);
      CHECK(last_err == "too many screenshots in flight");
      while (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) {
          std::move(cb).Run(true);
        }
        base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      }
      CHECK(succeeded == 20);
      base::OneShotTimer::ClearAll();
    }

    {
      int timed_out = 0;
      int ok = 0;
      for (int i = 0; i < 5; ++i) {
        ardia::ScreenshotOptions opts;
        opts.fresh_frame = true;
        ardia::CaptureTabScreenshot(
            &wc, opts,
            base::BindOnce(
                [](int* ok_out, int* to_out,
                   base::expected<base::DictValue, std::string> res) {
                  if (res.has_value()) {
                    ++(*ok_out);
                  } else if (res.error().find("timed out") != std::string::npos) {
                    ++(*to_out);
                  }
                },
                &ok, &timed_out));
      }
      base::OneShotTimer::AdvanceAndRun(base::Seconds(10));
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
      CHECK(timed_out == 1);
      CHECK(ok == 4);
      base::OneShotTimer::ClearAll();
    }
  }
}

void TestFastWebpEncode() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN_W22_WEBP";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.view.dsf = 1.0;
  wc.view.view_bounds = gfx::Rect(0, 0, 800, 600);
  wc.visibility = content::Visibility::VISIBLE;

  auto run = [&](int quality, size_t max_encoded)
      -> base::expected<base::DictValue, std::string> {
    ardia::ScreenshotOptions opts;
    opts.format = ardia::ScreenshotFormat::kWebp;
    opts.quality = quality;
    opts.max_encoded_bytes = max_encoded;
    std::optional<base::expected<base::DictValue, std::string>> got;
    ardia::CaptureTabScreenshot(
        &wc, opts,
        base::BindOnce(
            [](std::optional<base::expected<base::DictValue, std::string>>* out,
               base::expected<base::DictValue, std::string> res) {
              *out = std::move(res);
            },
            &got));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto cb = std::move(main_rfh.visual_callbacks[0]);
    main_rfh.visual_callbacks.clear();
    std::move(cb).Run(true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got.has_value());
    return std::move(*got);
  };

  gfx::WebpCodec::ResetCalls();
  CHECK(run(75, 1024).has_value());
  CHECK(gfx::WebpCodec::calls.size() == 1);
  CHECK(gfx::WebpCodec::calls[0] == std::make_pair(75, 2));

  gfx::WebpCodec::ResetCalls();
  CHECK(run(99, 1024).has_value());
  CHECK(gfx::WebpCodec::calls.size() == 1);
  CHECK(gfx::WebpCodec::calls[0] == std::make_pair(99, 2));

  gfx::WebpCodec::ResetCalls();
  CHECK(run(100, 1024).has_value());
  CHECK(gfx::WebpCodec::calls.size() == 1);
  CHECK(gfx::WebpCodec::calls[0] == std::make_pair(100, 0));

  gfx::WebpCodec::ResetCalls();
  gfx::WebpCodec::override_encode = [](const SkBitmap&, int, int method)
      -> std::optional<std::vector<uint8_t>> {
    return std::vector<uint8_t>(method == 2 ? 90 : 60, 0x42);
  };
  auto retried = run(75, 100);
  CHECK(retried.has_value());
  CHECK(gfx::WebpCodec::calls.size() == 2);
  CHECK(gfx::WebpCodec::calls[0] == std::make_pair(75, 2));
  CHECK(gfx::WebpCodec::calls[1] == std::make_pair(75, 3));

  gfx::WebpCodec::ResetCalls();
  gfx::WebpCodec::override_encode = [](const SkBitmap&, int, int)
      -> std::optional<std::vector<uint8_t>> {
    return std::vector<uint8_t>(90, 0x42);
  };
  auto lossless_big = run(100, 100);
  CHECK(!lossless_big.has_value());
  CHECK(gfx::WebpCodec::calls.size() == 1);
  CHECK(gfx::WebpCodec::calls[0] == std::make_pair(100, 0));

  gfx::WebpCodec::ResetCalls();
  base::OneShotTimer::ClearAll();
}

void TestPluginDevtoolsOpenChecksLiveUrls() {
  content::RenderFrameHost main_rfh;
  content::WebContents contents;
  contents.main_frame = &main_rfh;
  main_rfh.contents = &contents;
  content::DevToolsAgentHost host;
  host.contents = &contents;
  content::DevToolsAgentHost::g_instance = &host;
  ardia::StubTab() = &contents;
  ardia::CdpSession::Forwarded().clear();

  contents.visible_url =
      GURL("chrome-extension://abcdefghijklmnopabcdefghijklmnop/bg.html");
  contents.committed_url = GURL("https://example.com/");
  {
    std::optional<std::string> err;
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("plugin-owner"))
        .Set("tab", 42)
        .Set("scope", std::string("full"))
        .Set("localFiles", false);
    open.reply_.on_err = [&](std::string msg) { err = std::move(msg); };
    ac_cli_devtools_open(open);
    CHECK(err.has_value());
  }

  contents.visible_url = GURL("https://example.com/");
  contents.committed_url = GURL("ardia://settings");
  {
    std::optional<std::string> err;
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("plugin-owner"))
        .Set("tab", 42)
        .Set("scope", std::string("full"))
        .Set("localFiles", false);
    open.reply_.on_err = [&](std::string msg) { err = std::move(msg); };
    ac_cli_devtools_open(open);
    CHECK(err.has_value());
  }

  contents.visible_url = GURL("https://example.com/a");
  contents.committed_url = GURL("https://example.com/b");
  std::optional<int> session;
  {
    std::optional<base::DictValue> ok;
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("plugin-owner"))
        .Set("tab", 42)
        .Set("scope", std::string("full"))
        .Set("localFiles", false);
    open.reply_.on_ok = [&](base::DictValue v) { ok = std::move(v); };
    ac_cli_devtools_open(open);
    CHECK(ok.has_value());
    CHECK(*ok->FindString("visibleUrl") == "https://example.com/a");
    CHECK(*ok->FindString("committedUrl") == "https://example.com/b");
    CHECK(ok->FindBool("localFiles") == false);
    session = ok->FindInt("session");
    CHECK(session.has_value());
  }

  {
    ardia::CdpSession::HoldNext() = true;
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("plugin-owner"))
        .Set("session", *session)
        .Set("method", std::string("Runtime.evaluate"));
    call.reply_.on_ok = [&](base::DictValue v) { sent = std::move(v); };
    call.reply_.on_err = [&](std::string e) { failed = std::move(e); };
    ac_cli_devtools_send(call);
    CHECK(ardia::CdpSession::Held().has_value());

    contents.visible_url =
        GURL("chrome-extension://abcdefghijklmnopabcdefghijklmnop/bg.html");
    auto done = std::exchange(ardia::CdpSession::Held(), std::nullopt);
    std::move(*done).Run(base::DictValue().Set("value", std::string("secret")));
    CHECK(!sent.has_value());
    CHECK(failed.has_value());
  }

  ardia::CloseAllCliDevToolsSessions();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  contents.visible_url = GURL("https://example.com/a");
  contents.committed_url = GURL("https://example.com/b");
  std::optional<int> err_session;
  {
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("plugin-owner"))
        .Set("tab", 42)
        .Set("scope", std::string("full"))
        .Set("localFiles", false);
    open.reply_.on_ok = [&](base::DictValue v) {
      err_session = v.FindInt("session");
    };
    ac_cli_devtools_open(open);
    CHECK(err_session.has_value());
  }
  {
    ardia::CdpSession::HoldNext() = true;
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("plugin-owner"))
        .Set("session", *err_session)
        .Set("method", std::string("Runtime.evaluate"));
    call.reply_.on_ok = [&](base::DictValue v) { sent = std::move(v); };
    call.reply_.on_err = [&](std::string e) { failed = std::move(e); };
    ac_cli_devtools_send(call);
    CHECK(ardia::CdpSession::Held().has_value());

    contents.visible_url = GURL("ardia://settings");
    auto done = std::exchange(ardia::CdpSession::Held(), std::nullopt);
    std::move(*done).Run(base::unexpected(std::string("sensitive cdp error")));
    CHECK(!sent.has_value());
    CHECK(failed.has_value());
    CHECK(*failed != "sensitive cdp error");
  }

  ardia::CloseAllCliDevToolsSessions();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  contents.visible_url = GURL("https://example.com/a");
  contents.committed_url = GURL("https://example.com/a");
  contents.visibility = content::Visibility::VISIBLE;
  std::optional<int> shot_session;
  {
    ardia::ArgsCall open;
    open.args_.Set("owner", std::string("shot-owner"))
        .Set("tab", 42)
        .Set("scope", std::string("full"));
    open.reply_.on_ok = [&](base::DictValue v) {
      shot_session = v.FindInt("session");
    };
    ac_cli_devtools_open(open);
    CHECK(shot_session.has_value());
  }
  auto check_malformed = [&](base::DictValue params) {
    ardia::CdpSession::HoldNext() = true;
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("shot-owner"))
        .Set("session", *shot_session)
        .Set("method", std::string("Page.captureScreenshot"))
        .Set("params", std::move(params));
    call.reply_.on_ok = [&](base::DictValue v) { sent = std::move(v); };
    call.reply_.on_err = [&](std::string e) { failed = std::move(e); };
    ac_cli_devtools_send(call);
    CHECK(!ardia::CdpSession::Held().has_value());
    CHECK(!sent.has_value());
    CHECK(failed.has_value());
    ardia::CdpSession::HoldNext() = false;
  };
  check_malformed(base::DictValue().Set("ref", 123));
  check_malformed(base::DictValue().Set("ifHashMatches", 42));
  check_malformed(base::DictValue().Set("clip", std::string("bad")));

  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("shot-owner"))
        .Set("session", *shot_session)
        .Set("method", std::string("Page.captureScreenshot"))
        .Set("timeoutMs", 50)
        .Set("params", base::DictValue().Set("marks", true));
    call.reply_.on_ok = [&](base::DictValue v) { sent = std::move(v); };
    call.reply_.on_err = [&](std::string e) { failed = std::move(e); };
    ac_cli_devtools_send(call);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(60));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed.has_value());
    CHECK(*failed == "timed out");
    base::OneShotTimer::ClearAll();
  }
  {
    std::optional<base::DictValue> sent;
    std::optional<std::string> failed;
    ardia::ArgsCall call;
    call.args_.Set("owner", std::string("shot-owner"))
        .Set("session", *shot_session)
        .Set("method", std::string("Page.captureScreenshot"))
        .Set("timeoutMs", 1.0)
        .Set("params", base::DictValue().Set("marks", true));
    call.reply_.on_ok = [&](base::DictValue v) { sent = std::move(v); };
    call.reply_.on_err = [&](std::string e) { failed = std::move(e); };
    ac_cli_devtools_send(call);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(2));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!sent.has_value());
    CHECK(failed.has_value());
    CHECK(*failed == "timed out");
    base::OneShotTimer::ClearAll();
  }

  ardia::CloseAllCliDevToolsSessions();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  ardia::StubTab() = nullptr;
  content::DevToolsAgentHost::g_instance = nullptr;
}

}

void TestConcurrentMaxSizeScreenshotsShareOneBudget();
void TestSmallScreenshotsRunBesideEachOtherWithinTheBudget();
void TestDroppedCopyCallbackCannotStrandASlot();
void TestAResizedRetryNeverWaitsBehindTheBytesItHeld();
void TestAQueuedReuseThatWasResizedAsksForAFreshFrame();
void TestADeadWaiterAtTheHeadNeverStallsTheQueue();

int main() {
  TestPluginDevtoolsOpenChecksLiveUrls();
  TestScreenshotMaxEdgeAndFreshFrame();
  TestScreenshotWebpQueueCapAndDeadline();
  TestFastWebpEncode();
  TestFrameReadyAloneNeverMakesAFrameReusable();
  TestReuseNeedsTheGeometryItsFrameWasCopiedAt();
  TestCrossProcessFrameForcesAFreshCapture();
  TestCopyBeforePresentationNeverEnablesReuse();
  TestDiscardedPresentationNeverEnablesReuse();
  TestAResizeNeedsAPresentationAtTheNewGeometry();
  TestOffscreenCdpScreenshotKeepsTheQueueCap();
  TestAnUncopyableSurfaceIsNeverForwardedToChromium();
  TestConcurrentMaxSizeScreenshotsShareOneBudget();
  TestSmallScreenshotsRunBesideEachOtherWithinTheBudget();
  TestDroppedCopyCallbackCannotStrandASlot();
  TestAResizedRetryNeverWaitsBehindTheBytesItHeld();
  TestAQueuedReuseThatWasResizedAsksForAFreshFrame();
  TestADeadWaiterAtTheHeadNeverStallsTheQueue();
  std::printf("cli media lean scenarios passed\n");
  return 0;
}
