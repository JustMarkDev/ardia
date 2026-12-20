#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <map>
#include <memory>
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

#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_hit_probe.h"
#include "chrome/browser/ardia/ac_cli_hit_probe_internal.h"
#include "chrome/browser/ardia/ac_cli_hit_tester.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_owned_tabs.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_page_reader.h"
#include "chrome/browser/ardia/ac_cli_settle_internal.h"
#include "chrome/browser/ardia/ac_cli_tab_probe_cache.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/devtools_agent_host_client.h"
#include "content/public/browser/navigation_handle.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"

namespace ardia {

struct SentCdp {
  std::string method;
  base::DictValue params;
  CdpDone done;
  std::string session;
};

struct FakeCdpState {
  std::vector<SentCdp> sent;
  CdpEventSink event_sink;
  uint64_t dropped = 0;
  bool sync_reply = false;
  std::function<CdpResult(const std::string&, const base::DictValue&, const std::string&)> responder;
};

static FakeCdpState* g_cdp = nullptr;
static CdpSession* g_last_cdp = nullptr;
static int g_cdp_attach_count = 0;
static int g_cdp_detach_count = 0;
static content::DevToolsAgentHost g_default_host;
static content::RenderFrameHost* g_rfh_by_token_main = nullptr;
static content::RenderFrameHost* g_rfh_by_token_child = nullptr;
static std::vector<int> g_occlusion_candidates;
static int g_resolve_item = -1;
static bool g_any_frame_refused = false;
static std::map<CliPolicyWatch*, std::function<void()>> g_policy_watches;

EngineCliCounts& CliCounts() {
  static EngineCliCounts c;
  return c;
}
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
std::optional<std::string> CliTabRefusal(content::WebContents*) { return std::nullopt; }
static content::RenderFrameHost* g_refused_frame = nullptr;
bool CliFrameRefused(content::RenderFrameHost* frame) { return frame && frame == g_refused_frame; }
bool CliAnyFrameRefused(content::WebContents*) { return g_any_frame_refused; }
bool CliShowsLocalFile(content::WebContents*) { return false; }
bool CliShowsPluginRefusedUrl(content::WebContents*) { return false; }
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

static void TriggerAllPolicyWatches() {
  std::vector<CliPolicyWatch*> keys;
  for (const auto& [k, v] : g_policy_watches) keys.push_back(k);
  for (CliPolicyWatch* k : keys) {
    auto it = g_policy_watches.find(k);
    if (it != g_policy_watches.end()) it->second();
  }
}


bool g_simulate_rebind = false;
bool g_rebound_e1 = false;
bool g_e2_deleted = false;
std::string g_last_mark_ref;

RefStore::RefStore(content::WebContents* contents)
    : content::WebContentsUserData<RefStore>(*contents),
      content::WebContentsObserver(contents) {}
RefStore::~RefStore() = default;
WEB_CONTENTS_USER_DATA_KEY_IMPL(RefStore);
std::string RefStore::RefFor(const PageModel&, int item) {
  if (g_simulate_rebind && item == 3) {
    return g_rebound_e1 ? "e1" : "e2";
  }
  return "e" + std::to_string(item);
}
RefStore::Resolved RefStore::Resolve(const std::string& ref, const PageModel&) {
  RefStore::Resolved r;
  r.item = g_resolve_item;
  if (g_simulate_rebind && ref == "e1" && r.item == 3) {
    if (!g_rebound_e1) {
      g_rebound_e1 = true;
      g_e2_deleted = true;
    }
  }
  if (r.item < 0) r.error = "stale";
  return r;
}
void RefStore::DidFinishNavigation(content::NavigationHandle*) {}

base::DictValue RenderSnapshot(const PageModel& model, RefStore* refs, const std::map<int, int>& occluded_by, const SnapshotRender& render) {
  base::DictValue out;
  out.Set("checks", static_cast<int>(render.checks));
  out.Set("occluded", static_cast<int>(occluded_by.size()));
  out.Set("unavailable", render.occlusion_unavailable);
  if (g_simulate_rebind && refs && model.items.size() > 3) {
    g_last_mark_ref = refs->RefFor(model, 3);
    out.Set("recordedMarkRef", g_last_mark_ref);
  }
  return out;
}
base::DictValue FinalizeTabSnapshot(content::WebContents*,
                                    const PageModel& model,
                                    RefStore* refs,
                                    const std::map<int, int>& occluded_by,
                                    const SnapshotRender& render,
                                    std::optional<uint64_t>,
                                    bool,
                                    size_t,
                                    bool,
                                    bool) {
  return RenderSnapshot(model, refs, occluded_by, render);
}
base::DictValue DescribeItem(const PageModel&, RefStore*, int) { return base::DictValue(); }
std::vector<int> OcclusionCandidates(const PageModel&, int, size_t limit) {
  std::vector<int> res = g_occlusion_candidates;
  if (res.size() > limit) res.resize(limit);
  return res;
}
content::RenderFrameHost* FrameWithToken(content::WebContents* contents, const std::string& token) {
  if (g_rfh_by_token_main && g_rfh_by_token_main->token == token) return g_rfh_by_token_main;
  if (g_rfh_by_token_child && g_rfh_by_token_child->token == token) return g_rfh_by_token_child;
  if (contents && contents->main_frame) {
    std::vector<content::RenderFrameHost*> stack{contents->main_frame};
    while (!stack.empty()) {
      content::RenderFrameHost* rfh = stack.back();
      stack.pop_back();
      if (rfh->token == token) return rfh;
      for (content::RenderFrameHost* child : rfh->children) stack.push_back(child);
    }
  }
  return nullptr;
}
std::optional<int32_t> GetDocumentPageScriptId(content::RenderFrameHost*) {
  return std::nullopt;
}
uint64_t GetDocumentNavSeq(content::RenderFrameHost*) { return 1; }
bool HitFrameRefused(content::WebContents*, const PageModel&, int) { return false; }
bool ModelFramesRefused(content::WebContents*, const PageModel&) { return false; }
base::DictValue DescribeClick(const PageModel&, RefStore*, gfx::PointF, int, int) { return base::DictValue(); }
int ReportBlocker(const PageModel&, RefStore*, int, int, base::DictValue*) { return -1; }

CdpSession::CdpSession(CdpAccess access) : access_(access) {}
CdpSession::~CdpSession() {
  ++g_cdp_detach_count;
  if (g_last_cdp == this) g_last_cdp = nullptr;
}
std::unique_ptr<CdpSession> CdpSession::Attach(content::WebContents*, CdpAccess access, std::string*) {
  auto session = std::unique_ptr<CdpSession>(new CdpSession(access));
  session->host_ = scoped_refptr<content::DevToolsAgentHost>(&g_default_host);
  ++g_cdp_attach_count;
  g_last_cdp = session.get();
  return session;
}
void CdpSession::Send(std::string_view method, base::DictValue params, CdpDone done, std::string_view session_id, std::optional<base::TimeDelta>) {
  CHECK(g_cdp != nullptr);
  g_cdp->event_sink = event_sink_;
  if (g_cdp->dropped > 0) {
    dropped_events_ += g_cdp->dropped;
    g_cdp->dropped = 0;
  }
  if (g_cdp->sync_reply && g_cdp->responder) {
    auto res = g_cdp->responder(std::string(method), params, std::string(session_id));
    g_cdp->sent.push_back({std::string(method), std::move(params), CdpDone(), std::string(session_id)});
    if (done) std::move(done).Run(std::move(res));
    return;
  }
  g_cdp->sent.push_back({std::string(method), std::move(params), std::move(done), std::string(session_id)});
}
void CdpSession::DispatchProtocolMessage(content::DevToolsAgentHost*, base::span<const uint8_t>) {
  if (g_cdp && g_cdp->dropped > 0) {
    dropped_events_ += g_cdp->dropped;
    g_cdp->dropped = 0;
  }
}
void CdpSession::AgentHostClosed(content::DevToolsAgentHost*) {}
bool CdpSession::MayAttachToURL(const GURL&, bool) { return true; }
bool CdpSession::MayAttachToRenderFrameHost(content::RenderFrameHost*) { return true; }
bool CdpSession::IsTrusted() { return false; }
bool CdpSession::MayReadLocalFiles() { return false; }
bool CdpSession::MayWriteLocalFiles() { return false; }

namespace cli_hit_probe_internal {

HitProbeCounts& ProbeCounts() {
  static HitProbeCounts counts;
  return counts;
}

bool IsClickType(const std::string& type) {
  return type == "click" || type == "mousedown" || type == "mouseup" ||
         type == "pointerdown" || type == "pointerup";
}

std::string Clipped(const std::string& text, size_t bytes) {
  return text.size() <= bytes ? text : text.substr(0, bytes);
}

bool IsDocumentElement(const std::string& name) {
  return name == "HTML" || name == "BODY" || name == "#document";
}

bool FrameInspectable(content::RenderFrameHost* frame) { return frame != nullptr; }

bool ReachableFramesInspectable(content::WebContents*) { return true; }

content::RenderFrameHost* FrameWithId(content::WebContents* contents,
                                      const std::string& frame_id) {
  if (!contents || !contents->main_frame) return nullptr;
  return contents->main_frame->token == frame_id ? contents->main_frame : nullptr;
}

const std::string* ObjectId(const base::DictValue& result) {
  const base::DictValue* obj = result.FindDict("object");
  if (obj) return obj->FindString("objectId");
  const base::DictValue* res = result.FindDict("result");
  return res ? res->FindString("objectId") : nullptr;
}

std::optional<ProbeReply> ParseProbeReply(std::string_view message) {
  std::optional<base::DictValue> dict = base::JSONReader::ReadDict(message);
  if (!dict) return std::nullopt;
  std::optional<int> id = dict->FindInt("id");
  if (!id) return std::nullopt;
  ProbeReply reply;
  reply.id = *id;
  if (const base::DictValue* err = dict->FindDict("error")) {
    const std::string* msg = err->FindString("message");
    reply.error = msg ? *msg : std::string("error");
  } else if (base::DictValue* res = dict->FindDict("result")) {
    reply.result = std::move(*res);
  }
  return reply;
}

std::vector<std::string> AncestorObjects(const base::DictValue& properties,
                                         size_t limit) {
  std::vector<std::string> out;
  const base::ListValue* list = properties.FindList("result");
  if (!list) return out;
  for (const base::Value& entry : *list) {
    if (out.size() >= limit) break;
    const base::DictValue* d = entry.GetIfDict();
    const base::DictValue* v = d ? d->FindDict("value") : nullptr;
    const std::string* id = v ? v->FindString("objectId") : nullptr;
    if (id && !id->empty()) out.push_back(*id);
  }
  return out;
}

}

}

void ac_cli_wait_settled(ardia::ArgsCall& call);

namespace {

void CheckIframeOnly(const base::DictValue& params) {
  CHECK(params.FindBool("autoAttach").value_or(false));
  CHECK(params.FindBool("flatten").value_or(false));
  const base::ListValue* filter = params.FindList("filter");
  CHECK(filter && filter->size() == 1 && (*filter)[0].is_dict());
  const base::DictValue& entry = (*filter)[0].GetDict();
  CHECK(entry.FindString("type") && *entry.FindString("type") == "iframe");
  CHECK(entry.FindBool("exclude").has_value() && !*entry.FindBool("exclude"));
}

base::DictValue TargetAttached(const std::string& session,
                               const std::string& target,
                               const std::string& type) {
  return base::DictValue()
      .Set("sessionId", session)
      .Set("targetInfo", base::DictValue().Set("targetId", target).Set("type", type));
}

base::DictValue MakeAxProp(const char* name, base::Value val) {
  return base::DictValue()
      .Set("name", name)
      .Set("value", base::DictValue().Set("value", std::move(val)));
}

base::DictValue MakeAxNode(int id, int parent, int dom, const char* role, const char* name, base::ListValue props, base::ListValue children) {
  base::DictValue n;
  n.Set("nodeId", std::to_string(id));
  if (parent >= 0) n.Set("parentId", std::to_string(parent));
  if (dom > 0) n.Set("backendDOMNodeId", dom);
  n.Set("role", base::DictValue().Set("value", role));
  n.Set("name", base::DictValue().Set("value", name));
  n.Set("properties", std::move(props));
  n.Set("childIds", std::move(children));
  return n;
}

void TestPageModelAndBlocker() {
  std::vector<ardia::FrameRead> frames(1);
  frames[0].token = "F1";
  base::ListValue root_children;
  for (int i = 1; i <= 2000; ++i) root_children.Append(std::to_string(i + 1));

  base::ListValue root_props;
  root_props.Append(MakeAxProp("url", base::Value("https://example.com/")));
  frames[0].ax_nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "App", std::move(root_props), std::move(root_children)));

  ardia::DocRead doc;
  doc.classified = true;
  doc.url = "https://example.com/";
  doc.known.insert(1);
  doc.rects[1] = gfx::RectF(0, 0, 1280, 800);

  for (int i = 1; i <= 2000; ++i) {
    base::ListValue p;
    if (i == 1) {
      p.Append(MakeAxProp("pressed", base::Value("true")));
      p.Append(MakeAxProp("checked", base::Value("mixed")));
      p.Append(MakeAxProp("expanded", base::Value(false)));
      p.Append(MakeAxProp("focused", base::Value(true)));
      p.Append(MakeAxProp("disabled", base::Value("true")));
    } else if (i == 2) {
      p.Append(MakeAxProp("pressed", base::Value("true")));
      p.Append(MakeAxProp("editable", base::Value("plaintext")));
    } else if (i == 3) {
      p.Append(MakeAxProp("modal", base::Value(true)));
    }
    const char* role = i == 3 ? "dialog" : "button";
    frames[0].ax_nodes.Append(MakeAxNode(i + 1, 1, i + 10, role, "Btn", std::move(p), base::ListValue()));
    doc.known.insert(i + 10);
    doc.rects[i + 10] = gfx::RectF(10, 10, 80, 30);
  }
  std::map<std::string, ardia::DocRead> docs;
  docs["F1"] = std::move(doc);

  std::string err;
  auto t0 = std::chrono::steady_clock::now();
  std::optional<ardia::PageModel> model;
  for (int r = 0; r < 50; ++r) {
    model = ardia::BuildPageModel(frames, docs, 1.0, gfx::SizeF(1280, 800), &err);
    CHECK(model.has_value());
  }
  auto t1 = std::chrono::steady_clock::now();
  double build_ms = std::chrono::duration<double, std::milli>(t1 - t0).count() / 50.0;
  std::printf("BENCH build_page_model_2000_nodes_ms=%.3f\n", build_ms);

  CHECK(model->items.size() == 2001);
  CHECK(model->items[1].checked == 2);
  CHECK(model->items[1].expanded == 0);
  CHECK(model->items[1].focused == true);
  CHECK(model->items[1].disabled == true);
  CHECK(model->items[2].checked == 1);
  CHECK(model->items[3].modal == true);
  CHECK(model->modal == 3);
  CHECK(ardia::BlockerOf(*model, 3, 1) == 3);
  CHECK(ardia::BlockerOf(*model, 1, 0) == -1);

  ardia::PageModel deep;
  deep.items.resize(10001);
  deep.items[0].parent = -1;
  for (int i = 1; i <= 5000; ++i) {
    deep.items[i].parent = i - 1;
  }
  deep.items[5001].parent = 0;
  for (int i = 5002; i <= 10000; ++i) {
    deep.items[i].parent = i - 1;
  }
  auto d0 = std::chrono::steady_clock::now();
  for (int r = 0; r < 40; ++r) {
    CHECK(ardia::BlockerOf(deep, 10000, 5000) == 5001);
  }
  auto d1 = std::chrono::steady_clock::now();
  double deep_ms = std::chrono::duration<double, std::milli>(d1 - d0).count();
  std::printf("BENCH blocker_of_deep_10k_x40_ms=%.2f\n", deep_ms);
}

void TestPageReaderParallelAndHitTester() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "F1";
  content::RenderFrameHost child_rfh;
  child_rfh.token = "F2";
  child_rfh.parent = &main_rfh;
  child_rfh.cross_process = true;
  main_rfh.children.push_back(&child_rfh);
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = &child_rfh;

  content::WebContents wc;
  wc.main_frame = &main_rfh;

  std::map<std::string, std::string> children = {{"F2", "S2"}};
  std::string attach_err;
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, &attach_err);

  ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
  std::optional<ardia::PageModel> built;
  reader.Read([&](base::expected<ardia::PageModel, std::string> res) {
    CHECK(res.has_value());
    built = std::move(res.value());
  });

  bool has_metrics = false;
  bool has_snap_main = false;
  bool has_snap_child = false;
  bool has_ax_main = false;
  bool has_ax_child = false;
  bool has_owner = false;
  for (const auto& s : cdp_state.sent) {
    if (s.method == "Page.getLayoutMetrics") has_metrics = true;
    if (s.method == "DOMSnapshot.captureSnapshot" && s.session.empty()) has_snap_main = true;
    if (s.method == "DOMSnapshot.captureSnapshot" && s.session == "S2") has_snap_child = true;
    if (s.method == "Accessibility.getFullAXTree" && *s.params.FindString("frameId") == "F1") {
      CHECK(s.session.empty());
      has_ax_main = true;
    }
    if (s.method == "Accessibility.getFullAXTree" && *s.params.FindString("frameId") == "F2") {
      CHECK(s.session == "S2");
      has_ax_child = true;
    }
    if (s.method == "DOM.getFrameOwner") {
      CHECK(s.session.empty() && *s.params.FindString("frameId") == "F2");
      has_owner = true;
    }
  }
  CHECK(has_metrics && has_snap_main && has_snap_child && has_ax_main && has_ax_child && has_owner);
  CHECK(cdp_state.sent.size() == 6);

  auto sent = std::move(cdp_state.sent);
  cdp_state.sent.clear();
  for (auto& s : sent) {
    if (s.method == "Page.getLayoutMetrics") {
      std::move(s.done).Run(base::DictValue().Set(
          "cssVisualViewport",
          base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 15.0).Set("pageY", 40.0)));
    } else if (s.method == "DOMSnapshot.captureSnapshot") {
      const char* fid = s.session.empty() ? "F1" : "F2";
      base::ListValue strings;
      strings.Append(fid).Append("https://example.com/").Append("#document").Append("BUTTON");
      base::DictValue nodes;
      nodes.Set("backendNodeId", base::ListValue().Append(1).Append(10));
      nodes.Set("nodeName", base::ListValue().Append(2).Append(3));
      nodes.Set("attributes", base::ListValue().Append(base::ListValue()).Append(base::ListValue()));
      base::DictValue layout;
      layout.Set("nodeIndex", base::ListValue().Append(0).Append(1));
      layout.Set("bounds", base::ListValue()
                               .Append(base::ListValue().Append(0).Append(0).Append(1000).Append(700))
                               .Append(base::ListValue().Append(20).Append(50).Append(100).Append(40)));
      base::DictValue doc;
      doc.Set("frameId", 0).Set("documentURL", 1).Set("scrollOffsetX", 0.0).Set("scrollOffsetY", 0.0).Set("nodes", std::move(nodes)).Set("layout", std::move(layout));
      std::move(s.done).Run(base::DictValue().Set("strings", std::move(strings)).Set("documents", base::ListValue().Append(std::move(doc))));
    } else if (s.method == "Accessibility.getFullAXTree") {
      base::ListValue rprops;
      rprops.Append(MakeAxProp("url", base::Value("https://example.com/")));
      base::ListValue nodes;
      base::ListValue children;
      children.Append("2");
      if (s.session.empty()) children.Append("4");
      nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "Root", std::move(rprops), std::move(children)));
      nodes.Append(MakeAxNode(2, 1, 10, "generic", "ha-button", base::ListValue(), base::ListValue().Append("3")));
      nodes.Append(MakeAxNode(3, 2, 11, "button", "Go", base::ListValue(), base::ListValue()));
      if (s.session.empty()) nodes.Append(MakeAxNode(4, 1, 99, "Iframe", "", base::ListValue(), base::ListValue()));
      std::move(s.done).Run(base::DictValue().Set("nodes", std::move(nodes)));
    } else if (s.method == "DOM.getFrameOwner") {
      std::move(s.done).Run(base::DictValue().Set("backendNodeId", 99));
    }
  }
  CHECK(built.has_value());

  ardia::FrameHitTester tester;
  tester.Use(probe.get(), &*built);
  cdp_state.sent.clear();
  int hit_result = -99;
  tester.HitAt(gfx::PointF(50, 60), -1, [&](int item) { hit_result = item; });
  CHECK(cdp_state.sent.size() == 1);
  CHECK(cdp_state.sent[0].method == "Page.getLayoutMetrics");
  CHECK(cdp_state.sent[0].session.empty());
  auto fresh_metrics = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(fresh_metrics.done).Run(base::DictValue().Set(
      "cssVisualViewport", base::DictValue().Set("pageX", 30.0).Set("pageY", 80.0)));
  CHECK(cdp_state.sent.size() == 1);
  CHECK(cdp_state.sent[0].method == "DOM.getNodeForLocation");
  CHECK(cdp_state.sent[0].params.FindInt("x").value() == 80);
  CHECK(cdp_state.sent[0].params.FindInt("y").value() == 140);
  std::move(cdp_state.sent[0].done).Run(base::DictValue().Set("backendNodeId", 10).Set("frameId", "F1"));
  CHECK(hit_result == 1);

  const int child = built->FrameWithToken("F2");
  CHECK(child > 0 && built->Find(child, 10) >= 0 && built->Find(child, 11) >= 0);
  built->frames[child].session = built->frames[0].session;
  enum class HitCase { kConfirmed, kBlocked, kException, kNoWorld, kNoObject, kStaleResolve, kChild, kStale };
  for (auto test : {HitCase::kConfirmed, HitCase::kBlocked, HitCase::kException, HitCase::kNoWorld,
                    HitCase::kNoObject, HitCase::kStaleResolve, HitCase::kChild, HitCase::kStale}) {
    cdp_state.sent.clear();
    const auto take = [&](const char* method) {
      CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == method);
      auto call = std::move(cdp_state.sent[0]);
      cdp_state.sent.clear();
      return call;
    };
    int hit = -99;
    const bool in_child = test == HitCase::kChild;
    tester.HitAt(gfx::PointF(50, 60), in_child ? built->Find(child, 11) : 2, [&](int item) { hit = item; });
    if (cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Page.getLayoutMetrics") {
      std::move(take("Page.getLayoutMetrics").done).Run(base::DictValue().Set(
          "cssVisualViewport", base::DictValue().Set("pageX", 30.0).Set("pageY", 80.0)));
    }
    auto location = take("DOM.getNodeForLocation");
    std::move(location.done).Run(base::DictValue().Set("backendNodeId", 10).Set("frameId", in_child ? "F2" : "F1"));
    if (in_child) {
      CHECK(hit == built->Find(child, 10) && cdp_state.sent.empty());
      continue;
    }
    auto world = take("Page.createIsolatedWorld");
    CHECK(*world.params.FindString("frameId") == "F1");
    if (test == HitCase::kStale) tester.ForgetScroll();
    base::DictValue context;
    if (test != HitCase::kNoWorld) context.Set("executionContextId", 7);
    std::move(world.done).Run(std::move(context));
    if (test == HitCase::kNoWorld || test == HitCase::kStale) {
      CHECK(hit == (test == HitCase::kStale ? ardia::kHitUnavailable : 1) && cdp_state.sent.empty());
      continue;
    }
    auto resolve = take("DOM.resolveNode");
    CHECK(resolve.params.FindInt("backendNodeId") == 11 && resolve.params.FindInt("executionContextId") == 7);
    if (test == HitCase::kNoObject) {
      std::move(resolve.done).Run(base::DictValue());
      CHECK(hit == 1 && cdp_state.sent.empty());
      continue;
    }
    if (test == HitCase::kStaleResolve) tester.ForgetScroll();
    std::move(resolve.done).Run(base::DictValue().Set("object", base::DictValue().Set("objectId", "button")));
    if (test == HitCase::kStaleResolve) {
      auto release = take("Runtime.releaseObject");
      CHECK(*release.params.FindString("objectId") == "button");
      CHECK(hit == ardia::kHitUnavailable && cdp_state.sent.empty());
      continue;
    }
    auto call = take("Runtime.callFunctionOn");
    CHECK(*call.params.FindString("objectId") == "button");
    const auto* args = call.params.FindList("arguments");
    CHECK(args && args->size() == 2 && (*args)[0].GetDict().FindInt("value") == 80 &&
          (*args)[1].GetDict().FindInt("value") == 140);
    base::DictValue result;
    result.Set("result", base::DictValue().Set("value", test != HitCase::kBlocked));
    if (test == HitCase::kException) result.Set("exceptionDetails", base::DictValue());
    std::move(call.done).Run(std::move(result));
    auto release = take("Runtime.releaseObject");
    CHECK(*release.params.FindString("objectId") == "button");
    CHECK(hit == (test == HitCase::kConfirmed ? 2 : 1) && cdp_state.sent.empty());
  }

  tester.ForgetScroll();
  cdp_state.sent.clear();
  int hit_a = -99;
  int hit_b = -99;
  tester.HitAt(gfx::PointF(10, 10), -1, [&](int item) { hit_a = item; });
  tester.HitAt(gfx::PointF(20, 20), -1, [&](int item) { hit_b = item; });
  CHECK(cdp_state.sent.size() == 1);
  CHECK(cdp_state.sent[0].method == "Page.getLayoutMetrics");
  auto mcall = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(mcall.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
  CHECK(cdp_state.sent.size() == 2);
  CHECK(cdp_state.sent[0].method == "DOM.getNodeForLocation");
  CHECK(cdp_state.sent[1].method == "DOM.getNodeForLocation");
  std::move(cdp_state.sent[0].done).Run(base::DictValue().Set("backendNodeId", 10).Set("frameId", "F1"));
  std::move(cdp_state.sent[1].done).Run(base::DictValue().Set("backendNodeId", 10).Set("frameId", "F1"));
  CHECK(hit_a == 1 && hit_b == 1);

  {
    auto dying = std::make_unique<ardia::FrameHitTester>();
    dying->Use(probe.get(), &*built);
    cdp_state.sent.clear();
    int w1 = -99;
    int w2 = -99;
    dying->HitAt(gfx::PointF(1e9f, 0.0f), -1, [&](int item) {
      w1 = item;
      dying.reset();
    });
    dying->HitAt(gfx::PointF(20.0f, 20.0f), -1, [&](int item) { w2 = item; });
    CHECK(cdp_state.sent.size() == 1);
    auto m_destroy = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(m_destroy.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
    CHECK(w1 == -1 && w2 == ardia::kHitUnavailable);
    CHECK(cdp_state.sent.empty());
  }

  {
    ardia::FrameHitTester resetter;
    resetter.Use(probe.get(), &*built);
    cdp_state.sent.clear();
    int w1 = -99;
    int w2 = -99;
    resetter.HitAt(gfx::PointF(1e9f, 0.0f), -1, [&](int item) {
      w1 = item;
      resetter.ForgetScroll();
    });
    resetter.HitAt(gfx::PointF(20.0f, 20.0f), -1, [&](int item) { w2 = item; });
    CHECK(cdp_state.sent.size() == 1);
    auto m_reset = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(m_reset.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
    CHECK(w1 == -1 && w2 == ardia::kHitUnavailable);
    CHECK(cdp_state.sent.empty());

    int dropped_hit = -99;
    resetter.HitAt(gfx::PointF(20.0f, 20.0f), -1, [&](int item) { dropped_hit = item; });
    CHECK(cdp_state.sent.size() == 1);
    auto stale_metrics = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    resetter.ForgetScroll();
    CHECK(dropped_hit == ardia::kHitUnavailable);
    std::move(stale_metrics.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 5.0).Set("pageY", 5.0)));
    CHECK(cdp_state.sent.empty());

    int stale_located = -99;
    resetter.HitAt(gfx::PointF(20.0f, 20.0f), -1, [&](int item) { stale_located = item; });
    CHECK(cdp_state.sent.size() == 1);
    auto located_metrics = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(located_metrics.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "DOM.getNodeForLocation");
    auto loc_call = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    resetter.ForgetScroll();
    std::move(loc_call.done).Run(base::DictValue().Set("backendNodeId", 10).Set("frameId", "F1"));
    CHECK(stale_located == ardia::kHitUnavailable);
  }

  ardia::g_cdp = nullptr;
}

void TestParallelOcclusionBurst() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "F1";
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;

  ardia::g_occlusion_candidates = {1, 2, 3, 4, 5, 6, 7, 8};

  ardia::TabOpArgs args;
  args.kind = ardia::TabOpKind::kSnapshot;
  args.occlusion = true;

  bool done = false;
  int checks = 0;
  ardia::Reply reply;
  reply.on_ok = [&](base::DictValue out) {
    done = true;
    checks = out.FindInt("checks").value_or(0);
  };
  reply.on_err = [&](std::string e) {
    std::fprintf(stderr, "TabOp failed: %s\n", e.c_str());
    CHECK(false);
  };
  ardia::StartTabOp(&wc, args, std::move(reply));

  CHECK(cdp_state.sent.size() == 1);
  CHECK(cdp_state.sent[0].method == "Target.setAutoAttach");
  CheckIframeOnly(cdp_state.sent[0].params);
  auto attach = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(attach.done).Run(base::DictValue());

  CHECK(cdp_state.sent.size() == 3);
  auto burst = std::move(cdp_state.sent);
  cdp_state.sent.clear();
  for (auto& s : burst) {
    if (s.method == "Page.getLayoutMetrics") {
      std::move(s.done).Run(base::DictValue().Set(
          "cssVisualViewport",
          base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 0.0).Set("pageY", 0.0)));
    } else if (s.method == "DOMSnapshot.captureSnapshot") {
      base::ListValue strings;
      strings.Append("F1").Append("https://example.com/").Append("#document").Append("BUTTON");
      base::ListValue b_ids;
      base::ListValue n_names;
      base::ListValue attrs;
      base::ListValue l_nodes;
      base::ListValue bounds;
      b_ids.Append(1);
      n_names.Append(2);
      attrs.Append(base::ListValue());
      l_nodes.Append(0);
      bounds.Append(base::ListValue().Append(0).Append(0).Append(1000).Append(700));
      for (int i = 1; i <= 8; ++i) {
        b_ids.Append(10 + i);
        n_names.Append(3);
        attrs.Append(base::ListValue());
        l_nodes.Append(i);
        bounds.Append(base::ListValue().Append(i * 40).Append(20).Append(30).Append(30));
      }
      base::DictValue nodes;
      nodes.Set("backendNodeId", std::move(b_ids)).Set("nodeName", std::move(n_names)).Set("attributes", std::move(attrs));
      base::DictValue layout;
      layout.Set("nodeIndex", std::move(l_nodes)).Set("bounds", std::move(bounds));
      base::DictValue doc;
      doc.Set("frameId", 0).Set("documentURL", 1).Set("scrollOffsetX", 0.0).Set("scrollOffsetY", 0.0).Set("nodes", std::move(nodes)).Set("layout", std::move(layout));
      std::move(s.done).Run(base::DictValue().Set("strings", std::move(strings)).Set("documents", base::ListValue().Append(std::move(doc))));
    } else if (s.method == "Accessibility.getFullAXTree") {
      base::ListValue rprops;
      rprops.Append(MakeAxProp("url", base::Value("https://example.com/")));
      base::ListValue ch;
      for (int i = 1; i <= 8; ++i) ch.Append(std::to_string(i + 1));
      base::ListValue nodes;
      nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "Root", std::move(rprops), std::move(ch)));
      for (int i = 1; i <= 8; ++i) {
        nodes.Append(MakeAxNode(i + 1, 1, 10 + i, "button", "B", base::ListValue(), base::ListValue()));
      }
      std::move(s.done).Run(base::DictValue().Set("nodes", std::move(nodes)));
    }
  }

  CHECK(cdp_state.sent.size() == 1);
  CHECK(cdp_state.sent[0].method == "Page.getLayoutMetrics");
  auto fresh_scroll = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(fresh_scroll.done).Run(base::DictValue().Set(
      "cssVisualViewport",
      base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 0.0).Set("pageY", 500.0)));
  CHECK(cdp_state.sent.size() == 8);
  for (size_t i = 0; i < 8; ++i) {
    CHECK(cdp_state.sent[i].method == "DOM.getNodeForLocation");
    CHECK(cdp_state.sent[i].params.FindInt("y").value() >= 500);
  }
  auto hits = std::move(cdp_state.sent);
  cdp_state.sent.clear();
  for (size_t i = 0; i < 8; ++i) {
    std::move(hits[i].done).Run(base::DictValue().Set("backendNodeId", static_cast<int>(11 + i)).Set("frameId", "F1"));
  }
  CHECK(done);
  CHECK(checks == 8);
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  ardia::g_cdp = nullptr;
}

void TestSettleEventDriven() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "F1";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  ardia::StubTab() = &wc;

  bool settled_ok = false;
  double waited_ms = -1.0;
  ardia::ArgsCall call;
  call.args_.Set("tab", 1).Set("quietMs", 250).Set("idle", false).Set("frame", false);
  call.reply_.on_ok = [&](base::DictValue out) {
    settled_ok = out.FindBool("settled").value_or(false);
    waited_ms = out.FindDouble("waitedMs").value_or(-1.0);
  };
  call.reply_.on_err = [&](std::string e) {
    std::fprintf(stderr, "SettleOp failed: %s\n", e.c_str());
    CHECK(false);
  };
  ac_cli_wait_settled(call);

  CHECK(cdp_state.sent.size() == 2);
  CHECK(cdp_state.sent[1].method == "Network.enable");
  std::move(cdp_state.sent[0].done).Run(base::DictValue());
  auto net_on = std::move(cdp_state.sent[1]);
  cdp_state.sent.clear();
  std::move(net_on.done).Run(base::DictValue());

  CHECK(cdp_state.event_sink);
  cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "r1"), "", 10, false);
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(100));
  CHECK(!settled_ok);

  cdp_state.event_sink.Run("Network.loadingFinished", base::DictValue().Set("requestId", "r1"), "", 10, false);
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(249));
  CHECK(!settled_ok);
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(1));
  CHECK(settled_ok);
  CHECK(waited_ms == 350.0);

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();

  bool retry_settled = false;
  int idle_attempts = 0;
  ardia::ArgsCall call2;
  call2.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", true).Set("frame", false);
  call2.reply_.on_ok = [&](base::DictValue out) {
    retry_settled = out.FindBool("settled").value_or(false);
  };
  ac_cli_wait_settled(call2);
  CHECK(cdp_state.sent.size() == 3);
  CHECK(cdp_state.sent[1].method == "Network.enable");
  CHECK(cdp_state.sent[2].method == "Page.createIsolatedWorld");
  std::move(cdp_state.sent[0].done).Run(base::DictValue());
  auto net_on2 = std::move(cdp_state.sent[1]);
  auto w1 = std::move(cdp_state.sent[2]);
  cdp_state.sent.clear();
  std::move(net_on2.done).Run(base::DictValue());
  CHECK(cdp_state.sent.empty());
  ++idle_attempts;
  std::move(w1.done).Run(base::unexpected<std::string>("not ready"));
  CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Page.createIsolatedWorld");
  auto w_fresh = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(w_fresh.done).Run(base::unexpected<std::string>("not ready"));
  CHECK(cdp_state.sent.empty());
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(16));
  CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Page.createIsolatedWorld");
  ++idle_attempts;
  auto w2 = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(w2.done).Run(base::DictValue().Set("executionContextId", 7));
  CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Runtime.evaluate");
  auto ev = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(ev.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
  CHECK(retry_settled);
  CHECK(idle_attempts == 2);

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();

  {
    base::TimeTicks::MockNow() = base::TimeTicks();
    bool drop_req_settled = false;
    ardia::ArgsCall call3;
    call3.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", false).Set("frame", false);
    call3.reply_.on_ok = [&](base::DictValue out) {
      drop_req_settled = out.FindBool("settled").value_or(false);
    };
    ac_cli_wait_settled(call3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on3 = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    wc.loading = true;
    std::move(net_on3.done).Run(base::DictValue());
    wc.loading = false;
    cdp_state.dropped = 1;
    ardia::g_last_cdp->DispatchProtocolMessage(nullptr, {});
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "r_drop"), "", 10, false);
    CHECK(!drop_req_settled);
    cdp_state.event_sink.Run("Network.loadingFinished", base::DictValue().Set("requestId", "r_drop"), "", 10, false);
    CHECK(drop_req_settled);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    base::TimeTicks::MockNow() = base::TimeTicks();
    bool iframe_settled = false;
    int iframe_loops = 0;
    ardia::ArgsCall call4;
    call4.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", true).Set("frame", false);
    call4.reply_.on_ok = [&](base::DictValue out) {
      iframe_settled = out.FindBool("settled").value_or(false);
      iframe_loops = out.FindInt("loops").value_or(0);
    };
    ac_cli_wait_settled(call4);
    CHECK(cdp_state.sent.size() == 3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on4 = std::move(cdp_state.sent[1]);
    auto warm4 = std::move(cdp_state.sent[2]);
    cdp_state.sent.clear();
    std::move(warm4.done).Run(base::DictValue().Set("executionContextId", 9));
    std::move(net_on4.done).Run(base::DictValue());
    CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Runtime.evaluate");
    cdp_state.sent.clear();
    cdp_state.dropped = 1;
    ardia::g_last_cdp->DispatchProtocolMessage(nullptr, {});
    base::DictValue attach_params;
    attach_params.Set("sessionId", "S_CHILD")
        .Set("targetInfo", base::DictValue().Set("type", "iframe"));
    cdp_state.event_sink.Run("Target.attachedToTarget", std::move(attach_params), "", 10, false);
    CHECK(!iframe_settled);
    CHECK(cdp_state.sent.size() == 2);
    CHECK(cdp_state.sent[0].method == "Target.setAutoAttach" && cdp_state.sent[0].session == "S_CHILD");
    CHECK(cdp_state.sent[1].method == "Network.enable" && cdp_state.sent[1].session == "S_CHILD");
    auto child_setup = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(200));
    CHECK(cdp_state.sent.empty() && !iframe_settled);
    for (auto& step : child_setup) std::move(step.done).Run(base::DictValue());
    CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Runtime.evaluate");
    auto ev2 = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev2.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(iframe_settled && iframe_loops == 1);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    base::TimeTicks::MockNow() = base::TimeTicks();
    bool fallback_settled = false;
    double fallback_waited = -1.0;
    wc.loading = true;
    ardia::ArgsCall call5;
    call5.args_.Set("tab", 1).Set("quietMs", 100).Set("idle", false).Set("frame", false);
    call5.reply_.on_ok = [&](base::DictValue out) {
      fallback_settled = out.FindBool("settled").value_or(false);
      fallback_waited = out.FindDouble("waitedMs").value_or(-1.0);
    };
    ac_cli_wait_settled(call5);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on5 = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    std::move(net_on5.done).Run(base::DictValue());
    wc.loading = false;
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(249));
    CHECK(!fallback_settled);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(1));
    CHECK(fallback_settled && fallback_waited == 250.0);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    base::TimeTicks::MockNow() = base::TimeTicks();
    bool burst_settled = false;
    int burst_seen = 0;
    ardia::ArgsCall call6;
    call6.args_.Set("tab", 1).Set("quietMs", 50).Set("idle", false).Set("frame", false);
    call6.reply_.on_ok = [&](base::DictValue out) {
      burst_settled = out.FindBool("settled").value_or(false);
      if (const base::DictValue* net = out.FindDict("network")) {
        burst_seen = net->FindInt("seen").value_or(0);
      }
    };
    ac_cli_wait_settled(call6);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on6 = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    std::move(net_on6.done).Run(base::DictValue());
    for (int i = 0; i < 200; ++i) {
      cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "b" + std::to_string(i)), "", 10, false);
    }
    for (int i = 0; i < 200; ++i) {
      cdp_state.event_sink.Run("Network.loadingFinished", base::DictValue().Set("requestId", "b" + std::to_string(i)), "", 10, false);
    }
    CHECK(!burst_settled);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
    CHECK(burst_settled && burst_seen == 200);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  ardia::StubTab() = nullptr;
  ardia::g_cdp = nullptr;
}

void TestHitProbeParallelAncestors() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;

  struct QueuedMsg {
    content::DevToolsAgentHostClient* client;
    int id;
    std::string method;
    base::DictValue params;
  };
  std::vector<QueuedMsg> queue;
  host.on_message = [&](content::DevToolsAgentHostClient* client, std::string_view raw) {
    auto parsed = base::JSONReader::ReadDict(raw);
    CHECK(parsed.has_value());
    int id = parsed->FindInt("id").value_or(0);
    const std::string* method = parsed->FindString("method");
    const base::DictValue* params = parsed->FindDict("params");
    queue.push_back({client, id, method ? *method : "",
                     params ? params->Clone() : base::DictValue()});
  };

  auto send_reply = [&](content::DevToolsAgentHostClient* client, int id,
                        base::DictValue result) {
    auto json = base::WriteJson(base::DictValue().Set("id", id).Set("result", std::move(result)));
    CHECK(json.has_value());
    client->DispatchProtocolMessage(&host, base::as_byte_span(*json));
  };
  auto send_err = [&](content::DevToolsAgentHostClient* client, int id,
                      std::string msg) {
    auto json = base::WriteJson(
        base::DictValue().Set("id", id).Set("error", base::DictValue().Set("message", msg)));
    CHECK(json.has_value());
    client->DispatchProtocolMessage(&host, base::as_byte_span(*json));
  };

  std::map<std::string, int> ancestor_commands;
  int stall_describe = -1;
  auto run_probe = [&](int listener_idx, int error_idx, bool doc_listener, int ancestor_count) {
    queue.clear();
    ancestor_commands.clear();
    base::expected<base::DictValue, std::string> outcome = base::unexpected(std::string("unset"));
    auto cancel = ardia::StartHitProbe(
        &wc, 10.0, 20.0, std::nullopt,
        base::BindOnce([&](base::expected<base::DictValue, std::string> res) {
          outcome = std::move(res);
        }));
    int batches = 0;
    int max_batch = 0;
    while (!queue.empty()) {
      auto batch = std::move(queue);
      queue.clear();
      ++batches;
      if (static_cast<int>(batch.size()) > max_batch) {
        max_batch = static_cast<int>(batch.size());
      }
      for (auto& msg : batch) {
        const bool for_ancestor =
            msg.params.FindString("objectId") ||
            (msg.method == "DOM.resolveNode" && msg.params.FindInt("backendNodeId").value_or(100) != 100);
        if (for_ancestor) {
          ++ancestor_commands[msg.method];
        }
        if (msg.method == "Page.getLayoutMetrics") {
          send_reply(msg.client, msg.id, base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
        } else if (msg.method == "DOM.getNodeForLocation") {
          send_reply(msg.client, msg.id, base::DictValue().Set("backendNodeId", 100).Set("frameId", "MAIN"));
        } else if (msg.method == "DOM.describeNode") {
          const std::string* oid = msg.params.FindString("objectId");
          if (!oid) {
            send_reply(msg.client, msg.id, base::DictValue().Set("node", base::DictValue().Set("backendNodeId", 100).Set("nodeName", "SPAN")));
          } else {
            int idx = std::stoi(oid->substr(4));
            if (idx == stall_describe) {
              continue;
            }
            if (idx == error_idx) {
              send_err(msg.client, msg.id, "node-" + std::to_string(idx) + "-failed");
            } else {
              std::string tag = (doc_listener && idx == listener_idx) ? "BODY" : "DIV";
              send_reply(msg.client, msg.id, base::DictValue().Set("node", base::DictValue().Set("backendNodeId", 200 + idx).Set("nodeName", tag)));
            }
          }
        } else if (msg.method == "Page.createIsolatedWorld") {
          send_reply(msg.client, msg.id, base::DictValue().Set("executionContextId", 7));
        } else if (msg.method == "DOM.resolveNode") {
          std::optional<int> bid = msg.params.FindInt("backendNodeId");
          if (bid && *bid == 100) {
            send_reply(msg.client, msg.id, base::DictValue().Set("object", base::DictValue().Set("objectId", "hit-obj")));
          } else {
            int idx = bid.value_or(200) - 200;
            send_reply(msg.client, msg.id, base::DictValue().Set("object", base::DictValue().Set("objectId", "main-" + std::to_string(idx))));
          }
        } else if (msg.method == "Runtime.callFunctionOn") {
          send_reply(msg.client, msg.id, base::DictValue().Set("result", base::DictValue().Set("objectId", "arr-obj")));
        } else if (msg.method == "Runtime.getProperties") {
          base::ListValue props;
          for (int i = 0; i < ancestor_count; ++i) {
            props.Append(base::DictValue().Set("value", base::DictValue().Set("objectId", "anc-" + std::to_string(i))));
          }
          send_reply(msg.client, msg.id, base::DictValue().Set("result", std::move(props)));
        } else if (msg.method == "DOMDebugger.getEventListeners") {
          const std::string* oid = msg.params.FindString("objectId");
          int idx = std::stoi(oid->substr(5));
          base::ListValue list;
          if (idx == listener_idx) {
            list.Append(base::DictValue().Set("type", "click"));
          }
          send_reply(msg.client, msg.id, base::DictValue().Set("listeners", std::move(list)));
        }
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
    return std::tuple{std::move(outcome), batches, max_batch};
  };

  {
    auto [res, batches, max_batch] = run_probe(31, -1, false, 32);
    CHECK(res.has_value());
    CHECK(res->FindBool("hasClickListener").value_or(false));
    CHECK(res->FindInt("ancestorsChecked").value_or(0) == 32);
    CHECK(max_batch == 4);
    CHECK(batches == 8 + 3 * 8);
  }
  {
    auto [res, batches, max_batch] = run_probe(0, -1, false, 16);
    CHECK(res.has_value());
    CHECK(res->FindBool("hasClickListener").value_or(false));
    CHECK(res->FindDict("listener")->FindInt("depth") == 0);
    CHECK(res->FindInt("ancestorsChecked").value_or(0) == 1);
    CHECK(ancestor_commands["DOM.describeNode"] <= 4);
    CHECK(ancestor_commands["DOM.resolveNode"] <= 4);
    CHECK(ancestor_commands["DOMDebugger.getEventListeners"] <= 4);
  }
  {
    stall_describe = 1;
    auto [res, batches, max_batch] = run_probe(0, -1, false, 16);
    stall_describe = -1;
    CHECK(res.has_value());
    CHECK(res->FindBool("hasClickListener").value_or(false));
    CHECK(res->FindDict("listener")->FindInt("depth") == 0);
  }
  {
    stall_describe = 0;
    auto [res, batches, max_batch] = run_probe(1, -1, false, 16);
    stall_describe = -1;
    CHECK(!res.has_value() && res.error() == "unset");
  }
  {
    auto [res, batches, max_batch] = run_probe(10, -1, false, 16);
    CHECK(res.has_value());
    CHECK(res->FindBool("hasClickListener").value_or(false));
    CHECK(res->FindDict("listener")->FindInt("depth") == 10);
    CHECK(res->FindDict("listener")->FindInt("backendNodeId") == 210);
    CHECK(res->FindInt("ancestorsChecked").value_or(0) == 11);
    CHECK(max_batch == 4);
    CHECK(ancestor_commands["DOM.describeNode"] == 12);
    CHECK(ancestor_commands["DOM.resolveNode"] == 12);
    CHECK(ancestor_commands["DOMDebugger.getEventListeners"] == 12);
  }
  {
    auto [res, batches, max_batch] = run_probe(-1, -1, false, 6);
    CHECK(res.has_value());
    CHECK(!res->FindBool("hasClickListener").value_or(true));
    CHECK(res->FindInt("ancestorsChecked").value_or(0) == 6);
    CHECK(ancestor_commands["DOMDebugger.getEventListeners"] == 6);
  }
  {
    auto [res, batches, max_batch] = run_probe(3, 5, false, 32);
    CHECK(res.has_value());
    CHECK(res->FindBool("hasClickListener").value_or(false));
    CHECK(res->FindInt("ancestorsChecked").value_or(0) == 4);
    CHECK(ancestor_commands["DOM.describeNode"] == 4);
  }
  {
    auto [res, batches, max_batch] = run_probe(4, 2, false, 32);
    CHECK(!res.has_value());
    CHECK(res.error().find("node-2-failed") != std::string::npos);
  }
  {
    auto [res, batches, max_batch] = run_probe(20, -1, true, 32);
    CHECK(res.has_value());
    CHECK(!res->FindBool("hasClickListener").value_or(true));
    CHECK(res->FindBool("delegated").value_or(false));
    CHECK(res->FindDict("delegatedTo") != nullptr);
  }
  {
    queue.clear();
    base::expected<base::DictValue, std::string> early_outcome = base::unexpected(std::string("unset"));
    auto cancel = ardia::StartHitProbe(
        &wc, 10.0, 20.0, std::nullopt,
        base::BindOnce([&](base::expected<base::DictValue, std::string> res) {
          early_outcome = std::move(res);
        }));
    while (!queue.empty()) {
      auto batch = std::move(queue);
      queue.clear();
      bool is_listeners = !batch.empty() && batch[0].method == "DOMDebugger.getEventListeners";
      if (is_listeners) {
        CHECK(batch.size() == 4);
        for (int i = 0; i < 3; ++i) {
          base::ListValue list;
          if (i == 2) list.Append(base::DictValue().Set("type", "click"));
          send_reply(batch[i].client, batch[i].id, base::DictValue().Set("listeners", std::move(list)));
        }
        break;
      }
      for (auto& msg : batch) {
        if (msg.method == "Page.getLayoutMetrics") {
          send_reply(msg.client, msg.id, base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 0.0)));
        } else if (msg.method == "DOM.getNodeForLocation") {
          send_reply(msg.client, msg.id, base::DictValue().Set("backendNodeId", 100).Set("frameId", "MAIN"));
        } else if (msg.method == "DOM.describeNode") {
          const std::string* oid = msg.params.FindString("objectId");
          if (!oid) {
            send_reply(msg.client, msg.id, base::DictValue().Set("node", base::DictValue().Set("backendNodeId", 100).Set("nodeName", "SPAN")));
          } else {
            int idx = std::stoi(oid->substr(4));
            send_reply(msg.client, msg.id, base::DictValue().Set("node", base::DictValue().Set("backendNodeId", 200 + idx).Set("nodeName", "DIV")));
          }
        } else if (msg.method == "Page.createIsolatedWorld") {
          send_reply(msg.client, msg.id, base::DictValue().Set("executionContextId", 7));
        } else if (msg.method == "DOM.resolveNode") {
          std::optional<int> bid = msg.params.FindInt("backendNodeId");
          if (bid && *bid == 100) {
            send_reply(msg.client, msg.id, base::DictValue().Set("object", base::DictValue().Set("objectId", "hit-obj")));
          } else {
            int idx = bid.value_or(200) - 200;
            send_reply(msg.client, msg.id, base::DictValue().Set("object", base::DictValue().Set("objectId", "main-" + std::to_string(idx))));
          }
        } else if (msg.method == "Runtime.callFunctionOn") {
          send_reply(msg.client, msg.id, base::DictValue().Set("result", base::DictValue().Set("objectId", "arr-obj")));
        } else if (msg.method == "Runtime.getProperties") {
          base::ListValue props;
          for (int i = 0; i < 32; ++i) {
            props.Append(base::DictValue().Set("value", base::DictValue().Set("objectId", "anc-" + std::to_string(i))));
          }
          send_reply(msg.client, msg.id, base::DictValue().Set("result", std::move(props)));
        }
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
    CHECK(early_outcome.has_value());
    CHECK(early_outcome->FindBool("hasClickListener").value_or(false));
    CHECK(early_outcome->FindInt("ancestorsChecked").value_or(0) == 3);
  }
  content::DevToolsAgentHost::g_instance = nullptr;
}

void TestTabOpQuickRecheckAndWarmProbePool() {
  ardia::ReleaseAllPooledTabProbes();
  ardia::g_cdp_attach_count = 0;
  ardia::g_cdp_detach_count = 0;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN";
  ardia::g_rfh_by_token_main = &main_rfh;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  ardia::g_occlusion_candidates.clear();

  int tree_reads = 0;
  int hit_dom = 10;
  bool show_modal = false;
  bool fail_ax_disable = false;
  std::set<std::string> disabled_ax_sessions;
  double page_y = 0.0;
  std::vector<int> location_ys;
  bool ax_removed = false;
  bool ax_ignored = false;
  std::vector<base::DictValue> partial_reads;
  auto respond_cdp = [&](const std::string& method, const base::DictValue& params,
                         const std::string& session) -> ardia::CdpResult {
    if (method == "Target.setAutoAttach") return base::DictValue();
    if (method == "Accessibility.disable") {
      disabled_ax_sessions.insert(session);
      if (fail_ax_disable) return base::unexpected(std::string("disable failed"));
      return base::DictValue();
    }
    if (method == "Accessibility.getFullAXTree") {
      ++tree_reads;
      base::ListValue rprops;
      rprops.Append(MakeAxProp("url", base::Value("https://example.test/")));
      base::ListValue ch;
      if (!ax_removed) ch.Append("2");
      if (show_modal) ch.Append("3");
      base::ListValue nodes;
      nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "Root", std::move(rprops), std::move(ch)));
      if (!ax_removed) nodes.Append(MakeAxNode(2, 1, 10, "button", "Save", base::ListValue(), base::ListValue()));
      if (show_modal) {
        base::ListValue dprops;
        dprops.Append(MakeAxProp("modal", base::Value(true)));
        nodes.Append(MakeAxNode(3, 1, 30, "dialog", "Confirm", std::move(dprops), base::ListValue()));
      }
      return base::DictValue().Set("nodes", std::move(nodes));
    }
    if (method == "DOMSnapshot.captureSnapshot") {
      base::ListValue strings;
      strings.Append("MAIN").Append("https://example.test/").Append("#document").Append("BUTTON").Append("DIALOG");
      base::DictValue layout;
      base::ListValue node_idx;
      node_idx.Append(0).Append(1);
      base::ListValue bounds;
      bounds.Append(base::ListValue().Append(0.0).Append(0.0).Append(800.0).Append(600.0))
            .Append(base::ListValue().Append(20.0).Append(20.0).Append(80.0).Append(30.0));
      base::ListValue bnodes;
      bnodes.Append(1).Append(10);
      base::ListValue nnames;
      nnames.Append(2).Append(3);
      base::ListValue attrs;
      attrs.Append(base::ListValue()).Append(base::ListValue());
      if (show_modal) {
        node_idx.Append(2);
        bounds.Append(base::ListValue().Append(200.0).Append(200.0).Append(300.0).Append(200.0));
        bnodes.Append(30);
        nnames.Append(4);
        attrs.Append(base::ListValue());
      }
      layout.Set("nodeIndex", std::move(node_idx));
      layout.Set("bounds", std::move(bounds));
      base::DictValue nodes;
      nodes.Set("backendNodeId", std::move(bnodes));
      nodes.Set("nodeName", std::move(nnames));
      nodes.Set("attributes", std::move(attrs));
      base::DictValue doc;
      doc.Set("frameId", 0).Set("documentURL", 1).Set("scrollOffsetX", 0.0).Set("scrollOffsetY", 0.0).Set("contentWidth", 800.0).Set("contentHeight", 600.0).Set("nodes", std::move(nodes)).Set("layout", std::move(layout));
      return base::DictValue().Set("documents", base::ListValue().Append(std::move(doc))).Set("strings", std::move(strings));
    }
    if (method == "Accessibility.getPartialAXTree") {
      partial_reads.push_back(params.Clone());
      const int dom = params.FindInt("backendNodeId").value_or(0);
      base::DictValue node = MakeAxNode(2, 1, dom, ax_removed || ax_ignored ? "none" : "button", "Save", base::ListValue(), base::ListValue());
      if (ax_removed || ax_ignored) node.Set("ignored", true);
      return base::DictValue().Set("nodes", base::ListValue().Append(std::move(node)));
    }
    if (method == "Page.getLayoutMetrics") {
      return base::DictValue().Set(
          "cssVisualViewport",
          base::DictValue()
              .Set("pageX", 0.0)
              .Set("pageY", page_y)
              .Set("clientWidth", 800.0)
              .Set("clientHeight", 600.0));
    }
    if (method == "DOM.getNodeForLocation") {
      location_ys.push_back(params.FindInt("y").value_or(-1));
      return base::DictValue().Set("backendNodeId", hit_dom).Set("frameId", "MAIN");
    }
    if (method == "Input.dispatchMouseEvent") {
      return base::DictValue();
    }
    if (method == "DOM.scrollIntoViewIfNeeded") {
      return base::DictValue();
    }
    return base::DictValue();
  };

  auto pump = [&]() {
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  };

  {
    bool done = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    args.occlusion = false;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue) { done = true; };
    ardia::StartTabOp(&wc, args, std::move(reply));
    pump();
    CHECK(done);
    CHECK(ardia::g_cdp_attach_count == 1);
    CHECK(ardia::g_cdp_detach_count == 0);
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    ardia::g_resolve_item = 1;
    bool clicked = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) { clicked = out.FindBool("clicked").value_or(false); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    pump();
    CHECK(clicked);
    CHECK(ardia::g_cdp_attach_count == 1);
    CHECK(tree_reads == 1);
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    ardia::g_resolve_item = 1;
    bool clicked = true;
    std::string reason;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) {
      clicked = out.FindBool("clicked").value_or(true);
      const std::string* r = out.FindString("reason");
      if (r) reason = *r;
    };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.method == "Input.dispatchMouseEvent" &&
              s.params.FindString("type") &&
              *s.params.FindString("type") == "mouseMoved") {
            hit_dom = 999;
          }
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!clicked && reason == "moved");
    CHECK(tree_reads == 2);
  }

  {
    content::NavigationHandle nav;
    nav.committed = true;
    nav.same_doc = false;
    nav.primary_main = true;
    wc.NotifyDidFinishNavigation(&nav);
    CHECK(ardia::g_cdp_detach_count == 1);
  }

  {
    bool done = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    args.occlusion = false;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue) { done = true; };
    ardia::StartTabOp(&wc, args, std::move(reply));
    pump();
    CHECK(done);
    CHECK(ardia::g_cdp_attach_count == 2);
    CHECK(ardia::g_cdp_detach_count == 1);
    ardia::g_any_frame_refused = true;
    ardia::TriggerAllPolicyWatches();
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == 2);
    ardia::g_any_frame_refused = false;
  }

  {
    ardia::g_resolve_item = -1;
    std::string fail_err;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e99";
    ardia::Reply reply;
    reply.on_err = [&](std::string e) { fail_err = std::move(e); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    pump();
    CHECK(fail_err == "stale");
    CHECK(ardia::g_cdp_attach_count == 3);
    CHECK(ardia::g_cdp_detach_count == 3);
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    ardia::g_resolve_item = 1;
    bool clicked = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) { clicked = out.FindBool("clicked").value_or(false); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    bool sent_attach = false;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (!sent_attach && s.method == "Input.dispatchMouseEvent" &&
              s.params.FindString("type") &&
              *s.params.FindString("type") == "mouseMoved") {
            sent_attach = true;
            base::DictValue attach_params;
            attach_params.Set("sessionId", "S_HOVER")
                .Set("targetInfo", base::DictValue().Set("targetId", "T_HOVER").Set("type", "iframe"));
            cdp_state.event_sink.Run("Target.attachedToTarget", std::move(attach_params), "", 10, false);
          }
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(clicked);
    CHECK(tree_reads == 2);
    CHECK(disabled_ax_sessions.count("") == 1);
    CHECK(disabled_ax_sessions.count("S_HOVER") == 1);
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    show_modal = false;
    bool clicked = true;
    std::string reason;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.point = gfx::PointF(40.0f, 30.0f);
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) {
      clicked = out.FindBool("clicked").value_or(true);
      const std::string* r = out.FindString("reason");
      if (r) reason = *r;
    };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.method == "Input.dispatchMouseEvent" &&
              s.params.FindString("type") &&
              *s.params.FindString("type") == "mouseMoved") {
            show_modal = true;
          }
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(!clicked && reason == "moved");
    CHECK(tree_reads == 2);
    show_modal = false;
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    ardia::g_resolve_item = 1;
    bool clicked = false;
    bool saw_mouse_moved = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) { clicked = out.FindBool("clicked").value_or(false); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.method == "Input.dispatchMouseEvent" &&
              s.params.FindString("type") &&
              *s.params.FindString("type") == "mouseMoved") {
            saw_mouse_moved = true;
          }
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        if (saw_mouse_moved) {
          base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
          saw_mouse_moved = false;
        } else {
          for (auto& cb : cbs) std::move(cb).Run(true);
        }
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(clicked);
    CHECK(tree_reads == 2);
  }

  {
    tree_reads = 0;
    hit_dom = 10;
    page_y = 0.0;
    location_ys.clear();
    ardia::g_resolve_item = 1;
    bool clicked = false;
    bool scrolled = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) { clicked = out.FindBool("clicked").value_or(false); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
          if (!scrolled && s.method == "Page.getLayoutMetrics") {
            scrolled = true;
            page_y = 100.0;
          }
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(clicked);
    CHECK(tree_reads == 1);
    CHECK(location_ys.size() == 2);
    for (int y : location_ys) CHECK(y >= 100);
    page_y = 0.0;
  }

  for (const bool removed : {true, false}) {
    tree_reads = 0;
    hit_dom = 10;
    ardia::g_resolve_item = 1;
    partial_reads.clear();
    const uint64_t fallbacks_before = ardia::CliCounts().quick_recheck_fallbacks;
    const uint64_t quick_before = ardia::CliCounts().quick_rechecks;
    bool clicked = true;
    std::string reason;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kClick;
    args.ref = "e1";
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) {
      clicked = out.FindBool("clicked").value_or(true);
      const std::string* r = out.FindString("reason");
      if (r) reason = *r;
    };
    ardia::StartTabOp(&wc, args, std::move(reply));
    int guard = 0;
    while (!cdp_state.sent.empty() || !main_rfh.visual_callbacks.empty()) {
      CHECK(++guard < 200);
      if (!cdp_state.sent.empty()) {
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.method == "Input.dispatchMouseEvent" &&
              s.params.FindString("type") &&
              *s.params.FindString("type") == "mouseMoved") {
            ax_removed = removed;
            ax_ignored = !removed;
          }
          if (s.done) std::move(s.done).Run(respond_cdp(s.method, s.params, s.session));
        }
      }
      if (!main_rfh.visual_callbacks.empty()) {
        auto cbs = std::move(main_rfh.visual_callbacks);
        main_rfh.visual_callbacks.clear();
        for (auto& cb : cbs) std::move(cb).Run(true);
      }
    }
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(partial_reads.size() == 1);
    CHECK(partial_reads[0].FindInt("backendNodeId") == 10);
    CHECK(partial_reads[0].FindBool("fetchRelatives") == false);
    CHECK(tree_reads == 2);
    CHECK(ardia::CliCounts().quick_recheck_fallbacks == fallbacks_before + 1);
    CHECK(ardia::CliCounts().quick_rechecks == quick_before);
    if (removed) {
      CHECK(!clicked && reason == "moved");
    }
    ax_removed = false;
    ax_ignored = false;
  }

  {
    const int detaches_before = ardia::g_cdp_detach_count;
    fail_ax_disable = true;
    bool done = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    args.occlusion = false;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue) { done = true; };
    ardia::StartTabOp(&wc, args, std::move(reply));
    pump();
    CHECK(done);
    CHECK(ardia::g_cdp_detach_count == detaches_before + 1);
    fail_ax_disable = false;
  }

  ardia::ReleaseAllPooledTabProbes();
  base::OneShotTimer::ClearAll();
  ardia::g_cdp = nullptr;
  ardia::g_rfh_by_token_main = nullptr;
}

void TestEventDrivenSessionWakeupAndSettleWorldCache() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;

    content::RenderFrameHost main_rfh;
    main_rfh.token = "MAIN_EV";
    content::RenderFrameHost child_a;
    child_a.token = "CHILD_A";
    child_a.parent = &main_rfh;
    child_a.cross_process = true;
    content::RenderFrameHost child_b;
    child_b.token = "CHILD_B";
    child_b.parent = &main_rfh;
    child_b.cross_process = true;
    main_rfh.children.push_back(&child_a);
    main_rfh.children.push_back(&child_b);

    content::WebContents wc;
    wc.main_frame = &main_rfh;

    bool got_snapshot = false;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    args.occlusion = false;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue) {
      got_snapshot = true;
    };
    reply.on_err = [&](std::string e) {
      std::fprintf(stderr, "TabOp snapshot failed: %s\n", e.c_str());
      CHECK(false);
    };
    ardia::StartTabOp(&wc, args, std::move(reply));
    CHECK(cdp_state.event_sink);
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Target.setAutoAttach");
    auto auto_attach = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(auto_attach.done).Run(base::DictValue());
    CHECK(cdp_state.sent.empty());

    base::DictValue attach_a;
    attach_a.Set("sessionId", "SID_A")
        .Set("targetInfo",
             base::DictValue().Set("targetId", "CHILD_A").Set("type", "iframe"));
    cdp_state.event_sink.Run("Target.attachedToTarget", std::move(attach_a), "", 10, false);
    for (const auto& s : cdp_state.sent) {
      CHECK(s.method != "Accessibility.getFullAXTree");
      CHECK(s.method != "Page.getLayoutMetrics");
    }
    cdp_state.sent.clear();

    base::DictValue attach_b;
    attach_b.Set("sessionId", "SID_B")
        .Set("targetInfo",
             base::DictValue().Set("targetId", "CHILD_B").Set("type", "iframe"));
    cdp_state.event_sink.Run("Target.attachedToTarget", std::move(attach_b), "", 10, false);
    bool began_on_b = false;
    for (const auto& s : cdp_state.sent) {
      if (s.method == "Accessibility.getFullAXTree") {
        began_on_b = true;
      }
    }
    CHECK(began_on_b);

    int ax_reads = 0;
    bool saw_a = false;
    bool saw_b = false;
    auto drain_read = [&]() {
      int guard = 0;
      while (!cdp_state.sent.empty()) {
        CHECK(++guard < 100);
        auto batch = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& s : batch) {
          if (s.method == "Accessibility.getFullAXTree") {
            ++ax_reads;
            const std::string* frame_id = s.params.FindString("frameId");
            CHECK(frame_id);
            if (s.session == "SID_A") {
              CHECK(*frame_id == "CHILD_A");
              saw_a = true;
            }
            if (s.session == "SID_B") {
              CHECK(*frame_id == "CHILD_B");
              saw_b = true;
            }
            if (*frame_id == "CHILD_A") CHECK(s.session == "SID_A");
            if (*frame_id == "CHILD_B") CHECK(s.session == "SID_B");
            if (s.done) {
              base::ListValue rprops;
              rprops.Append(MakeAxProp("url", base::Value("https://example.test/")));
              base::ListValue ch;
              ch.Append("2");
              base::ListValue nodes;
              nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "Root",
                                      std::move(rprops), std::move(ch)));
              nodes.Append(MakeAxNode(2, 1, 10, "button", "Go",
                                      base::ListValue(), base::ListValue()));
              std::move(s.done).Run(
                  base::DictValue().Set("nodes", std::move(nodes)));
            }
          } else if (s.method == "Page.getLayoutMetrics") {
            if (s.done) {
              std::move(s.done).Run(base::DictValue().Set(
                  "cssVisualViewport",
                  base::DictValue()
                      .Set("pageX", 0.0)
                      .Set("pageY", 0.0)
                      .Set("clientWidth", 1000.0)
                      .Set("clientHeight", 800.0)));
            }
          } else if (s.method == "DOMSnapshot.captureSnapshot") {
            if (s.done) {
              const std::string frame_tok =
                  s.session == "SID_A"   ? "CHILD_A"
                  : s.session == "SID_B" ? "CHILD_B"
                                         : "MAIN_EV";
              base::ListValue strings;
              strings.Append(frame_tok)
                  .Append("https://example.test/")
                  .Append("#document")
                  .Append("BUTTON");
              base::DictValue layout;
              layout.Set("nodeIndex", base::ListValue().Append(0).Append(1));
              layout.Set(
                  "bounds",
                  base::ListValue()
                      .Append(base::ListValue()
                                  .Append(0.0)
                                  .Append(0.0)
                                  .Append(1000.0)
                                  .Append(800.0))
                      .Append(base::ListValue()
                                  .Append(10.0)
                                  .Append(10.0)
                                  .Append(80.0)
                                  .Append(30.0)));
              base::DictValue nodes;
              nodes.Set("backendNodeId", base::ListValue().Append(1).Append(10));
              nodes.Set("nodeName", base::ListValue().Append(2).Append(3));
              nodes.Set("attributes",
                        base::ListValue()
                            .Append(base::ListValue())
                            .Append(base::ListValue()));
              base::DictValue doc;
              doc.Set("frameId", 0)
                  .Set("documentURL", 1)
                  .Set("scrollOffsetX", 0.0)
                  .Set("scrollOffsetY", 0.0)
                  .Set("contentWidth", 1000.0)
                  .Set("contentHeight", 800.0)
                  .Set("nodes", std::move(nodes))
                  .Set("layout", std::move(layout));
              std::move(s.done).Run(
                  base::DictValue()
                      .Set("documents", base::ListValue().Append(std::move(doc)))
                      .Set("strings", std::move(strings)));
            }
          } else if (s.method == "DOM.getFrameOwner") {
            if (s.done) {
              std::move(s.done).Run(base::DictValue().Set("backendNodeId", 2));
            }
          } else if (s.done) {
            std::move(s.done).Run(base::DictValue());
          }
        }
      }
    };

    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
    drain_read();
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(got_snapshot);
    CHECK(saw_a);
    CHECK(saw_b);
    CHECK(ax_reads == 3);
    base::OneShotTimer::ClearAll();
  }

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::RenderFrameHost main_rfh;
    main_rfh.token = "F_PARKED_OK";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    ardia::StubTab() = &wc;

    bool settled_ok = false;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", true).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue out) {
      settled_ok = out.FindBool("settled").value_or(false);
    };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on = std::move(cdp_state.sent[1]);
    auto warm_world = std::move(cdp_state.sent[2]);
    cdp_state.sent.clear();
    std::move(net_on.done).Run(base::DictValue());
    CHECK(cdp_state.sent.empty());
    std::move(warm_world.done).Run(base::DictValue().Set("executionContextId", 77));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 77);
    auto ev_ok = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_ok.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(settled_ok);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::RenderFrameHost main_rfh;
    main_rfh.token = "F_NAV_PARKED";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    ardia::StubTab() = &wc;

    bool settled_ok = false;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", true).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue out) {
      settled_ok = out.FindBool("settled").value_or(false);
    };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on = std::move(cdp_state.sent[1]);
    auto warm_world = std::move(cdp_state.sent[2]);
    cdp_state.sent.clear();
    std::move(net_on.done).Run(base::DictValue());
    CHECK(cdp_state.sent.empty());

    content::NavigationHandle sub_nav;
    sub_nav.id = 91;
    sub_nav.committed = true;
    sub_nav.same_doc = false;
    sub_nav.primary_main = false;
    wc.NotifyDidFinishNavigation(&sub_nav);
    CHECK(cdp_state.sent.empty());

    content::NavigationHandle main_nav;
    main_nav.id = 92;
    main_nav.committed = true;
    main_nav.same_doc = false;
    main_nav.primary_main = true;
    wc.NotifyDidFinishNavigation(&main_nav);
    CHECK(cdp_state.sent.empty());

    std::move(warm_world.done).Run(base::DictValue().Set("executionContextId", 11));
    CHECK(cdp_state.sent.empty());

    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(16));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Page.createIsolatedWorld");
    auto fresh_world = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();

    std::move(fresh_world.done).Run(base::DictValue().Set("executionContextId", 88));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 88);
    auto ev_old_doc = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();

    content::NavigationHandle eval_nav;
    eval_nav.id = 93;
    eval_nav.committed = true;
    eval_nav.same_doc = false;
    eval_nav.primary_main = true;
    wc.NotifyDidFinishNavigation(&eval_nav);

    std::move(ev_old_doc.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(!settled_ok);

    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(16));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Page.createIsolatedWorld");
    auto new_doc_world = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(new_doc_world.done).Run(base::DictValue().Set("executionContextId", 95));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 95);
    auto ev_ok = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_ok.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(settled_ok);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::RenderFrameHost main_rfh;
    main_rfh.token = "F_WARM_FAIL_AND_TIMEOUT";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    ardia::StubTab() = &wc;

    bool settled_ok = false;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 200).Set("idle", true).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue out) {
      settled_ok = out.FindBool("settled").value_or(false);
    };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on = std::move(cdp_state.sent[1]);
    auto warm_world = std::move(cdp_state.sent[2]);
    cdp_state.sent.clear();
    std::move(net_on.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(200));
    CHECK(cdp_state.sent.empty());

    std::move(warm_world.done).Run(base::unexpected<std::string>("early fail"));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Page.createIsolatedWorld");
    auto retry_world = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(retry_world.done).Run(base::DictValue().Set("executionContextId", 55));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 55);
    auto ev_ok = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_ok.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(settled_ok);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::RenderFrameHost main_rfh;
    main_rfh.token = "F_CACHE_FALLBACK_AND_TIMEOUT";
    content::WebContents wc;
    wc.main_frame = &main_rfh;
    ardia::StubTab() = &wc;

    bool settled_ok = false;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", true).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue out) {
      settled_ok = out.FindBool("settled").value_or(false);
    };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 3);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on = std::move(cdp_state.sent[1]);
    auto warm_world = std::move(cdp_state.sent[2]);
    cdp_state.sent.clear();
    std::move(warm_world.done).Run(base::DictValue().Set("executionContextId", 42));
    std::move(net_on.done).Run(base::DictValue());
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 42);
    auto ev_timeout = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_timeout.done).Run(base::unexpected<std::string>("timed out"));
    CHECK(cdp_state.sent.empty());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(16));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 42);
    auto ev_stale = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_stale.done).Run(base::unexpected<std::string>("context gone"));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Page.createIsolatedWorld");
    auto fresh_world = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(fresh_world.done).Run(base::DictValue().Set("executionContextId", 99));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Runtime.evaluate");
    CHECK(cdp_state.sent[0].params.FindInt("contextId") == 99);
    auto ev_ok = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(ev_ok.done).Run(base::DictValue().Set("result", base::DictValue().Set("value", false)));
    CHECK(settled_ok);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }
}

void TestProbePoolDropsAfterFailedDisable() {
  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::RenderFrameHost main_rfh;
    main_rfh.token = "MAIN_W18_PROBE";
    content::WebContents wc;
    wc.main_frame = &main_rfh;

    auto session = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    CHECK(session != nullptr);
    ardia::PutPooledTabProbe(&wc, std::move(session), {});
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Accessibility.disable");
    auto disable_cb = std::move(cdp_state.sent[0].done);
    cdp_state.sent.clear();
    std::move(disable_cb).Run(base::unexpected(std::string("disable boom")));

    auto leased = ardia::TakePooledTabProbe(&wc);
    CHECK(leased.probe == nullptr);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    const int detaches = ardia::g_cdp_detach_count;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), {});
    CHECK(cdp_state.sent.size() == 1);
    auto late_disable = std::move(cdp_state.sent[0].done);
    cdp_state.sent.clear();
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    CHECK(ardia::g_cdp_detach_count == detaches);
    std::move(late_disable).Run(base::unexpected(std::string("late disable boom")));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    const int detaches = ardia::g_cdp_detach_count;
    ardia::TabProbeTargets targets;
    targets.children["T1"] = "S1";
    targets.parents["S1"] = "";
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), std::move(targets));
    CHECK(cdp_state.sent.size() == 2);
    auto disables = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    std::move(disables[0].done).Run(base::DictValue());
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    std::move(disables[1].done).Run(base::DictValue());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    ardia::LeasedProbe leased = ardia::TakePooledTabProbe(&wc);
    CHECK(leased.probe != nullptr);
    CHECK(leased.targets.children.size() == 1 && leased.targets.children["T1"] == "S1");
    CHECK(ardia::g_cdp_detach_count == detaches);
    leased.probe.reset();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }
}

base::DictValue IframeAttached(const char* session, const char* target) {
  return base::DictValue()
      .Set("sessionId", session)
      .Set("targetInfo", base::DictValue().Set("targetId", target).Set("type", "iframe"));
}

void TestProbePoolPrunesNestedSessionsAndCapsWarmProbes() {
  {
    ardia::TabProbeTargets targets;
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_PARENT", "T_PARENT"), false));
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "S_PARENT", "Target.attachedToTarget", IframeAttached("S_GRAND", "T_GRAND"), false));
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "S_GRAND", "Target.attachedToTarget", IframeAttached("S_GREAT", "T_GREAT"), false));
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_SIBLING", "T_SIBLING"), false));
    CHECK(targets.children.size() == 4);
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_PARENT"), false));
    CHECK(targets.children.size() == 1 && targets.children["T_SIBLING"] == "S_SIBLING");
    CHECK(targets.parents.size() == 1 && targets.parents.count("S_SIBLING") == 1);
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_GRAND"), false));
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    ardia::TabProbeTargets targets;
    ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_PARENT", "T_PARENT"), false);
    ardia::HandleTabTargetEvent(nullptr, targets, "S_PARENT", "Target.attachedToTarget", IframeAttached("S_GRAND", "T_GRAND"), false);
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), std::move(targets));
    CHECK(cdp_state.sent.size() == 3);
    CHECK(cdp_state.event_sink);
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_PARENT"), "", 10, false);
    auto disables = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    for (auto& disable : disables) std::move(disable.done).Run(base::DictValue());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    ardia::LeasedProbe leased = ardia::TakePooledTabProbe(&wc);
    CHECK(leased.probe != nullptr);
    CHECK(leased.targets.children.empty());
    CHECK(leased.targets.parents.empty());
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    cdp_state.sync_reply = true;
    cdp_state.responder = [](const std::string&, const base::DictValue&, const std::string&) -> ardia::CdpResult {
      return base::DictValue();
    };
    ardia::g_cdp = &cdp_state;
    std::vector<std::unique_ptr<content::WebContents>> tabs;
    for (int i = 0; i < 9; ++i) tabs.push_back(std::make_unique<content::WebContents>());
    auto put = [&](int i) {
      ardia::PutPooledTabProbe(tabs[i].get(), ardia::CdpSession::Attach(tabs[i].get(), ardia::CdpAccess{}, nullptr), {});
    };
    const int detaches = ardia::g_cdp_detach_count;
    for (int i = 0; i < 8; ++i) put(i);
    CHECK(ardia::g_cdp_detach_count == detaches);
    put(8);
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(tabs[0].get()).probe == nullptr);
    ardia::LeasedProbe second = ardia::TakePooledTabProbe(tabs[1].get());
    CHECK(second.probe != nullptr);
    ardia::PutPooledTabProbe(tabs[1].get(), std::move(second.probe), {});
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    put(0);
    CHECK(ardia::g_cdp_detach_count == detaches + 2);
    CHECK(ardia::TakePooledTabProbe(tabs[2].get()).probe == nullptr);
    CHECK(ardia::TakePooledTabProbe(tabs[1].get()).probe != nullptr);
    CHECK(ardia::TakePooledTabProbe(tabs[8].get()).probe != nullptr);
    tabs.clear();
    ardia::ReleaseAllPooledTabProbes();
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }
}

void TestWarmProbesAttachOnlyIframes() {
  CheckIframeOnly(ardia::TabProbeAutoAttachParams());
  CheckIframeOnly(ardia::SettleAutoAttachParams());

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    ardia::TabProbeTargets targets;
    CHECK(ardia::HandleTabTargetEvent(probe.get(), targets, "", "Target.attachedToTarget", IframeAttached("S1", "T1"), false));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Target.setAutoAttach" && cdp_state.sent[0].session == "S1");
    CheckIframeOnly(cdp_state.sent[0].params);
    cdp_state.sent.clear();
    CHECK(!ardia::HandleTabTargetEvent(probe.get(), targets, "S1", "Target.attachedToTarget", TargetAttached("SW1", "W1", "service_worker"), false));
    CHECK(targets.incomplete);
    CHECK(targets.children.size() == 1 && !targets.children.count("W1"));
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Target.detachFromTarget" && cdp_state.sent[0].session == "S1");
    CHECK(*cdp_state.sent[0].params.FindString("sessionId") == "SW1");
    probe.reset();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::TabProbeTargets targets;
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", base::DictValue(), false));
    CHECK(targets.incomplete);
  }

  {
    ardia::TabProbeTargets targets;
    for (size_t i = 0; i < ardia::kMaxProbeChildSessions; ++i) {
      const std::string n = std::to_string(i);
      CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached(("S" + n).c_str(), ("T" + n).c_str()), false));
    }
    CHECK(!targets.incomplete);
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S0_again", "T0"), false));
    CHECK(!targets.incomplete);
    CHECK(targets.parents.size() == ardia::kMaxProbeChildSessions);
    CHECK(!targets.parents.count("S0") && targets.parents.count("S0_again"));
    CHECK(targets.children["T0"] == "S0_again");
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_OVER", "T_OVER"), false));
    CHECK(targets.incomplete);
    CHECK(targets.children.size() == ardia::kMaxProbeChildSessions);
  }
  {
    ardia::TabProbeTargets targets;
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_OLD", "T_TOP"), false));
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "S_OLD", "Target.attachedToTarget", IframeAttached("S_KID", "T_KID"), false));
    CHECK(ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.attachedToTarget", IframeAttached("S_NEW", "T_TOP"), false));
    CHECK(!targets.parents.count("S_OLD") && !targets.parents.count("S_KID"));
    CHECK(!targets.incomplete);
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "S_KID", "Target.attachedToTarget", IframeAttached("S_ORPHAN", "T_ORPHAN"), false));
    CHECK(targets.incomplete && !targets.parents.count("S_ORPHAN") && !targets.children.count("T_ORPHAN"));
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    ardia::TabProbeTargets targets;
    targets.incomplete = true;
    const int detaches = ardia::g_cdp_detach_count;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), std::move(targets));
    CHECK(cdp_state.sent.empty());
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    ardia::g_cdp = nullptr;
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState cdp_state;
    cdp_state.sync_reply = true;
    cdp_state.responder = [](const std::string&, const base::DictValue&, const std::string&) -> ardia::CdpResult {
      return base::DictValue();
    };
    ardia::g_cdp = &cdp_state;
    content::WebContents wc;
    const int detaches = ardia::g_cdp_detach_count;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), {});
    CHECK(cdp_state.event_sink);
    cdp_state.sent.clear();
    cdp_state.event_sink.Run("Target.attachedToTarget", TargetAttached("SW", "W", "service_worker"), "", 10, false);
    CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Target.detachFromTarget");
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    base::OneShotTimer::ClearAll();
    ardia::g_cdp = nullptr;
  }
}

void TestWarmProbesDropOnPolicyRevocationAndTeardown() {
  ardia::FakeCdpState cdp_state;
  cdp_state.sync_reply = true;
  cdp_state.responder = [](const std::string&, const base::DictValue&, const std::string&) -> ardia::CdpResult {
    return base::DictValue();
  };
  ardia::g_cdp = &cdp_state;

  {
    ardia::ReleaseAllPooledTabProbes();
    content::WebContents wc;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), {});
    CHECK(!ardia::g_policy_watches.empty());
    ardia::TriggerAllPolicyWatches();
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    ardia::LeasedProbe kept = ardia::TakePooledTabProbe(&wc);
    CHECK(kept.probe != nullptr);
    ardia::PutPooledTabProbe(&wc, std::move(kept.probe), {});
    const int detaches = ardia::g_cdp_detach_count;
    ardia::g_any_frame_refused = true;
    ardia::TriggerAllPolicyWatches();
    ardia::g_any_frame_refused = false;
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
    CHECK(ardia::g_policy_watches.empty());
  }

  {
    ardia::ReleaseAllPooledTabProbes();
    const int refs = ardia::g_default_host.ref_count;
    auto wc = std::make_unique<content::WebContents>();
    ardia::PutPooledTabProbe(wc.get(), ardia::CdpSession::Attach(wc.get(), ardia::CdpAccess{}, nullptr), {});
    CHECK(ardia::g_default_host.ref_count == refs + 1);
    const int detaches = ardia::g_cdp_detach_count;
    wc.reset();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::g_default_host.ref_count == refs);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  }

  {
    struct Watcher : content::WebContentsObserver {
      using content::WebContentsObserver::WebContentsObserver;
      void WebContentsDestroyed() override { gone = true; }
      bool gone = false;
    };
    auto wc = std::make_unique<content::WebContents>();
    auto watcher = std::make_unique<Watcher>(wc.get());
    wc.reset();
    CHECK(watcher->gone && watcher->web_contents() == nullptr);
    watcher.reset();
  }

  cdp_state.sync_reply = false;
  cdp_state.sent.clear();
  {
    ardia::ReleaseAllPooledTabProbes();
    content::RenderFrameHost main_rfh;
    main_rfh.token = "F_CLOSE";
    ardia::g_rfh_by_token_main = &main_rfh;
    ardia::g_rfh_by_token_child = nullptr;
    auto wc = std::make_unique<content::WebContents>();
    wc->main_frame = &main_rfh;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    std::string error;
    ardia::Reply reply;
    reply.on_ok = [](base::DictValue) { CHECK(false); };
    reply.on_err = [&](std::string e) { error = e; };
    ardia::StartTabOp(wc.get(), args, std::move(reply));
    CHECK(cdp_state.sent.size() == 1);
    auto attach = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(attach.done).Run(base::DictValue());
    CHECK(!cdp_state.sent.empty());
    auto reads = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    const int detaches = ardia::g_cdp_detach_count;
    wc.reset();
    CHECK(error == "the tab closed");
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    for (auto& read : reads) {
      std::move(read.done).Run(base::unexpected(std::string("the tab's DevTools target closed")));
    }
    CHECK(cdp_state.sent.empty());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    ardia::g_rfh_by_token_main = nullptr;
  }

  base::OneShotTimer::ClearAll();
  ardia::g_cdp = nullptr;
}

void TestPageReaderBoundsLargeReads() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_MAIN";
  std::vector<std::unique_ptr<content::RenderFrameHost>> frames;
  std::map<std::string, std::string> children;
  for (int i = 0; i < 6; ++i) {
    auto frame = std::make_unique<content::RenderFrameHost>();
    frame->token = "F_OOP" + std::to_string(i);
    frame->parent = &main_rfh;
    frame->cross_process = true;
    main_rfh.children.push_back(frame.get());
    children[frame->token] = "S_OOP" + std::to_string(i);
    frames.push_back(std::move(frame));
  }
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
  ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
  std::optional<base::expected<ardia::PageModel, std::string>> result;
  reader.Read([&](base::expected<ardia::PageModel, std::string> r) { result = std::move(r); });

  const auto large = [&]() {
    int n = 0;
    for (const auto& s : cdp_state.sent) {
      if (s.done && (s.method == "DOMSnapshot.captureSnapshot" || s.method == "Accessibility.getFullAXTree")) ++n;
    }
    return n;
  };
  CHECK(large() == ardia::kMaxLargeReadsInFlight);
  int total_large = 0;
  int peak = large();
  bool main_tree_failed = false;
  while (large() > 0) {
    auto it = std::find_if(cdp_state.sent.begin(), cdp_state.sent.end(), [](const ardia::SentCdp& s) {
      return s.done && (s.method == "DOMSnapshot.captureSnapshot" || s.method == "Accessibility.getFullAXTree");
    });
    ardia::SentCdp read = std::move(*it);
    cdp_state.sent.erase(it);
    ++total_large;
    const bool main_tree = read.method == "Accessibility.getFullAXTree" && *read.params.FindString("frameId") == "F_MAIN";
    main_tree_failed = main_tree_failed || main_tree;
    std::move(read.done).Run(base::unexpected(std::string(
        "the reply is 300 bytes and the replies already waiting to be read would go over 256 bytes; ask for less")));
    peak = std::max(peak, large());
    CHECK(peak <= ardia::kMaxLargeReadsInFlight);
  }
  CHECK(total_large == 14);
  CHECK(main_tree_failed);
  for (auto& s : cdp_state.sent) {
    if (!s.done) continue;
    if (s.method == "Page.getLayoutMetrics") {
      std::move(s.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("clientWidth", 100.0).Set("clientHeight", 100.0)));
    } else {
      std::move(s.done).Run(base::unexpected(std::string("gone")));
    }
  }
  CHECK(result.has_value() && !result->has_value());
  CHECK(result->error().find("accessibility tree couldn't be read") != std::string::npos);
  CHECK(result->error().find("ask for less") != std::string::npos);
  probe.reset();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_cdp = nullptr;
}

void TestSettleRequestsFollowChildSessions() {
  const base::TimeTicks now = base::TimeTicks();
  {
    ardia::SettleRequests requests;
    CHECK(requests.Add("", "r0", now));
    CHECK(!requests.Add("S_UNKNOWN", "r1", now));
    CHECK(requests.Attach("", "S1"));
    CHECK(requests.Attach("S1", "S2"));
    CHECK(!requests.Attach("S_UNKNOWN", "S3"));
    CHECK(requests.Add("S1", "r1", now));
    CHECK(requests.Add("S2", "r2", now));
    CHECK(requests.Add("S2", "r3", now));
    CHECK(!requests.Add("S2", "r3", now));
    CHECK(requests.Add("", "r1", now));
    CHECK(requests.Contains("", "r1") && requests.Contains("S1", "r1"));
    CHECK(requests.size() == 5);
    CHECK(requests.Detach("S1") == 3);
    CHECK(requests.size() == 2 && requests.sessions() == 0);
    CHECK(requests.Contains("", "r1") && !requests.Contains("S1", "r1"));
    CHECK(requests.Finish("", "r1"));
    CHECK(!requests.Contains("", "r1"));
    CHECK(requests.size() == 1);
    CHECK(!requests.Add("S2", "r4", now));
    CHECK(!requests.Finish("S2", "r2"));
    int long_lived = 0;
    CHECK(requests.Count(base::Seconds(10), &long_lived) == 1 && long_lived == 0);
    for (size_t i = 0; i < ardia::kMaxSettleSessions; ++i) {
      CHECK(requests.Attach("", "C" + std::to_string(i)));
    }
    CHECK(!requests.Attach("", "C_OVER"));
    CHECK(requests.Attach("", "C0"));
  }
  {
    ardia::SettleRequests full;
    for (size_t i = 0; i < ardia::kMaxSettleRequests; ++i) {
      CHECK(full.Add("", "q" + std::to_string(i), now));
    }
    CHECK(!full.overflowed());
    CHECK(!full.Add("", "q_over", now));
    CHECK(full.overflowed() && full.size() == ardia::kMaxSettleRequests);
  }

  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_SETTLE";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  ardia::StubTab() = &wc;
  {
    std::optional<base::DictValue> out;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", false).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue o) { out = std::move(o); };
    call.reply_.on_err = [](std::string) { CHECK(false); };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 2);
    CHECK(cdp_state.sent[0].method == "Target.setAutoAttach");
    CheckIframeOnly(cdp_state.sent[0].params);
    auto root_attach = std::move(cdp_state.sent[0]);
    auto net_on = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    std::move(root_attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_CHILD", "T_CHILD"), "", 10, false);
    CHECK(cdp_state.sent.size() == 2);
    CHECK(cdp_state.sent[0].method == "Target.setAutoAttach" && cdp_state.sent[0].session == "S_CHILD");
    CheckIframeOnly(cdp_state.sent[0].params);
    CHECK(cdp_state.sent[1].method == "Network.enable" && cdp_state.sent[1].session == "S_CHILD");
    cdp_state.sent.clear();
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "r_child"), "S_CHILD", 10, false);
    std::move(net_on.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(200));
    CHECK(!out.has_value());
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_CHILD"), "", 10, false);
    CHECK(out.has_value());
    CHECK(out->FindBool("settled").value_or(false));
    CHECK(out->FindDict("network")->FindInt("inflight").value_or(-1) == 0);
    CHECK(out->FindDict("network")->FindBool("tracked").value_or(false));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }
  {
    std::optional<base::DictValue> out;
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", 0).Set("idle", false).Set("frame", false);
    call.reply_.on_ok = [&](base::DictValue o) { out = std::move(o); };
    ac_cli_wait_settled(call);
    std::move(cdp_state.sent[0].done).Run(base::DictValue());
    auto net_on = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    cdp_state.event_sink.Run("Target.attachedToTarget", TargetAttached("S_WORKER", "T_WORKER", "service_worker"), "", 10, false);
    CHECK(cdp_state.sent.size() == 1);
    CHECK(cdp_state.sent[0].method == "Target.detachFromTarget");
    CHECK(*cdp_state.sent[0].params.FindString("sessionId") == "S_WORKER");
    cdp_state.sent.clear();
    std::move(net_on.done).Run(base::DictValue());
    CHECK(out.has_value() && out->FindBool("settled").value_or(false));
    CHECK(!out->FindDict("network")->FindBool("tracked").value_or(true));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  }
  ardia::StubTab() = nullptr;
  ardia::g_cdp = nullptr;
}

base::DictValue SnapshotDoc(int frame, int root, int button, size_t extra_ids) {
  base::ListValue ids;
  ids.Append(root).Append(button);
  for (size_t i = 0; i < extra_ids; ++i) ids.Append(static_cast<int>(1000 + i));
  base::DictValue nodes;
  nodes.Set("backendNodeId", std::move(ids));
  nodes.Set("nodeName", base::ListValue().Append(2).Append(3));
  nodes.Set("attributes", base::ListValue().Append(base::ListValue()).Append(base::ListValue()));
  base::DictValue layout;
  layout.Set("nodeIndex", base::ListValue().Append(0).Append(1));
  layout.Set("bounds", base::ListValue()
                           .Append(base::ListValue().Append(0).Append(0).Append(1000).Append(700))
                           .Append(base::ListValue().Append(40).Append(20).Append(30).Append(30)));
  base::DictValue doc;
  doc.Set("frameId", frame).Set("documentURL", 1).Set("scrollOffsetX", 0.0).Set("scrollOffsetY", 0.0).Set("nodes", std::move(nodes)).Set("layout", std::move(layout));
  return doc;
}

base::DictValue MainDoc(const std::string& frame, size_t extra_ids, bool with_child) {
  base::ListValue strings;
  strings.Append(frame).Append("https://example.com/").Append("#document").Append("BUTTON").Append("F_C");
  base::ListValue documents;
  documents.Append(SnapshotDoc(0, 1, 11, extra_ids));
  if (with_child) documents.Append(SnapshotDoc(4, 21, 31, 0));
  return base::DictValue().Set("strings", std::move(strings)).Set("documents", std::move(documents));
}

size_t g_tree_pad_main = 0;
int g_fail_metrics = 0;
size_t g_tree_pad_child = 0;

base::DictValue MainTree(size_t filler, int root = 1, int button = 11, size_t pad = 0) {
  base::ListValue rprops;
  rprops.Append(MakeAxProp("url", base::Value("https://example.com/")));
  base::ListValue nodes;
  nodes.Append(MakeAxNode(1, -1, root, "RootWebArea", "Root", std::move(rprops), base::ListValue().Append("2")));
  nodes.Append(MakeAxNode(2, 1, button, "button", "Go", base::ListValue(), base::ListValue()));
  for (size_t i = 0; i < filler; ++i) nodes.Append(base::DictValue());
  for (size_t i = 0; pad && i < 70; ++i) {
    nodes.Append(base::DictValue().Set("description", std::string(pad, 'd')));
  }
  return base::DictValue().Set("nodes", std::move(nodes));
}

void AnswerReads(ardia::FakeCdpState& cdp_state, size_t main_extra_ids, size_t child_tree_filler, double page_y, bool with_child = false) {
  auto sent = std::move(cdp_state.sent);
  cdp_state.sent.clear();
  for (auto& s : sent) {
    if (!s.done) continue;
    const std::string* frame = s.params.FindString("frameId");
    if (s.method == "Page.getLayoutMetrics" && g_fail_metrics > 0) {
      --g_fail_metrics;
      std::move(s.done).Run(base::unexpected(std::string("timed out")));
    } else if (s.method == "Page.getLayoutMetrics") {
      std::move(s.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 0.0).Set("pageY", page_y)));
    } else if (s.method == "DOMSnapshot.captureSnapshot" && s.session.empty()) {
      std::move(s.done).Run(MainDoc("F_M", main_extra_ids, with_child));
    } else if (s.method == "Accessibility.getFullAXTree" && frame && *frame == "F_M") {
      std::move(s.done).Run(MainTree(0, 1, 11, g_tree_pad_main));
    } else if (s.method == "Accessibility.getFullAXTree" && frame && *frame == "F_C" && child_tree_filler) {
      std::move(s.done).Run(MainTree(child_tree_filler - 1, 21, 31, g_tree_pad_child));
    } else if (s.method == "DOM.getFrameOwner" && with_child) {
      std::move(s.done).Run(base::DictValue().Set("backendNodeId", 11));
    } else {
      std::move(s.done).Run(base::unexpected(std::string("gone")));
    }
  }
}

void TestPageReaderCapsRetainedNodes() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  content::RenderFrameHost child_rfh;
  child_rfh.token = "F_C";
  child_rfh.parent = &main_rfh;
  main_rfh.children.push_back(&child_rfh);
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = &child_rfh;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  std::map<std::string, std::string> children;
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
  const auto read = [&](size_t main_extra_ids, size_t child_tree_filler) {
    ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
    std::optional<base::expected<ardia::PageModel, std::string>> result;
    reader.Read([&](base::expected<ardia::PageModel, std::string> r) { result = std::move(r); });
    for (int round = 0; round < 4 && !result; ++round) {
      AnswerReads(cdp_state, main_extra_ids, child_tree_filler, 0.0, true);
    }
    CHECK(result.has_value());
    return std::move(*result);
  };
  auto small = read(0, 1);
  CHECK(small.has_value());
  CHECK(!small->frames_truncated && small->frames.size() == 2);
  auto child_over = read(0, ardia::kMaxRetainedAxNodes);
  CHECK(child_over.has_value());
  CHECK(child_over->frames_truncated);
  g_tree_pad_child = 1024 * 1024;
  auto child_heavy = read(0, 1);
  g_tree_pad_child = 0;
  CHECK(child_heavy.has_value() && child_heavy->frames_truncated);
  g_tree_pad_main = 1024 * 1024;
  auto main_heavy = read(0, 1);
  g_tree_pad_main = 0;
  CHECK(!main_heavy.has_value());
  CHECK(main_heavy.error().find("more elements than Ardia reads at once") != std::string::npos);
  g_tree_pad_main = 512 * 1024;
  auto main_fits = read(0, 1);
  g_tree_pad_main = 0;
  CHECK(main_fits.has_value() && !main_fits->frames_truncated);
  auto main_over = read(ardia::kMaxRetainedDomNodes, 0);
  CHECK(!main_over.has_value());
  CHECK(main_over.error() == "the page has more elements than Ardia reads at once");
  probe.reset();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_rfh_by_token_child = nullptr;
  ardia::g_cdp = nullptr;
}

void TestPageReaderRetriesTransientFailures() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  std::map<std::string, std::string> children;
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
  enum class Fault { kNone, kTreeError, kMetricsError, kSnapshotError };
  const std::string over_cap =
      "the reply is 300000000" + std::string(ardia::kCdpReplyOverCap) + "; ask for less";
  const std::string queue_pressure =
      "the reply is 9000 bytes and the replies already waiting to be read would go over 268435456 bytes; ask for less";
  const auto read = [&](Fault fault, size_t main_extra_ids, std::string fault_error = "No target with given id") {
    cdp_state.sent.clear();
    ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
    std::optional<base::expected<ardia::PageModel, std::string>> result;
    reader.Read([&](base::expected<ardia::PageModel, std::string> r) { result = std::move(r); });
    for (int round = 0; round < 4 && !result; ++round) {
      auto sent = std::move(cdp_state.sent);
      cdp_state.sent.clear();
      for (auto& step : sent) {
        if (!step.done) continue;
        if (fault == Fault::kMetricsError && step.method == "Page.getLayoutMetrics") {
          std::move(step.done).Run(base::unexpected(std::string("timed out")));
        } else if (fault == Fault::kTreeError && step.method == "Accessibility.getFullAXTree") {
          std::move(step.done).Run(base::unexpected(fault_error));
        } else if (fault == Fault::kSnapshotError && step.method == "DOMSnapshot.captureSnapshot") {
          std::move(step.done).Run(base::unexpected(fault_error));
        } else if (step.method == "Page.getLayoutMetrics") {
          std::move(step.done).Run(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 0.0).Set("pageY", 0.0)));
        } else if (step.method == "DOMSnapshot.captureSnapshot") {
          std::move(step.done).Run(MainDoc("F_M", main_extra_ids, false));
        } else if (step.method == "Accessibility.getFullAXTree") {
          std::move(step.done).Run(MainTree(0, 1, 11, g_tree_pad_main));
        } else {
          std::move(step.done).Run(base::unexpected(std::string("gone")));
        }
      }
    }
    CHECK(result.has_value());
    return std::make_pair(result->has_value() ? std::string() : result->error(),
                          reader.failed_permanently());
  };

  auto tree_error = read(Fault::kTreeError, 0);
  CHECK(tree_error.first.find("accessibility tree couldn't be read") != std::string::npos);
  CHECK(!tree_error.second);
  auto metrics_error = read(Fault::kMetricsError, 0);
  CHECK(metrics_error.first == "the page's viewport couldn't be read");
  CHECK(!metrics_error.second);
  main_rfh.live = false;
  auto not_live = read(Fault::kNone, 0);
  main_rfh.live = true;
  CHECK(not_live.first == "this page can't be read" && !not_live.second);

  g_tree_pad_main = 1024 * 1024;
  auto tree_oversized = read(Fault::kNone, 0);
  g_tree_pad_main = 0;
  CHECK(tree_oversized.first.find("the page has more elements than Ardia reads at once") != std::string::npos);
  CHECK(tree_oversized.second);
  auto dom_oversized = read(Fault::kNone, ardia::kMaxRetainedDomNodes);
  CHECK(dom_oversized.first == "the page has more elements than Ardia reads at once");
  CHECK(dom_oversized.second);
  auto dom_oversized_no_layout = read(Fault::kMetricsError, ardia::kMaxRetainedDomNodes);
  CHECK(dom_oversized_no_layout.first == "the page has more elements than Ardia reads at once");
  CHECK(dom_oversized_no_layout.second);
  g_tree_pad_main = 1024 * 1024;
  auto tree_oversized_no_layout = read(Fault::kMetricsError, 0);
  g_tree_pad_main = 0;
  CHECK(tree_oversized_no_layout.first.find("the page has more elements than Ardia reads at once") != std::string::npos);
  CHECK(tree_oversized_no_layout.second);
  auto tree_over_cap = read(Fault::kTreeError, 0, over_cap);
  CHECK(tree_over_cap.first.find(ardia::kCdpReplyOverCap) != std::string::npos);
  CHECK(tree_over_cap.second);
  auto tree_queue_pressure = read(Fault::kTreeError, 0, queue_pressure);
  CHECK(tree_queue_pressure.first.find("already waiting to be read") != std::string::npos);
  CHECK(!tree_queue_pressure.second);
  auto snapshot_over_cap = read(Fault::kSnapshotError, 0, over_cap);
  CHECK(snapshot_over_cap.first == "the page has more elements than Ardia reads at once");
  CHECK(snapshot_over_cap.second);
  auto snapshot_queue_pressure = read(Fault::kSnapshotError, 0, queue_pressure);
  CHECK(snapshot_queue_pressure.first != "the page has more elements than Ardia reads at once");
  CHECK(!snapshot_queue_pressure.second);
  ardia::g_refused_frame = &main_rfh;
  auto refused = read(Fault::kNone, 0);
  ardia::g_refused_frame = nullptr;
  CHECK(refused.first == "this page can't be read" && refused.second);

  probe.reset();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_cdp = nullptr;
}

void TestPageReaderStopsOnPermanentOversize() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  content::RenderFrameHost kid_rfh;
  kid_rfh.token = "F_K";
  kid_rfh.parent = &main_rfh;
  kid_rfh.cross_process = true;
  main_rfh.children.push_back(&kid_rfh);
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = &kid_rfh;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  std::map<std::string, std::string> children = {{"F_K", "S_K"}};
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
  const std::string over_cap =
      "the reply is 300000000" + std::string(ardia::kCdpReplyOverCap) + "; ask for less";
  const auto is = [](const ardia::SentCdp& step, const char* method, const char* key, const char* value) {
    const std::string* found = step.params.FindString(key);
    return step.done && step.method == method && (!key || (found && *found == value));
  };
  const auto answer = [&](std::vector<ardia::SentCdp>& pending, const auto& match, ardia::CdpResult result) {
    for (auto& step : pending) {
      if (match(step)) {
        std::move(step.done).Run(std::move(result));
        return;
      }
    }
    CHECK(false);
  };
  const auto main_snapshot = [&](const ardia::SentCdp& step) {
    return step.done && step.method == "DOMSnapshot.captureSnapshot" && step.session.empty();
  };
  const auto main_tree = [&](const ardia::SentCdp& step) {
    return is(step, "Accessibility.getFullAXTree", "frameId", "F_M");
  };
  {
    cdp_state.sent.clear();
    ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
    int completions = 0;
    std::string error;
    reader.Read([&](base::expected<ardia::PageModel, std::string> r) {
      ++completions;
      error = r.has_value() ? std::string() : r.error();
    });
    auto pending = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    content::NavigationHandle main_nav;
    main_nav.frame = &main_rfh;
    wc.NotifyDidFinishNavigation(&main_nav);
    answer(pending, main_snapshot, base::unexpected(over_cap));
    CHECK(completions == 1);
    CHECK(error == "the page navigated while Ardia read it");
    CHECK(!reader.failed_permanently());
  }
  enum class Order { kDomThenTreeLost, kTreeLostThenDom, kDomOverCapRestPending, kTreeOverCapRestPending };
  for (Order order : {Order::kDomThenTreeLost, Order::kTreeLostThenDom, Order::kDomOverCapRestPending, Order::kTreeOverCapRestPending}) {
    cdp_state.sent.clear();
    auto reader = std::make_unique<ardia::PageReader>(&wc, probe.get(), &children, 1.0);
    int completions = 0;
    std::string error;
    reader->Read([&](base::expected<ardia::PageModel, std::string> r) {
      ++completions;
      error = r.has_value() ? std::string() : r.error();
    });
    auto pending = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    switch (order) {
      case Order::kDomThenTreeLost:
        answer(pending, main_snapshot, MainDoc("F_M", ardia::kMaxRetainedDomNodes, false));
        answer(pending, main_tree, base::unexpected(std::string("No target with given id")));
        break;
      case Order::kTreeLostThenDom:
        answer(pending, main_tree, base::unexpected(std::string("No target with given id")));
        answer(pending, main_snapshot, MainDoc("F_M", ardia::kMaxRetainedDomNodes, false));
        break;
      case Order::kDomOverCapRestPending:
        answer(pending, main_snapshot, base::unexpected(over_cap));
        break;
      case Order::kTreeOverCapRestPending:
        answer(pending, main_tree, base::unexpected(over_cap));
        break;
    }
    CHECK(completions == 1);
    CHECK(reader->failed_permanently());
    if (order == Order::kTreeOverCapRestPending) {
      CHECK(error.find(ardia::kCdpReplyOverCap) != std::string::npos);
    } else {
      CHECK(error == "the page has more elements than Ardia reads at once");
    }
    CHECK(cdp_state.sent.empty());
    for (auto& step : pending) {
      if (step.done) std::move(step.done).Run(base::unexpected(std::string("late")));
    }
    CHECK(cdp_state.sent.empty());
    CHECK(completions == 1);
    reader.reset();
  }
  probe.reset();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_rfh_by_token_child = nullptr;
  ardia::g_cdp = nullptr;
}

void TestPageReaderOversizeStopsCleanly() {
  const std::string over_cap =
      "the reply is 300000000" + std::string(ardia::kCdpReplyOverCap) + "; ask for less";
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  content::RenderFrameHost kid_a;
  kid_a.token = "F_A";
  kid_a.parent = &main_rfh;
  kid_a.cross_process = true;
  content::RenderFrameHost kid_b;
  kid_b.token = "F_B";
  kid_b.parent = &main_rfh;
  kid_b.cross_process = true;
  main_rfh.children = {&kid_a, &kid_b};
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  std::map<std::string, std::string> children = {{"F_A", "S_A"}, {"F_B", "S_B"}};
  const auto main_snapshot = [](const ardia::SentCdp& step) {
    return step.done && step.method == "DOMSnapshot.captureSnapshot" && step.session.empty();
  };
  const auto large = [](const std::vector<ardia::SentCdp>& sent) {
    int n = 0;
    for (const auto& step : sent) {
      n += step.method == "DOMSnapshot.captureSnapshot" || step.method == "Accessibility.getFullAXTree";
    }
    return n;
  };

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
    std::string error;
    reader.Read([&](base::expected<ardia::PageModel, std::string> r) { error = r.has_value() ? "" : r.error(); });
    auto pending = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    CHECK(large(pending) == ardia::kMaxLargeReadsInFlight);
    for (auto& step : pending) {
      if (main_snapshot(step)) std::move(step.done).Run(base::unexpected(over_cap));
    }
    CHECK(error == "the page has more elements than Ardia reads at once");
    CHECK(reader.failed_permanently());
    CHECK(cdp_state.sent.empty());
    for (auto& step : pending) {
      if (step.done) std::move(step.done).Run(base::DictValue());
    }
    CHECK(cdp_state.sent.empty());
    probe.reset();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::FakeCdpState cdp_state;
    ardia::g_cdp = &cdp_state;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    ardia::PageReader reader(&wc, probe.get(), &children, 1.0);
    std::string error;
    reader.Read([&](base::expected<ardia::PageModel, std::string> r) { error = r.has_value() ? "" : r.error(); });
    auto pending = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    content::RenderFrameHost replacement;
    replacement.token = "F_NEW";
    wc.main_frame = &replacement;
    for (auto& step : pending) {
      if (main_snapshot(step)) std::move(step.done).Run(base::unexpected(over_cap));
    }
    wc.main_frame = &main_rfh;
    CHECK(error == "the page navigated while Ardia read it");
    CHECK(!reader.failed_permanently());
    probe.reset();
    ardia::g_cdp = nullptr;
  }

  {
    ardia::FakeCdpState cdp_state;
    cdp_state.sync_reply = true;
    cdp_state.responder = [&](const std::string& method, const base::DictValue&, const std::string& session) -> ardia::CdpResult {
      if (method == "DOMSnapshot.captureSnapshot" && session.empty()) {
        return base::unexpected(over_cap);
      }
      if (method == "Page.getLayoutMetrics") {
        return base::DictValue().Set("cssVisualViewport", base::DictValue().Set("clientWidth", 100.0).Set("clientHeight", 100.0).Set("pageX", 0.0).Set("pageY", 0.0));
      }
      return base::unexpected(std::string("gone"));
    };
    ardia::g_cdp = &cdp_state;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    auto reader = std::make_unique<ardia::PageReader>(&wc, probe.get(), &children, 1.0);
    std::string error;
    int completions = 0;
    reader->Read([&](base::expected<ardia::PageModel, std::string> r) {
      ++completions;
      error = r.has_value() ? "" : r.error();
      reader.reset();
    });
    CHECK(!reader);
    CHECK(completions == 1);
    CHECK(error == "the page has more elements than Ardia reads at once");
    probe.reset();
    ardia::g_cdp = nullptr;
  }
  ardia::g_rfh_by_token_main = nullptr;
}

void TestTabOpStopsOnPermanentOversize() {
  ardia::ReleaseAllPooledTabProbes();
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  const std::string over_cap =
      "the reply is 300000000" + std::string(ardia::kCdpReplyOverCap) + "; ask for less";
  for (int variant = 0; variant < 2; ++variant) {
    cdp_state.sent.clear();
    int completions = 0;
    std::string error;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue) { ++completions; };
    reply.on_err = [&](std::string e) { ++completions; error = e; };
    ardia::StartTabOp(&wc, args, std::move(reply));
    auto attach = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(attach.done).Run(base::DictValue());
    auto pending = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    int snapshots = 0;
    for (auto& step : pending) {
      if (step.method == "DOMSnapshot.captureSnapshot") {
        ++snapshots;
        if (variant == 0) {
          std::move(step.done).Run(base::unexpected(over_cap));
        } else {
          std::move(step.done).Run(MainDoc("F_M", ardia::kMaxRetainedDomNodes, false));
        }
      }
    }
    CHECK(snapshots == 1);
    CHECK(completions == 1);
    CHECK(error == "the page has more elements than Ardia reads at once");
    for (auto& step : pending) {
      if (step.done) std::move(step.done).Run(base::unexpected(std::string("No target with given id")));
    }
    base::OneShotTimer::AdvanceAndRun(base::Seconds(20));
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(completions == 1);
    CHECK(cdp_state.sent.empty());
    base::OneShotTimer::ClearAll();
  }
  ardia::ReleaseAllPooledTabProbes();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_cdp = nullptr;
}

void TestHitTesterFailsClosedWithoutScroll() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::WebContents wc;
  auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
  ardia::PageModel model;
  model.frames.resize(1);
  ardia::FrameHitTester tester;
  tester.Use(probe.get(), &model);
  const auto hit_with = [&](ardia::CdpResult metrics) {
    int hit = -99;
    tester.HitAt(gfx::PointF(10, 10), -1, [&](int item) { hit = item; });
    CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Page.getLayoutMetrics");
    auto call = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(call.done).Run(std::move(metrics));
    return hit;
  };
  CHECK(hit_with(base::unexpected(std::string("timed out"))) == ardia::kHitUnavailable);
  CHECK(cdp_state.sent.empty());
  CHECK(hit_with(base::DictValue()) == ardia::kHitUnavailable);
  CHECK(cdp_state.sent.empty());
  CHECK(hit_with(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0))) == ardia::kHitUnavailable);
  CHECK(cdp_state.sent.empty());
  CHECK(hit_with(base::DictValue().Set("cssVisualViewport", base::DictValue().Set("pageX", 0.0).Set("pageY", 300.0))) == -99);
  CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "DOM.getNodeForLocation");
  CHECK(cdp_state.sent[0].params.FindInt("y").value() == 310);
  cdp_state.sent.clear();
  tester.Use(nullptr, nullptr);
  probe.reset();
  ardia::g_cdp = nullptr;
}

void TestHitProbeRefusesOversizedReplies() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;
  std::vector<std::pair<content::DevToolsAgentHostClient*, int>> queue;
  host.on_message = [&](content::DevToolsAgentHostClient* client, std::string_view raw) {
    auto parsed = base::JSONReader::ReadDict(raw);
    CHECK(parsed.has_value());
    queue.push_back({client, parsed->FindInt("id").value_or(0)});
  };
  std::optional<base::expected<base::DictValue, std::string>> outcome;
  auto cancel = ardia::StartHitProbe(
      &wc, 10.0, 20.0, std::nullopt,
      base::BindOnce([&](base::expected<base::DictValue, std::string> res) { outcome = std::move(res); }));
  CHECK(!queue.empty());
  const std::string huge = "{\"id\":" + std::to_string(queue[0].second) +
                           ",\"result\":{\"pad\":\"" + std::string(5 * 1024 * 1024, 'p') + "\"}}";
  queue[0].first->DispatchProtocolMessage(&host, base::as_byte_span(huge));
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  CHECK(outcome.has_value() && !outcome->has_value());
  CHECK(outcome->error().find("too big") != std::string::npos);
  base::OneShotTimer::ClearAll();
  content::DevToolsAgentHost::g_instance = nullptr;
}

void TestHitProbeFailsClosedWithoutScroll() {
  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  content::DevToolsAgentHost host;
  host.contents = &wc;
  content::DevToolsAgentHost::g_instance = &host;
  struct Message {
    content::DevToolsAgentHostClient* client;
    int id;
    std::string method;
  };
  std::vector<Message> queue;
  host.on_message = [&](content::DevToolsAgentHostClient* client, std::string_view raw) {
    auto parsed = base::JSONReader::ReadDict(raw);
    CHECK(parsed.has_value());
    const std::string* method = parsed->FindString("method");
    queue.push_back({client, parsed->FindInt("id").value_or(0), method ? *method : ""});
  };
  for (int variant = 0; variant < 2; ++variant) {
    queue.clear();
    std::optional<base::expected<base::DictValue, std::string>> outcome;
    auto cancel = ardia::StartHitProbe(
        &wc, 10.0, 20.0, std::nullopt,
        base::BindOnce([&](base::expected<base::DictValue, std::string> res) { outcome = std::move(res); }));
    for (int guard = 0; guard < 20 && !queue.empty() && !outcome; ++guard) {
      Message message = queue.front();
      queue.erase(queue.begin());
      base::DictValue viewport;
      if (variant == 1) viewport.Set("pageX", 0.0);
      base::DictValue result = message.method == "Page.getLayoutMetrics"
                                   ? base::DictValue().Set("cssVisualViewport", std::move(viewport))
                                   : base::DictValue();
      auto json = base::WriteJson(base::DictValue().Set("id", message.id).Set("result", std::move(result)));
      message.client->DispatchProtocolMessage(&host, base::as_byte_span(*json));
      base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    }
    CHECK(outcome.has_value() && !outcome->has_value());
    CHECK(outcome->error() == "ardia: the page's scroll position couldn't be read");
    base::OneShotTimer::ClearAll();
  }
  content::DevToolsAgentHost::g_instance = nullptr;
}

void TestLostTargetEventsInvalidateWarmProbes() {
  {
    ardia::TabProbeTargets targets;
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Network.requestWillBeSent", base::DictValue(), true));
    CHECK(!targets.incomplete);
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.detachedFromTarget", base::DictValue(), true));
    CHECK(targets.incomplete);
  }
  {
    ardia::TabProbeTargets targets;
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.detachedFromTarget", base::DictValue(), false));
    CHECK(targets.incomplete);
  }
  {
    ardia::TabProbeTargets targets;
    CHECK(!ardia::HandleTabTargetEvent(nullptr, targets, "", "Target.detachedFromTarget", base::DictValue().Set("sessionId", ""), false));
    CHECK(targets.incomplete);
  }
  {
    ardia::FakeCdpState async_state;
    ardia::g_cdp = &async_state;
    content::WebContents wc;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    ardia::TabProbeTargets targets;
    CHECK(!ardia::HandleTabTargetEvent(probe.get(), targets, "", "Target.attachedToTarget", IframeAttached("", "T_EMPTY"), false));
    CHECK(targets.incomplete && targets.children.empty() && async_state.sent.empty());
    ardia::TabProbeTargets live;
    for (int i = 0; i < 40; ++i) {
      const std::string session = "S_LATE" + std::to_string(i);
      CHECK(ardia::HandleTabTargetEvent(probe.get(), live, "", "Target.attachedToTarget", IframeAttached(session.c_str(), ("T_LATE" + std::to_string(i)).c_str()), false));
      auto setup = std::move(async_state.sent.back());
      async_state.sent.clear();
      CHECK(ardia::HandleTabTargetEvent(probe.get(), live, "", "Target.detachedFromTarget", base::DictValue().Set("sessionId", session), false));
      std::move(setup.done).Run(base::unexpected(std::string("late failure")));
    }
    CHECK(live.setup && live.setup->failed.empty() && live.setup->pending.empty());
    CHECK(!ardia::TabProbeSetupFailed(live) && !live.incomplete);
    probe.reset();
    ardia::g_cdp = nullptr;
  }
  for (int outcome = 0; outcome < 3; ++outcome) {
    ardia::ReleaseAllPooledTabProbes();
    ardia::FakeCdpState async_state;
    ardia::g_cdp = &async_state;
    content::WebContents wc;
    auto probe = ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr);
    ardia::TabProbeTargets targets;
    CHECK(ardia::HandleTabTargetEvent(probe.get(), targets, "", "Target.attachedToTarget", IframeAttached("S_SET", "T_SET"), false));
    CHECK(async_state.sent.size() == 1 && async_state.sent[0].session == "S_SET");
    CHECK(ardia::TabProbeSetupPending(targets) && !ardia::TabProbeSetupFailed(targets));
    auto setup = std::move(async_state.sent[0]);
    async_state.sent.clear();
    if (outcome == 2) {
      CHECK(ardia::HandleTabTargetEvent(probe.get(), targets, "", "Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_SET"), false));
    }
    ardia::PutPooledTabProbe(&wc, std::move(probe), std::move(targets));
    auto disables = std::move(async_state.sent);
    async_state.sent.clear();
    for (auto& disable : disables) std::move(disable.done).Run(base::DictValue());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    const int detaches = ardia::g_cdp_detach_count;
    if (outcome != 2) {
      CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
      CHECK(ardia::g_cdp_detach_count == detaches);
    }
    if (outcome == 1) {
      std::move(setup.done).Run(base::DictValue());
      CHECK(ardia::TakePooledTabProbe(&wc).probe != nullptr);
    } else {
      std::move(setup.done).Run(base::unexpected(std::string("setAutoAttach failed")));
      ardia::LeasedProbe leased = ardia::TakePooledTabProbe(&wc);
      CHECK((leased.probe != nullptr) == (outcome == 2));
      CHECK(ardia::g_cdp_detach_count == detaches + (outcome == 2 ? 0 : 1));
    }
    base::OneShotTimer::ClearAll();
  }
  ardia::FakeCdpState cdp_state;
  cdp_state.sync_reply = true;
  cdp_state.responder = [](const std::string&, const base::DictValue&, const std::string&) -> ardia::CdpResult {
    return base::DictValue();
  };
  ardia::g_cdp = &cdp_state;
  {
    ardia::ReleaseAllPooledTabProbes();
    content::WebContents wc;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), {});
    const int detaches = ardia::g_cdp_detach_count;
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue(), "", 300 * 1024 * 1024, true);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
  }
  {
    ardia::ReleaseAllPooledTabProbes();
    content::WebContents wc;
    ardia::PutPooledTabProbe(&wc, ardia::CdpSession::Attach(&wc, ardia::CdpAccess{}, nullptr), {});
    const int detaches = ardia::g_cdp_detach_count;
    cdp_state.dropped = 1;
    ardia::g_last_cdp->DispatchProtocolMessage(nullptr, {});
    cdp_state.event_sink.Run("Page.frameNavigated", base::DictValue(), "", 10, false);
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    CHECK(ardia::g_cdp_detach_count == detaches + 1);
    CHECK(ardia::TakePooledTabProbe(&wc).probe == nullptr);
  }
  base::OneShotTimer::ClearAll();
  ardia::g_cdp = nullptr;
}

void TestSnapshotRetakesWhenAModelFrameChanges() {
  ardia::ReleaseAllPooledTabProbes();
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_M";
  content::RenderFrameHost child_rfh;
  child_rfh.token = "F_C";
  child_rfh.parent = &main_rfh;
  main_rfh.children.push_back(&child_rfh);
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = &child_rfh;
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  ardia::g_occlusion_candidates = {1};
  content::NavigationHandle child_nav;
  child_nav.primary_main = false;
  child_nav.frame = &child_rfh;

  const auto run = [&](int changes, bool detach, bool during_first_read = false,
                       bool fail_hits = false, size_t main_extra_ids = 0) {
    cdp_state.sent.clear();
    std::optional<base::expected<base::DictValue, std::string>> outcome;
    ardia::TabOpArgs args;
    args.kind = ardia::TabOpKind::kSnapshot;
    args.occlusion = true;
    ardia::Reply reply;
    reply.on_ok = [&](base::DictValue out) { outcome = std::move(out); };
    reply.on_err = [&](std::string e) { outcome = base::unexpected(e); };
    ardia::StartTabOp(&wc, args, std::move(reply));
    CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Target.setAutoAttach");
    auto attach = std::move(cdp_state.sent[0]);
    cdp_state.sent.clear();
    std::move(attach.done).Run(base::DictValue());
    if (during_first_read) {
      wc.NotifyDidFinishNavigation(&child_nav);
    }
    int reads = 0;
    for (int round = 0; round < 40 && !outcome; ++round) {
      bool hit_pending = false;
      for (const auto& s : cdp_state.sent) {
        reads += s.method == "DOMSnapshot.captureSnapshot";
        hit_pending = hit_pending || s.method == "DOM.getNodeForLocation";
      }
      if (hit_pending && changes > 0) {
        --changes;
        if (detach) {
          main_rfh.children.clear();
          ardia::g_rfh_by_token_child = nullptr;
        } else {
          wc.NotifyDidFinishNavigation(&child_nav);
        }
      }
      if (hit_pending) {
        auto hits = std::move(cdp_state.sent);
        cdp_state.sent.clear();
        for (auto& h : hits) {
          if (h.method == "DOM.getNodeForLocation" && fail_hits) {
            std::move(h.done).Run(base::unexpected(std::string("No node found")));
          } else if (h.method == "DOM.getNodeForLocation") {
            std::move(h.done).Run(base::DictValue().Set("backendNodeId", 11).Set("frameId", "F_M"));
          }
        }
      } else if (!cdp_state.sent.empty()) {
        AnswerReads(cdp_state, main_extra_ids, 0, 0.0);
      } else {
        base::OneShotTimer::AdvanceAndRun(base::Milliseconds(120));
      }
    }
    CHECK(outcome.has_value());
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
    main_rfh.children = {&child_rfh};
    ardia::g_rfh_by_token_child = &child_rfh;
    return std::make_pair(std::move(*outcome), reads);
  };

  auto steady = run(0, false);
  CHECK(steady.first.has_value() && steady.second == 1);
  CHECK(!steady.first->FindBool("unavailable").value_or(true));
  auto blind = run(0, false, false, true);
  CHECK(blind.first.has_value() && blind.second == 1);
  CHECK(blind.first->FindBool("unavailable").value_or(false));
  CHECK(blind.first->FindInt("occluded") == 0);
  auto oversized = run(0, false, false, false, ardia::kMaxRetainedDomNodes);
  CHECK(!oversized.first.has_value() && oversized.second == 1);
  CHECK(oversized.first.error() == "the page has more elements than Ardia reads at once");
  g_fail_metrics = 1;
  auto recovered = run(0, false);
  CHECK(g_fail_metrics == 0);
  CHECK(recovered.first.has_value() && recovered.second == 2);
  g_fail_metrics = 100;
  auto exhausted = run(0, false);
  g_fail_metrics = 0;
  CHECK(!exhausted.first.has_value() && exhausted.second == 6);
  CHECK(exhausted.first.error() == "the page's viewport couldn't be read");
  g_fail_metrics = 100;
  auto oversized_no_layout = run(0, false, false, false, ardia::kMaxRetainedDomNodes);
  g_fail_metrics = 0;
  CHECK(!oversized_no_layout.first.has_value() && oversized_no_layout.second == 1);
  CHECK(oversized_no_layout.first.error() == "the page has more elements than Ardia reads at once");
  auto navigated = run(1, false);
  CHECK(navigated.first.has_value() && navigated.second == 2);
  auto detached = run(1, true);
  CHECK(detached.first.has_value() && detached.second == 2);
  auto first_read = run(0, false, true);
  CHECK(first_read.first.has_value() && first_read.second == 2);
  auto churning = run(100, false);
  CHECK(!churning.first.has_value());
  CHECK(churning.first.error() == "the page's frames kept changing while Ardia read them");
  CHECK(churning.second == 4);

  ardia::ReleaseAllPooledTabProbes();
  ardia::g_occlusion_candidates.clear();
  ardia::g_rfh_by_token_main = nullptr;
  ardia::g_rfh_by_token_child = nullptr;
  ardia::g_cdp = nullptr;
}

void TestSettleTrackingFailsClosed() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F_SETTLE2";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  ardia::StubTab() = &wc;
  struct Started {
    std::optional<base::DictValue> out;
    ardia::SentCdp attach;
    ardia::SentCdp network;
  };
  const auto start = [&](int quiet_ms, Started& started, bool frame = false) {
    base::TimeTicks::MockNow() = base::TimeTicks();
    cdp_state.sent.clear();
    ardia::ArgsCall call;
    call.args_.Set("tab", 1).Set("quietMs", quiet_ms).Set("idle", false).Set("frame", frame);
    call.reply_.on_ok = [&started](base::DictValue o) { started.out = std::move(o); };
    call.reply_.on_err = [](std::string) { CHECK(false); };
    ac_cli_wait_settled(call);
    CHECK(cdp_state.sent.size() == 2);
    started.attach = std::move(cdp_state.sent[0]);
    started.network = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
  };
  const auto tracked = [](const Started& started) {
    CHECK(started.out.has_value() && started.out->FindBool("settled").value_or(false));
    return started.out->FindDict("network")->FindBool("tracked").value_or(false);
  };
  const auto finish = [&]() {
    base::SequencedTaskRunner::GetCurrentDefault()->Drain();
    base::OneShotTimer::ClearAll();
  };

  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::unexpected(std::string("auto-attach refused")));
    std::move(s.network.done).Run(base::DictValue());
    CHECK(!tracked(s));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_KID", "T_KID"), "", 10, false);
    CHECK(cdp_state.sent.size() == 2 && cdp_state.sent[1].method == "Network.enable");
    auto kid_attach = std::move(cdp_state.sent[0]);
    auto kid_network = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    std::move(kid_attach.done).Run(base::DictValue());
    std::move(kid_network.done).Run(base::unexpected(std::string("Network.enable failed")));
    std::move(s.network.done).Run(base::DictValue());
    CHECK(!tracked(s));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_GONE", "T_GONE"), "", 10, false);
    auto kid_network = std::move(cdp_state.sent[1]);
    cdp_state.sent.clear();
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_GONE"), "", 10, false);
    std::move(kid_network.done).Run(base::unexpected(std::string("No session with given id")));
    std::move(s.network.done).Run(base::DictValue());
    CHECK(tracked(s));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    std::move(s.network.done).Run(base::DictValue());
    CHECK(tracked(s));
    finish();
    Started cut;
    start(100, cut);
    std::move(cut.attach.done).Run(base::DictValue());
    std::move(cut.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue(), "", 300 * 1024 * 1024, true);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(60));
    CHECK(!cut.out.has_value());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(200));
    CHECK(!tracked(cut));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_SLOW", "T_SLOW"), "", 10, false);
    CHECK(cdp_state.sent.size() == 2);
    auto slow = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    std::move(s.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(500));
    CHECK(!s.out.has_value());
    for (auto& step : slow) std::move(step.done).Run(base::DictValue());
    CHECK(tracked(s));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_STUCK", "T_STUCK"), "", 10, false);
    auto stuck = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    std::move(s.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Seconds(10));
    CHECK(s.out.has_value() && !s.out->FindBool("settled").value_or(true));
    CHECK(!s.out->FindDict("network")->FindBool("tracked").value_or(true));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_BRIEF", "T_BRIEF"), "", 10, false);
    auto brief = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    std::move(s.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
    CHECK(!s.out.has_value());
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_BRIEF"), "", 10, false);
    CHECK(tracked(s));
    CHECK(s.out->FindDouble("waitedMs").value_or(-1) == 50.0);
    for (auto& step : brief) std::move(step.done).Run(base::unexpected(std::string("No session with given id")));
    finish();
  }
  {
    Started s;
    start(0, s);
    base::OneShotTimer::AdvanceAndRun(base::Seconds(10));
    CHECK(s.out.has_value() && !s.out->FindBool("settled").value_or(true));
    CHECK(!s.out->FindDict("network")->FindBool("tracked").value_or(true));
    finish();
  }
  {
    Started s;
    start(0, s);
    std::move(s.attach.done).Run(base::DictValue());
    std::move(s.network.done).Run(base::DictValue());
    finish();
    Started root;
    start(0, root);
    std::move(root.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "r_root"), "", 10, false);
    std::move(root.network.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", ""), "", 10, false);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(100));
    CHECK(!root.out.has_value());
    cdp_state.event_sink.Run("Network.loadingFinished", base::DictValue().Set("requestId", "r_root"), "", 10, false);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(16));
    CHECK(!tracked(root));
    finish();
  }
  {
    Started s;
    start(100, s, true);
    std::move(s.attach.done).Run(base::DictValue());
    std::move(s.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(100));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto first_frame = std::move(main_rfh.visual_callbacks);
    main_rfh.visual_callbacks.clear();
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_MIDFRAME", "T_MIDFRAME"), "", 10, false);
    auto midframe = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    CHECK(midframe.size() == 2);
    for (auto& step : midframe) std::move(step.done).Run(base::DictValue());
    for (auto& callback : first_frame) std::move(callback).Run(true);
    CHECK(!s.out.has_value());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(99));
    CHECK(!s.out.has_value());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(1));
    CHECK(main_rfh.visual_callbacks.size() == 1);
    auto second_frame = std::move(main_rfh.visual_callbacks);
    main_rfh.visual_callbacks.clear();
    for (auto& callback : second_frame) std::move(callback).Run(true);
    CHECK(tracked(s));
    CHECK(s.out->FindDouble("waitedMs").value_or(-1) == 200.0);
    CHECK(s.out->FindInt("loops").value_or(-1) == 1);
    finish();
  }
  {
    Started s;
    start(250, s);
    std::move(s.attach.done).Run(base::DictValue());
    cdp_state.event_sink.Run("Target.attachedToTarget", IframeAttached("S_LATE", "T_LATE"), "", 10, false);
    auto late_setup = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    for (auto& step : late_setup) std::move(step.done).Run(base::DictValue());
    std::move(s.network.done).Run(base::DictValue());
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(100));
    cdp_state.event_sink.Run("Target.detachedFromTarget", base::DictValue().Set("sessionId", "S_LATE"), "", 10, false);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(100));
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue().Set("requestId", "r_late"), "S_LATE", 10, false);
    cdp_state.event_sink.Run("Network.loadingFinished", base::DictValue().Set("requestId", "r_late"), "S_LATE", 10, false);
    cdp_state.event_sink.Run("Network.requestWillBeSent", base::DictValue(), "S_LATE", 300 * 1024 * 1024, true);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
    CHECK(s.out.has_value());
    CHECK(s.out->FindDouble("waitedMs").value_or(-1) == 250.0);
    CHECK(s.out->FindDict("network")->FindInt("seen").value_or(-1) == 0);
    CHECK(tracked(s));
    finish();
  }
  {
    bool armed_notified = false;
    base::OnceCallback<void(base::TimeDelta)> release;
    ardia::SettleArgs armed_args;
    armed_args.timeout = base::Milliseconds(2000);
    armed_args.quiet = base::Milliseconds(200);
    armed_args.long_request = base::Milliseconds(5000);
    armed_args.max_inflight = 0;
    armed_args.idle = false;
    armed_args.frame = false;
    armed_args.on_armed = base::BindOnce([](bool* f) { *f = true; }, &armed_notified);
    armed_args.release_out = &release;
    std::optional<base::DictValue> armed_out;
    auto cancel = ardia::StartSettleOpCallback(
        &wc, std::move(armed_args),
        base::BindOnce([](std::optional<base::DictValue>* out,
                          base::expected<base::DictValue, std::string> res) {
          CHECK(res.has_value());
          *out = std::move(*res);
        }, &armed_out));
    CHECK(static_cast<bool>(release));
    CHECK(!armed_notified);
    cdp_state.event_sink.Run("Target.attachedToTarget",
                             IframeAttached("S_ARM", "T_ARM"), "", 10, false);
    auto steps = std::move(cdp_state.sent);
    cdp_state.sent.clear();
    for (auto& step : steps) std::move(step.done).Run(base::DictValue());
    CHECK(armed_notified);
    cdp_state.event_sink.Run("Network.requestWillBeSent",
                             base::DictValue().Set("requestId", "r_arm"), "S_ARM", 10, false);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(1000));
    CHECK(!armed_out.has_value());
    std::move(release).Run(base::Milliseconds(2000));
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(300));
    CHECK(!armed_out.has_value());
    cdp_state.event_sink.Run("Network.loadingFinished",
                             base::DictValue().Set("requestId", "r_arm"), "S_ARM", 10, false);
    base::OneShotTimer::AdvanceAndRun(base::Milliseconds(200));
    CHECK(armed_out.has_value());
    CHECK(armed_out->FindBool("settled").value_or(false));
    CHECK(armed_out->FindDict("network")->FindInt("seen").value_or(-1) == 1);
    CHECK(armed_out->FindDouble("waitedMs").value_or(-1.0) == 500.0);
    std::ignore = cancel.Release();
    finish();
  }
  ardia::StubTab() = nullptr;
  ardia::g_cdp = nullptr;
}

void TestGeometryOnlyRefRefreshBypassesModalAndMaxRefs() {
  ardia::FakeCdpState cdp_state;
  ardia::g_cdp = &cdp_state;
  content::RenderFrameHost main_rfh;
  main_rfh.token = "F1";
  ardia::g_rfh_by_token_main = &main_rfh;
  ardia::g_rfh_by_token_child = nullptr;
  content::WebContents wc;
  wc.main_frame = &main_rfh;

  const int saved_resolve = ardia::g_resolve_item;
  ardia::g_resolve_item = 3;
  ardia::g_simulate_rebind = true;
  ardia::g_rebound_e1 = false;
  ardia::g_e2_deleted = false;
  ardia::g_last_mark_ref.clear();

  ardia::TabOpArgs args;
  args.kind = ardia::TabOpKind::kSnapshot;
  args.geometry_only = true;
  args.ref = "e1";
  args.max_refs = 1;
  args.occlusion = false;

  std::optional<base::DictValue> out;
  auto cancel = ardia::StartTabOpCallback(
      &wc, std::move(args),
      base::BindOnce([](std::optional<base::DictValue>* dst,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *dst = std::move(*res);
      }, &out));

  CHECK(cdp_state.sent.size() == 1 && cdp_state.sent[0].method == "Target.setAutoAttach");
  auto attach = std::move(cdp_state.sent[0]);
  cdp_state.sent.clear();
  std::move(attach.done).Run(base::DictValue());

  auto burst = std::move(cdp_state.sent);
  cdp_state.sent.clear();
  for (auto& s : burst) {
    if (s.method == "Page.getLayoutMetrics") {
      std::move(s.done).Run(base::DictValue().Set(
          "cssVisualViewport",
          base::DictValue().Set("clientWidth", 1000.0).Set("clientHeight", 700.0).Set("pageX", 0.0).Set("pageY", 0.0)));
    } else if (s.method == "DOMSnapshot.captureSnapshot") {
      base::ListValue strings;
      strings.Append("F1").Append("https://example.com/").Append("#document").Append("DIALOG").Append("BUTTON");
      base::DictValue nodes;
      nodes.Set("backendNodeId", base::ListValue().Append(1).Append(11).Append(12).Append(13));
      nodes.Set("nodeName", base::ListValue().Append(2).Append(3).Append(4).Append(4));
      nodes.Set("attributes", base::ListValue().Append(base::ListValue()).Append(base::ListValue()).Append(base::ListValue()).Append(base::ListValue()));
      base::DictValue layout;
      layout.Set("nodeIndex", base::ListValue().Append(0).Append(1).Append(2).Append(3));
      layout.Set("bounds", base::ListValue()
                               .Append(base::ListValue().Append(0).Append(0).Append(1000).Append(700))
                               .Append(base::ListValue().Append(200).Append(100).Append(400).Append(300))
                               .Append(base::ListValue().Append(240).Append(140).Append(80).Append(30))
                               .Append(base::ListValue().Append(25).Append(50).Append(90).Append(35)));
      base::DictValue doc;
      doc.Set("frameId", 0).Set("documentURL", 1).Set("scrollOffsetX", 0.0).Set("scrollOffsetY", 0.0).Set("nodes", std::move(nodes)).Set("layout", std::move(layout));
      std::move(s.done).Run(base::DictValue().Set("strings", std::move(strings)).Set("documents", base::ListValue().Append(std::move(doc))));
    } else if (s.method == "Accessibility.getFullAXTree") {
      base::ListValue rprops;
      rprops.Append(MakeAxProp("url", base::Value("https://example.com/")));
      base::ListValue dprops;
      dprops.Append(MakeAxProp("modal", base::Value(true)));
      base::ListValue nodes;
      nodes.Append(MakeAxNode(1, -1, 1, "RootWebArea", "Root", std::move(rprops), base::ListValue().Append("2").Append("4")));
      nodes.Append(MakeAxNode(2, 1, 11, "dialog", "Modal", std::move(dprops), base::ListValue().Append("3")));
      nodes.Append(MakeAxNode(3, 2, 12, "button", "ModalBtn", base::ListValue(), base::ListValue()));
      nodes.Append(MakeAxNode(4, 1, 13, "button", "BgBtn", base::ListValue(), base::ListValue()));
      std::move(s.done).Run(base::DictValue().Set("nodes", std::move(nodes)));
    }
  }
  CHECK(out.has_value());
  CHECK(!out->FindBool("refOffscreen").value_or(true));
  const base::DictValue* box = out->FindDict("refBox");
  CHECK(box != nullptr);
  CHECK(box->FindDouble("x").value_or(-1.0) == 25.0);
  CHECK(box->FindDouble("y").value_or(-1.0) == 50.0);
  CHECK(box->FindDouble("width").value_or(-1.0) == 90.0);
  CHECK(box->FindDouble("height").value_or(-1.0) == 35.0);
  CHECK(ardia::g_rebound_e1);
  CHECK(ardia::g_last_mark_ref == "e1");
  const std::string* recorded_ref = out->FindString("recordedMarkRef");
  CHECK(recorded_ref && *recorded_ref == "e1");
  std::ignore = cancel.Release();
  ardia::g_simulate_rebind = false;
  ardia::g_rebound_e1 = false;
  ardia::g_e2_deleted = false;
  ardia::g_resolve_item = saved_resolve;
  ardia::g_cdp = nullptr;
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
}

}

int main() {
  TestPageModelAndBlocker();
  TestPageReaderParallelAndHitTester();
  TestParallelOcclusionBurst();
  TestSettleEventDriven();
  TestHitProbeParallelAncestors();
  TestTabOpQuickRecheckAndWarmProbePool();
  TestEventDrivenSessionWakeupAndSettleWorldCache();
  TestProbePoolDropsAfterFailedDisable();
  TestProbePoolPrunesNestedSessionsAndCapsWarmProbes();
  TestWarmProbesAttachOnlyIframes();
  TestWarmProbesDropOnPolicyRevocationAndTeardown();
  TestPageReaderBoundsLargeReads();
  TestSettleRequestsFollowChildSessions();
  TestPageReaderCapsRetainedNodes();
  TestHitTesterFailsClosedWithoutScroll();
  TestPageReaderRetriesTransientFailures();
  TestPageReaderStopsOnPermanentOversize();
  TestTabOpStopsOnPermanentOversize();
  TestPageReaderOversizeStopsCleanly();
  TestHitProbeRefusesOversizedReplies();
  TestLostTargetEventsInvalidateWarmProbes();
  TestHitProbeFailsClosedWithoutScroll();
  TestSnapshotRetakesWhenAModelFrameChanges();
  TestSettleTrackingFailsClosed();
  TestGeometryOnlyRefRefreshBypassesModalAndMaxRefs();
  std::printf("cli fastpaths scenarios passed\n");
  return 0;
}
