#include "ardia/win/page_links.h"

#include <string>
#include <string_view>
#include <utility>

#include "ardia/core/ac_launch_switches.h"
#include "ardia/win/main.h"
#include "ardia/win/page_links_internal.h"
#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_provider.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"

namespace ardia_win {

using namespace links;

namespace {

constexpr size_t kReportsKeptForTest = 8;

mojo::AssociatedRemote<mojom::PageLinksAgent> AgentFor(
    content::RenderFrameHost* frame) {
  mojo::AssociatedRemote<mojom::PageLinksAgent> agent;
  if (ScriptableDocument(frame)) frame->GetRemoteAssociatedInterfaces()->GetInterface(&agent);
  return agent;
}

}

void PageLinks::RegisterHostBinder(content::RenderFrameHost& frame,
                                   blink::AssociatedInterfaceRegistry& registry) {
  registry.AddInterface<mojom::PageLinksHost>(
      base::BindRepeating(&PageLinks::BindWinPageHost, &frame));
}

void PageLinks::BindWinPageHost(
    content::RenderFrameHost* frame,
    mojo::PendingAssociatedReceiver<mojom::PageLinksHost> receiver) {
  content::WebContents* contents = content::WebContents::FromRenderFrameHost(frame);
  content::RenderFrameHost* main =
      contents ? contents->GetPrimaryMainFrame() : nullptr;
  if (!main || frame->GetProcess() != main->GetProcess()) {
    return;
  }
  if (PageLinks* links = FromWebContents(contents)) {
    links->receivers_->Bind(frame, std::move(receiver));
  }
}

void PageLinks::Ready(bool need_config) {
  content::RenderFrameHost* frame = &receivers_->CurrentTargetFrame();
  if (!ScriptableDocument(frame)) return;
  frames_.insert(frame->GetGlobalId());
  if (awaiting_reattach_) {
    awaiting_reattach_ = false;
    Note("links attached");
  }
  if (!ConfigCurrent()) {
    PushConfig();
  } else if (need_config) {
    if (auto agent = AgentFor(frame)) agent->Configure(ConfigJson());
  }
}

void PageLinks::Send(const std::string& payload) {
  Heard(&receivers_->CurrentTargetFrame(), payload);
}

bool PageLinks::ConfigCurrent() {
  return last_pushed_config_ == ConfigGeneration() && last_pushed_key_ == PageKey();
}

std::string PageLinks::SnapshotConfig() {
  last_pushed_config_ = ConfigGeneration();
  last_pushed_key_ = PageKey();
  return ConfigJson();
}

void PageLinks::PushConfig() {
  const std::string json = SnapshotConfig();
  GetWebContents().ForEachRenderFrameHost([&json](content::RenderFrameHost* frame) {
    if (auto agent = AgentFor(frame)) agent->Configure(json);
  });
}

void PageLinks::SyncAllFrames(bool rebind) {
  const std::string json = SnapshotConfig();
  GetWebContents().ForEachRenderFrameHost([&json, rebind](content::RenderFrameHost* frame) {
    if (auto agent = AgentFor(frame)) agent->Sync(json, rebind);
  });
}

void PageLinks::FrameCommitted(content::RenderFrameHost* frame, bool restored) {
  if (restored) {
    SyncAllFrames(true);
  } else if (frame && !ScriptableDocument(frame)) {
    frames_.erase(frame->GetGlobalId());
  } else if (frame && !ConfigCurrent()) {
    PushConfig();
  }
}

void PageLinks::RenderFrameDeleted(content::RenderFrameHost* frame) {
  frames_.erase(frame->GetGlobalId());
}

void PageLinks::PrimaryMainFrameRenderProcessGone(
    base::TerminationStatus status) {
  frames_.clear();
}

int PageLinks::ScriptFrames() const {
  int count = 0;
  for (const content::GlobalRenderFrameHostId& id : frames_) {
    if (ScriptableDocument(content::RenderFrameHost::FromID(id))) {
      ++count;
    }
  }
  return count;
}

void PageLinks::RenderFrameHostStateChanged(
    content::RenderFrameHost* frame,
    content::RenderFrameHost::LifecycleState old_state,
    content::RenderFrameHost::LifecycleState new_state) {
  if (new_state != content::RenderFrameHost::LifecycleState::kActive)
    frames_.erase(frame->GetGlobalId());
}

void PageLinks::Refuse(content::GlobalRenderFrameHostId frame_id,
                       base::DictValue refusal) {
  content::RenderFrameHost* frame = content::RenderFrameHost::FromID(frame_id);
  if (!frame || content::WebContents::FromRenderFrameHost(frame) != &GetWebContents()) {
    return;
  }
  if (auto agent = AgentFor(frame)) {
    agent->Refuse(base::WriteJson(refusal).value_or("null"));
  }
}

void PageLinks::ResampleThemeNow() {
  theme_resample_pending_ = false;
  if (auto agent = AgentFor(GetWebContents().GetPrimaryMainFrame())) {
    agent->ResampleTheme();
  }
}

void PageLinks::ReattachForTest() {
  Note("links session closed");
  frames_.clear();
  receivers_.reset();
  receivers_ = std::make_unique<
      content::RenderFrameHostReceiverSet<mojom::PageLinksHost>>(
      &GetWebContents(), this);
  awaiting_reattach_ = true;
  SyncAllFrames(true);
}

void PageLinks::Note(std::string_view what) {
  if (ardiacore::TestInstance()) NoteForTest(std::string(what) + " " + PageKey());
}

void PageLinks::NoteReportForTest(const std::string& kind,
                                  const std::string& url,
                                  const std::string& outcome) {
  if (!ardiacore::TestInstance()) {
    return;
  }
  base::DictValue report;
  report.Set("kind", kind);
  report.Set("url", url);
  report.Set("outcome", outcome);
  report.Set("seq", ++report_seq_);
  reports_for_test_.push_back(std::move(report));
  if (reports_for_test_.size() > kReportsKeptForTest) {
    reports_for_test_.erase(reports_for_test_.begin());
  }
}

base::ListValue PageLinks::ReportsForTest() const {
  base::ListValue reports;
  for (const base::DictValue& report : reports_for_test_) {
    reports.Append(report.Clone());
  }
  return reports;
}

}
