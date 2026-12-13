// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_act.h"

#include <algorithm>
#include <optional>
#include <string>
#include <string_view>
#include <tuple>
#include <utility>

#include "base/functional/bind.h"
#include "base/json/json_writer.h"
#include "base/strings/utf_string_conversions.h"
#include "build/build_config.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"

namespace ardia {
namespace {

constexpr base::TimeDelta kActOverhead = base::Seconds(8);
constexpr base::TimeDelta kActMaxBudget = base::Seconds(65);

int MouseButtonMask(std::string_view button) {
  if (button == "right") return 2;
  if (button == "middle") return 4;
  return 1;
}

base::DictValue MouseEventParams(std::string_view type,
                                 const gfx::PointF& point,
                                 int modifiers,
                                 std::optional<std::string_view> button,
                                 std::optional<int> click_count,
                                 std::optional<int> buttons) {
  base::DictValue params;
  params.Set("type", std::string(type));
  params.Set("x", static_cast<double>(point.x()));
  params.Set("y", static_cast<double>(point.y()));
  params.Set("modifiers", modifiers);
  if (button) params.Set("button", std::string(*button));
  if (click_count) params.Set("clickCount", *click_count);
  if (buttons) params.Set("buttons", *buttons);
  return params;
}

base::DictValue EmptyDelta(const char* kind) {
  base::DictValue out;
  out.Set("entries", base::ListValue());
  out.Set("generation", 0.0);
  out.Set("reset", false);
  out.Set("next", 0.0);
  out.Set("last", 0.0);
  out.Set("dropped", 0.0);
  out.Set("withheld", 0);
  out.Set("more", false);
  if (std::string_view(kind) == "network") {
    out.Set("failed", 0);
    out.Set("slow", 0);
  } else {
    out.Set("errors", 0);
  }
  return out;
}

bool TrimDeltaToFit(base::DictValue* delta,
                    uint64_t baseline_seq,
                    bool is_network) {
  if (!delta) {
    return false;
  }
  base::ListValue* entries = delta->FindList("entries");
  if (!entries || entries->empty()) {
    return false;
  }
  const size_t keep = entries->size() / 2;
  base::ListValue trimmed;
  uint64_t next = baseline_seq;
  int errors = 0;
  int failed = 0;
  int slow = 0;
  for (size_t i = 0; i < keep; ++i) {
    if (const base::DictValue* row = (*entries)[i].GetIfDict()) {
      if (std::optional<double> seq = row->FindDouble("seq")) {
        next = static_cast<uint64_t>(*seq);
      }
      if (is_network) {
        failed += row->FindBool("failed").value_or(false) ? 1 : 0;
        slow += row->FindBool("slow").value_or(false) ? 1 : 0;
      } else if (const std::string* lvl = row->FindString("level");
                 lvl && *lvl == "error") {
        ++errors;
      }
    }
    trimmed.Append(std::move((*entries)[i]));
  }
  delta->Set("entries", std::move(trimmed));
  delta->Set("next", static_cast<double>(next));
  delta->Set("more", true);
  if (is_network) {
    delta->Set("failed", failed);
    delta->Set("slow", slow);
  } else {
    delta->Set("errors", errors);
  }
  return true;
}

}

bool KeyNeedsCharEvent(std::string_view key, int modifiers) {
  if ((modifiers & (2 | 4)) != 0) {
    return false;
  }
  return key == "Enter" || IsSingleUnicodeCodepoint(key);
}

std::optional<std::string> ActRefusal(content::WebContents* contents,
                                      const ActArgs& args) {
  if (std::optional<std::string> refused =
          CliReadRefusal(contents, args.allow_file_pages)) {
    return refused;
  }
  if (args.action == ActAction::kClickBatch && CliAnyFrameRefused(contents)) {
    return std::string("a frame in this tab can't be used");
  }
  return std::nullopt;
}

std::optional<std::string> FocusedFrameRefusal(content::WebContents* contents,
                                               bool allow_file_pages) {
  if (std::optional<std::string> refused =
          CliReadRefusal(contents, allow_file_pages)) {
    return refused;
  }
  content::RenderFrameHost* focused = contents->GetFocusedFrame();
  if (!focused) {
    return std::nullopt;
  }
  if (CliFrameRefused(focused)) {
    return "DevTools is turned off for the focused frame";
  }
  if (!allow_file_pages) {
    const GURL& url = focused->GetLastCommittedURL();
    if (url.SchemeIsFile() || CliPluginRefusedUrl(url)) {
      return "plugins can't send input to local-file or privileged frames";
    }
  }
  return std::nullopt;
}

bool DialogFrameRefused(content::WebContents* contents,
                        const std::string* frame_id) {
  if (!contents || contents->IsBeingDestroyed()) {
    return true;
  }
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  if (!main) {
    return true;
  }
  if (!frame_id || frame_id->empty()) {
    return CliFrameRefused(main);
  }
  content::RenderFrameHost* found = nullptr;
  main->ForEachRenderFrameHostWithAction([&](content::RenderFrameHost* rfh) {
    if (rfh->GetDevToolsFrameToken().ToString() == *frame_id) {
      found = rfh;
      return content::RenderFrameHost::FrameIterationAction::kStop;
    }
    return content::RenderFrameHost::FrameIterationAction::kContinue;
  });
  return !found || CliFrameRefused(found);
}

ActCursors CaptureActCursors(content::WebContents* contents,
                             const ActArgs& args) {
  RefStore::CreateForWebContents(contents);
  ActCursors cursors;
  cursors.before_url = SafePageUrl(contents->GetLastCommittedURL());
  cursors.before_main_nav_seq = RefStore::MainNavSeqOf(contents);
  cursors.console_cursor = CurrentConsoleCursor(contents);
  cursors.network_cursor = CurrentNetworkCursor(contents);
  if (args.since_gen.has_value()) {
    cursors.page_since_gen = args.since_gen;
  } else {
    cursors.page_since_gen = PageDeltaCache::LatestGenOf(contents);
  }
  return cursors;
}

ActDialog ParseActDialog(content::WebContents* contents,
                         const base::DictValue& params) {
  const bool withhold_text =
      DialogFrameRefused(contents, params.FindString("frameId"));
  ActDialog dialog;
  if (const std::string* type = params.FindString("type")) {
    dialog.type = ClippedUtf8(*type, 32);
  }
  if (!withhold_text) {
    if (const std::string* msg = params.FindString("message")) {
      dialog.message = ClippedUtf8(*msg, 512);
    }
    if (const std::string* url = params.FindString("url")) {
      dialog.url = SafePageUrl(GURL(*url));
    }
    if (const std::string* prompt = params.FindString("defaultPrompt")) {
      dialog.default_prompt = ClippedUtf8(*prompt, 256);
    }
  }
  return dialog;
}

TabOpArgs BuildActClickArgs(
    const ActArgs& args,
    bool final_action,
    base::RepeatingCallback<void(bool)> on_input_dispatched) {
  TabOpArgs click;
  click.kind = TabOpKind::kClick;
  click.owner = args.owner;
  click.ref = args.ref;
  click.point = args.point;
  click.force = args.force;
  click.button = final_action ? args.button : "left";
  click.click_count = final_action ? args.click_count : 1;
  click.modifiers = final_action ? args.modifiers : 0;
  click.allow_file_pages = args.allow_file_pages;
  click.on_input_dispatched = std::move(on_input_dispatched);
  return click;
}

TabOpArgs BuildActPageDeltaArgs(const ActArgs& args,
                                const ActCursors& cursors) {
  TabOpArgs delta;
  delta.kind = TabOpKind::kPageDelta;
  delta.owner = args.owner;
  delta.since_gen = cursors.page_since_gen;
  delta.max_refs = args.max_refs;
  delta.max_text = args.max_text;
  delta.interactive_only = args.interactive_only;
  delta.whole_page = args.whole_page;
  delta.occlusion = args.occlusion;
  delta.max_delta_bytes = args.max_delta_bytes;
  delta.allow_file_pages = args.allow_file_pages;
  return delta;
}

std::deque<base::DictValue> BuildActClearKeys() {
#if BUILDFLAG(IS_MAC)
  const int select_all_mod = 4;
#else
  const int select_all_mod = 2;
#endif
  std::deque<base::DictValue> keys;
  base::DictValue select_down =
      KeyEventParams("rawKeyDown", "a", "KeyA", select_all_mod);
#if BUILDFLAG(IS_MAC)
  select_down.Set("commands", base::ListValue().Append("selectAll"));
#endif
  keys.push_back(std::move(select_down));
  keys.push_back(KeyEventParams("keyUp", "a", "KeyA", select_all_mod));
  keys.push_back(KeyEventParams("rawKeyDown", "Backspace", "Backspace", 0));
  keys.push_back(KeyEventParams("keyUp", "Backspace", "Backspace", 0));
  return keys;
}

std::deque<base::DictValue> BuildActPressKeys(std::string_view key,
                                              std::string_view code,
                                              int modifiers) {
  std::deque<base::DictValue> keys;
  keys.push_back(KeyEventParams("rawKeyDown", key, code, modifiers));
  if (KeyNeedsCharEvent(key, modifiers)) {
    keys.push_back(KeyEventParams("char", key, code, modifiers));
  }
  keys.push_back(KeyEventParams("keyUp", key, code, modifiers));
  return keys;
}

bool ActInputTracker::Delivered() const {
  return stage == Stage::kDelivered || stage == Stage::kFinalAfterDelivered ||
         stage == Stage::kComplete;
}

void ActInputTracker::MarkDispatched(bool final_event) {
  const bool had_delivered = Delivered();
  if (final_event) {
    stage = had_delivered ? Stage::kFinalAfterDelivered
                          : Stage::kFinalOnlyDispatched;
  } else if (!had_delivered) {
    stage = Stage::kDispatched;
  }
}

void ActInputTracker::MarkFailed() {
  if (stage == Stage::kFinalAfterDelivered) {
    stage = Stage::kDelivered;
  } else if (stage != Stage::kDelivered) {
    stage = Stage::kNone;
  }
}

ActInputTracker::DialogEffect ActInputTracker::OnDialog(bool acting) {
  if (!acting) {
    return Delivered() ? DialogEffect::kCompleted : DialogEffect::kNotDelivered;
  }
  if (stage == Stage::kFinalOnlyDispatched ||
      stage == Stage::kFinalAfterDelivered) {
    stage = Stage::kComplete;
    return DialogEffect::kCompleted;
  }
  if (stage == Stage::kDispatched || stage == Stage::kDelivered) {
    stage = Stage::kDelivered;
    return DialogEffect::kInterrupted;
  }
  return DialogEffect::kNotDelivered;
}

std::deque<ActBatchStep> BuildActClickBatchSteps(const ActArgs& args) {
  std::deque<ActBatchStep> steps;
  const int mask = MouseButtonMask(args.button);
  const bool has_delay = args.delay_ms > 0;
  if (args.batch_mode == ActBatchMode::kClick) {
    for (size_t i = 0; i < args.points.size(); ++i) {
      const gfx::PointF& point = args.points[i];
      steps.push_back({MouseEventParams("mouseMoved", point, args.modifiers,
                                        std::nullopt, std::nullopt,
                                        std::nullopt),
                       point, has_delay && i > 0, false, false, false});
      for (int c = 1; c <= args.click_count; ++c) {
        steps.push_back({MouseEventParams("mousePressed", point, args.modifiers,
                                          args.button, c, mask),
                         point, false, false, true, false});
        steps.push_back({MouseEventParams("mouseReleased", point,
                                          args.modifiers, args.button, c, 0),
                         point, false, c == args.click_count, false, true});
      }
    }
    return steps;
  }
  const gfx::PointF& start = args.points.front();
  steps.push_back({MouseEventParams("mouseMoved", start, args.modifiers,
                                    std::nullopt, std::nullopt, std::nullopt),
                   start, false, false, false, false});
  steps.push_back({MouseEventParams("mousePressed", start, args.modifiers,
                                    args.button, 1, mask),
                   start, false, true, true, false});
  for (size_t i = 1; i < args.points.size(); ++i) {
    const bool is_last = i + 1 == args.points.size();
    steps.push_back({MouseEventParams("mouseMoved", args.points[i],
                                      args.modifiers, std::nullopt,
                                      std::nullopt, mask),
                     args.points[i], has_delay, !is_last, false, false});
  }
  const gfx::PointF& end = args.points.back();
  steps.push_back({MouseEventParams("mouseReleased", end, args.modifiers,
                                    args.button, 1, 0),
                   end, false, true, false, true});
  return steps;
}

base::DictValue BuildActBatchReleaseParams(const ActArgs& args,
                                           const gfx::PointF& point) {
  return MouseEventParams("mouseReleased", point, args.modifiers, args.button,
                          1, 0);
}

base::DictValue BuildActBatchDetails(const ActArgs& args, size_t completed) {
  base::DictValue details;
  details.Set("mode", ActBatchModeName(args.batch_mode));
  details.Set("count", static_cast<int>(args.points.size()));
  details.Set("completed", static_cast<int>(completed));
  return details;
}

base::DictValue BuildActReasonDetails(const ActArgs& args,
                                      size_t batch_completed,
                                      const std::string& reason) {
  base::DictValue details = args.action == ActAction::kClickBatch
                                ? BuildActBatchDetails(args, batch_completed)
                                : base::DictValue();
  details.Set("reason", ClippedUtf8(reason, 200));
  return details;
}

base::TimeDelta ComputeActBudget(const ActArgs& args) {
  base::TimeDelta batch_delay;
  if (args.action == ActAction::kClickBatch && args.delay_ms > 0 &&
      args.points.size() > 1) {
    batch_delay = base::Milliseconds(
        static_cast<int64_t>(args.delay_ms) *
        static_cast<int64_t>(args.points.size() - 1));
  }
  return std::min(args.settle_args.timeout + kActOverhead + batch_delay,
                  kActMaxBudget);
}

base::expected<base::DictValue, std::string> BuildFinalActOutcome(
    content::WebContents* contents,
    const ActArgs& args,
    const ActCursors& cursors,
    bool ok,
    bool input_delivered,
    bool presented,
    std::optional<base::DictValue> action_details,
    std::optional<base::DictValue> settle_summary,
    std::optional<ActDialog> js_dialog,
    std::optional<base::DictValue> page_delta) {
  if (!contents || contents->IsBeingDestroyed()) {
    return base::unexpected("the tab closed");
  }
  if (std::optional<std::string> refused =
          CliReadRefusal(contents, args.allow_file_pages)) {
    return base::unexpected(*refused);
  }
  base::DictValue console_delta;
  if (auto console =
          ConsoleDelta(contents, cursors.console_cursor.seq,
                       cursors.console_cursor.generation > 0
                           ? std::optional<double>(
                                 cursors.console_cursor.generation)
                           : std::nullopt,
                       args.console_limit, args.allow_file_pages);
      console.has_value()) {
    console_delta = std::move(*console);
  }
  base::DictValue network_delta;
  if (auto network =
          NetworkDelta(contents, cursors.network_cursor.seq,
                       cursors.network_cursor.generation > 0
                           ? std::optional<double>(
                                 cursors.network_cursor.generation)
                           : std::nullopt,
                       args.network_limit, args.allow_file_pages);
      network.has_value()) {
    network_delta = std::move(*network);
  }
  const std::string after_url = SafePageUrl(contents->GetLastCommittedURL());
  const std::string after_title =
      ClippedUtf8(base::UTF16ToUTF8(contents->GetTitle()), 512);
  const uint64_t after_nav_seq = RefStore::MainNavSeqOf(contents);
  return AssembleActReply(
      args.action, ok, input_delivered, presented, cursors, after_url,
      after_title, after_nav_seq, std::move(action_details),
      std::move(settle_summary), std::move(js_dialog), std::move(console_delta),
      std::move(network_delta), std::move(page_delta), args.allow_file_pages);
}

base::DictValue AssembleActReply(ActAction action,
                                 bool ok,
                                 bool input_delivered,
                                 bool presented,
                                 const ActCursors& cursors,
                                 const std::string& after_url,
                                 const std::string& after_title,
                                 uint64_t after_main_nav_seq,
                                 std::optional<base::DictValue> action_details,
                                 std::optional<base::DictValue> settle_summary,
                                 std::optional<ActDialog> js_dialog,
                                 base::DictValue console_delta,
                                 base::DictValue network_delta,
                                 std::optional<base::DictValue> page_delta,
                                 bool allow_file_pages) {
  const bool navigated = after_main_nav_seq != cursors.before_main_nav_seq ||
                         after_url != cursors.before_url;
  base::DictValue out;
  out.Set("ok", ok);
  out.Set("action", ActActionName(action));
  out.Set("inputDelivered", input_delivered);
  out.Set("presented", presented);
  out.Set("url", after_url);
  out.Set("title", after_title);
  out.Set("navigated", navigated);
  if (navigated) {
    out.Set("navigatedUrl", after_url);
  } else {
    out.Set("navigatedUrl", base::Value());
  }
  if (js_dialog) {
    base::DictValue dialog;
    dialog.Set("type", js_dialog->type);
    dialog.Set("message", js_dialog->message);
    dialog.Set("url", js_dialog->url);
    if (!js_dialog->default_prompt.empty()) {
      dialog.Set("defaultPrompt", js_dialog->default_prompt);
    }
    out.Set("jsDialog", std::move(dialog));
  } else {
    out.Set("jsDialog", base::Value());
  }
  if (action_details) {
    out.Set("details", std::move(*action_details));
  }
  if (settle_summary) {
    out.Set("settle", std::move(*settle_summary));
  }
  out.Set("consoleDelta", console_delta.empty() ? EmptyDelta("console")
                                                : std::move(console_delta));
  out.Set("networkDelta", network_delta.empty() ? EmptyDelta("network")
                                                : std::move(network_delta));
  if (page_delta) {
    out.Set("pageDelta", std::move(*page_delta));
  } else {
    out.Set("pageDelta", base::Value());
  }
  if (!allow_file_pages) {
    out.Set("allowFilePages", false);
  }
  std::optional<std::string> serialized = base::WriteJson(out);
  if (serialized && serialized->size() > kMaxActReplyBytes) {
    if (base::DictValue* pd = out.FindDict("pageDelta")) {
      base::DictValue slim;
      for (const char* keep_key :
           {"snapshotGen", "sinceGen", "frameId", "mainNavSeq", "generation"}) {
        if (const base::Value* v = pd->Find(keep_key)) {
          slim.Set(keep_key, v->Clone());
        }
      }
      slim.Set("fullRequired", true);
      slim.Set("reason", "oversized");
      slim.Set("unchanged", false);
      slim.Set("added", base::ListValue());
      slim.Set("removed", base::ListValue());
      slim.Set("changed", base::ListValue());
      out.Set("pageDelta", std::move(slim));
      serialized = base::WriteJson(out);
    }
    while (serialized && serialized->size() > kMaxActReplyBytes) {
      const bool trimmed_console = TrimDeltaToFit(
          out.FindDict("consoleDelta"), cursors.console_cursor.seq, false);
      const bool trimmed_network = TrimDeltaToFit(
          out.FindDict("networkDelta"), cursors.network_cursor.seq, true);
      if (!trimmed_console && !trimmed_network) {
        break;
      }
      serialized = base::WriteJson(out);
    }
  }
  return out;
}

void StartActOp(content::WebContents* contents, ActArgs args, Reply out) {
  std::ignore = StartActOpCallback(
      contents, std::move(args),
      base::BindOnce(
          [](Reply out, base::expected<base::DictValue, std::string> outcome) {
            if (outcome.has_value()) {
              out.Send(std::move(outcome.value()));
            } else {
              out.Error(outcome.error());
            }
          },
          std::move(out)))
                    .Release();
}

}

AC_ARGS_CALL(ac_cli_act) {
  ardia::Reply out = call.TakeReply();
  std::optional<int> tab = call.args().FindInt("tab");
  content::WebContents* contents = tab ? ardia::TabWithId(*tab) : nullptr;
  if (!contents || contents->IsBeingDestroyed()) {
    return out.Error("no such tab");
  }
  std::string error;
  std::optional<ardia::ActArgs> args =
      ardia::ActArgsFromDict(call.args(), &error);
  if (!args) {
    return out.Error(error);
  }
  ardia::StartActOp(contents, std::move(*args), std::move(out));
}
