#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <limits>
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

#include "base/functional/bind.h"
#include "base/functional/callback_helpers.h"
#include "base/strings/utf_string_conversions.h"
#include "base/task/sequenced_task_runner.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "base/values.h"
#include "build/build_config.h"
#include "chrome/browser/ardia/ac_cli_act.h"
#include "chrome/browser/ardia/ac_cli_cdp.h"
#include "chrome/browser/ardia/ac_cli_console_ring.h"
#include "chrome/browser/ardia/ac_cli_network_ring.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_model.h"
#include "chrome/browser/ardia/ac_cli_settle_internal.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "cli_policy_shim.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "net/base/net_errors.h"
#include "third_party/blink/public/mojom/devtools/console_message.mojom.h"
#include "third_party/blink/public/mojom/loader/resource_load_info.mojom.h"

namespace ardia {

struct FakeActEnv {
  FakeActCdp cdp;
  std::function<void(TabOpArgs, TabOpDone)> on_tab_op;
  std::function<void(SettleArgs, SettleDone)> on_settle_op;
  int settle_cancelled = 0;
  int tab_op_cancelled = 0;
};

static FakeActEnv* g_env = nullptr;

bool ValidScreenshotRef(std::string_view ref) {
  std::string norm = NormalizeRef(ref);
  if (norm.size() < 2 || norm[0] != 'e' || norm[1] == '0') return false;
  for (size_t i = 1; i < norm.size(); ++i) {
    if (norm[i] < '0' || norm[i] > '9') return false;
  }
  return true;
}

base::ScopedClosureRunner StartTabOpCallback(content::WebContents*,
                                             TabOpArgs args,
                                             TabOpDone done) {
  auto pending = std::make_shared<TabOpDone>(std::move(done));
  TabOpDone wrapped = base::BindOnce(
      [](std::shared_ptr<TabOpDone> slot,
         base::expected<base::DictValue, std::string> out) {
        if (*slot) std::move(*slot).Run(std::move(out));
      },
      pending);
  if (g_env && g_env->on_tab_op) {
    g_env->on_tab_op(std::move(args), std::move(wrapped));
  }
  return base::ScopedClosureRunner(base::BindOnce(
      [](std::shared_ptr<TabOpDone> slot) {
        if (g_env) ++g_env->tab_op_cancelled;
        if (*slot) std::move(*slot).Run(base::unexpected(std::string("cancelled")));
      },
      pending));
}

base::ScopedClosureRunner StartSettleOpCallback(content::WebContents*,
                                                SettleArgs args,
                                                SettleDone done) {
  if (g_env && g_env->on_settle_op) {
    g_env->on_settle_op(std::move(args), std::move(done));
  }
  return base::ScopedClosureRunner(base::BindOnce([]() {
    if (g_env) ++g_env->settle_cancelled;
  }));
}

}

namespace {

void DrainCdpOk(ardia::FakeActEnv& env,
                std::vector<std::string>* methods = nullptr) {
  while (!env.cdp.sent.empty()) {
    auto call = std::move(env.cdp.sent.front());
    env.cdp.sent.erase(env.cdp.sent.begin());
    if (methods) methods->push_back(call.method);
    std::move(call.done).Run(base::DictValue());
  }
}

void TestArgsAndMacClearKeys() {
  std::string err;
  auto click = ardia::ActArgsFromDict(
      base::DictValue().Set("action", "click").Set("ref", "@e7"), &err);
  CHECK(click.has_value() && click->action == ardia::ActAction::kClick &&
        click->ref == "e7");

  CHECK(!ardia::ActArgsFromDict(
             base::DictValue().Set("action", "click").Set("ref", "e1").Set("x", 10).Set("y", 20),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue().Set("action", "type").Set("text", std::string("a\0b", 3)),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue().Set("action", "press").Set("key", "ContextMenu"),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue().Set("action", "press").Set("key", "F10").Set("modifiers", 8),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue().Set("action", "navigate").Set("url", "javascript:alert(1)"),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "navigate")
                 .Set("url", "file:///etc/passwd")
                 .Set("allowFilePages", false),
             &err)
             .has_value());

  CHECK(ardia::IsSingleUnicodeCodepoint("\xC3\xA9"));
  CHECK(ardia::KeyNeedsCharEvent("\xC3\xA9", 0));
  auto char_evt = ardia::KeyEventParams("char", "\xC3\xA9", "", 0);
  CHECK(*char_evt.FindString("text") == "\xC3\xA9");

  auto clear_keys = ardia::BuildActClearKeys();
  CHECK(clear_keys.size() == 4);
  CHECK(*clear_keys[0].FindString("type") == "rawKeyDown");
  CHECK(*clear_keys[0].FindString("key") == "a");
#if BUILDFLAG(IS_MAC)
  CHECK(clear_keys[0].FindInt("modifiers").value_or(0) == 4);
  const auto* cmds = clear_keys[0].FindList("commands");
  CHECK(cmds && cmds->size() == 1 && (*cmds)[0].GetString() == "selectAll");
#else
  CHECK(clear_keys[0].FindInt("modifiers").value_or(0) == 2);
  CHECK(clear_keys[0].FindList("commands") == nullptr);
#endif
}

void TestArmedSettleFlowAndBudget() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-1";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://user:pw@shop.example/cart?page=1");
  wc.title = base::UTF8ToUTF16("Cart");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  wc.NotifyConsoleMessage(&main_rfh, blink::mojom::ConsoleMessageLevel::kError,
                          base::UTF8ToUTF16("pre-existing error"), 1,
                          base::UTF8ToUTF16("https://shop.example/app.js"));
  blink::mojom::ResourceLoadInfo pre_net;
  pre_net.final_url = GURL("https://shop.example/old-500");
  pre_net.http_status_code = 500;
  pre_net.net_error = net::OK;
  pre_net.load_timing_info.request_start = base::TimeTicks::Now();
  wc.NotifyResourceLoadComplete(&main_rfh, {1, 1}, pre_net.final_url, pre_net);

  bool settle_started_before_click = false;
  bool click_ran = false;
  base::OnceClosure on_armed;
  ardia::SettleDone settle_done;
  std::optional<base::TimeDelta> released_timeout;
  env.on_settle_op = [&](ardia::SettleArgs sargs, ardia::SettleDone done) {
    CHECK(!click_ran);
    settle_started_before_click = true;
    CHECK(sargs.release_out != nullptr);
    on_armed = std::move(sargs.on_armed);
    settle_done = std::move(done);
    *sargs.release_out = base::BindOnce(
        [](std::optional<base::TimeDelta>* out, base::TimeDelta t) { *out = t; },
        &released_timeout);
  };
  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kClick) {
      click_ran = true;
      base::TimeTicks::MockNow() =
          base::TimeTicks::MockNow() + base::Seconds(10);
      wc.NotifyConsoleMessage(&main_rfh, blink::mojom::ConsoleMessageLevel::kError,
                              base::UTF8ToUTF16("post-click error"), 9,
                              base::UTF8ToUTF16("https://shop.example/app.js"));
      blink::mojom::ResourceLoadInfo post_net;
      post_net.final_url = GURL("https://shop.example/checkout?secret=1");
      post_net.http_status_code = 502;
      post_net.net_error = net::OK;
      post_net.load_timing_info.request_start = base::TimeTicks::Now();
      wc.NotifyResourceLoadComplete(&main_rfh, {1, 2}, post_net.final_url, post_net);
      std::move(done).Run(base::DictValue().Set("clicked", true).Set("ref", "e1"));
    } else if (args.kind == ardia::TabOpKind::kPageDelta) {
      std::move(done).Run(base::DictValue()
                              .Set("snapshotGen", 2.0)
                              .Set("frameId", "MAIN-1")
                              .Set("mainNavSeq", 1.0)
                              .Set("unchanged", false)
                              .Set("fullRequired", false));
    }
  };

  ardia::ActArgs args;
  args.action = ardia::ActAction::kClick;
  args.ref = "e1";
  args.settle_args.timeout = base::Seconds(60);
  std::optional<base::DictValue> result;
  auto cancel = ardia::StartActOpCallback(
      &wc, std::move(args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &result));

  CHECK(settle_started_before_click);
  CHECK(!click_ran);
  DrainCdpOk(env);
  CHECK(!click_ran);
  std::move(on_armed).Run();
  CHECK(click_ran);
  CHECK(released_timeout.has_value());
  CHECK(*released_timeout <= base::Seconds(53));
  std::move(settle_done).Run(base::DictValue().Set("settled", true));
  CHECK(main_rfh.widget.redraw_callbacks.size() == 1);
  auto redraw = std::move(main_rfh.widget.redraw_callbacks.back());
  main_rfh.widget.redraw_callbacks.pop_back();
  std::move(redraw).Run(true);

  CHECK(result.has_value());
  CHECK(result->FindBool("ok").value_or(false));
  CHECK(result->FindBool("inputDelivered").value_or(false));
  CHECK(result->FindBool("presented").value_or(false));
  CHECK(result->FindDict("consoleDelta")->FindList("entries")->size() == 1);
  CHECK(result->FindDict("networkDelta")->FindList("entries")->size() == 1);
  CHECK(result->FindDict("pageDelta")->FindDouble("snapshotGen").value_or(0) == 2.0);
  cancel.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

void TestInputStagesDialogsAndFailures() {
  base::OneShotTimer::ClearAll();
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-2";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://app.example/form");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  auto arm_sync = [&]() {
    env.on_settle_op = [](ardia::SettleArgs sargs, ardia::SettleDone) {
      if (sargs.release_out) {
        *sargs.release_out = base::BindOnce([](base::TimeDelta) {});
      }
      if (sargs.on_armed) std::move(sargs.on_armed).Run();
    };
  };

  arm_sync();
  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone done) {
    if (args.kind == ardia::TabOpKind::kClick) {
      std::move(done).Run(base::unexpected("ref e9 is stale"));
    } else if (args.kind == ardia::TabOpKind::kPageDelta) {
      std::move(done).Run(base::DictValue().Set("unchanged", true).Set("fullRequired", false));
    }
  };
  ardia::ActArgs stale_click;
  stale_click.action = ardia::ActAction::kClick;
  stale_click.ref = "e9";
  std::optional<base::DictValue> stale_out;
  auto c1 = ardia::StartActOpCallback(
      &wc, std::move(stale_click),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &stale_out));
  DrainCdpOk(env);
  CHECK(stale_out.has_value());
  CHECK(!stale_out->FindBool("ok").value_or(true));
  CHECK(!stale_out->FindBool("inputDelivered").value_or(true));
  CHECK(env.settle_cancelled >= 1);
  c1.Release();

  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone) {
    if (args.kind == ardia::TabOpKind::kClick) {
      CHECK(args.on_input_dispatched);
      args.on_input_dispatched.Run(false);
    }
  };
  ardia::ActArgs dbl_args;
  dbl_args.action = ardia::ActAction::kClick;
  dbl_args.ref = "e1";
  dbl_args.click_count = 2;
  std::optional<base::DictValue> dbl_out;
  auto c2 = ardia::StartActOpCallback(
      &wc, std::move(dbl_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &dbl_out));
  DrainCdpOk(env);
  env.cdp.event_sink.Run("Page.javascriptDialogOpening",
                         base::DictValue().Set("type", "alert").Set("message", "First press"),
                         "", 0, false);
  CHECK(dbl_out.has_value());
  CHECK(!dbl_out->FindBool("ok").value_or(true));
  CHECK(dbl_out->FindBool("inputDelivered").value_or(false));
  CHECK(*dbl_out->FindDict("details")->FindString("reason") == "interrupted by dialog");
  c2.Release();

  env.on_tab_op = [&](ardia::TabOpArgs args, ardia::TabOpDone) {
    if (args.kind == ardia::TabOpKind::kClick) {
      args.on_input_dispatched.Run(false);
      args.on_input_dispatched.Run(true);
    }
  };
  ardia::ActArgs final_click_args;
  final_click_args.action = ardia::ActAction::kClick;
  final_click_args.ref = "e1";
  std::optional<base::DictValue> final_click_out;
  auto c3 = ardia::StartActOpCallback(
      &wc, std::move(final_click_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &final_click_out));
  DrainCdpOk(env);
  env.cdp.event_sink.Run("Page.javascriptDialogOpening",
                         base::DictValue().Set("type", "confirm").Set("message", "Confirm?"),
                         "", 0, false);
  CHECK(final_click_out.has_value());
  CHECK(final_click_out->FindBool("ok").value_or(false));
  CHECK(final_click_out->FindBool("inputDelivered").value_or(false));
  c3.Release();

  ardia::ActArgs submit_args;
  submit_args.action = ardia::ActAction::kType;
  submit_args.text = "hello";
  submit_args.submit = true;
  submit_args.settle = false;
  std::optional<base::DictValue> submit_out;
  auto c4 = ardia::StartActOpCallback(
      &wc, std::move(submit_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &submit_out));
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Page.enable");
  auto page_en = std::move(env.cdp.sent[0]);
  env.cdp.sent.clear();
  std::move(page_en.done).Run(base::DictValue());
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Input.insertText");
  auto ins = std::move(env.cdp.sent[0]);
  env.cdp.sent.clear();
  std::move(ins.done).Run(base::DictValue());
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Input.dispatchKeyEvent");
  CHECK(*env.cdp.sent[0].params.FindString("type") == "rawKeyDown");
  env.cdp.event_sink.Run("Page.javascriptDialogOpening",
                         base::DictValue().Set("type", "alert").Set("message", "Keydown dialog"),
                         "", 0, false);
  CHECK(submit_out.has_value());
  CHECK(!submit_out->FindBool("ok").value_or(true));
  CHECK(submit_out->FindBool("inputDelivered").value_or(false));
  CHECK(*submit_out->FindDict("details")->FindString("reason") == "interrupted by dialog");
  env.cdp.sent.clear();
  c4.Release();

  ardia::ActArgs nav_fail;
  nav_fail.action = ardia::ActAction::kNavigate;
  nav_fail.url = "https://bad.example/";
  nav_fail.settle = false;
  nav_fail.observe_page = false;
  std::optional<base::DictValue> nav_out;
  auto c5 = ardia::StartActOpCallback(
      &wc, std::move(nav_fail),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &nav_out));
  auto en2 = std::move(env.cdp.sent[0]);
  env.cdp.sent.clear();
  std::move(en2.done).Run(base::DictValue());
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Page.navigate");
  auto nav_call = std::move(env.cdp.sent[0]);
  env.cdp.sent.clear();
  std::move(nav_call.done).Run(base::DictValue().Set("errorText", "net::ERR_NAME_NOT_RESOLVED"));
  CHECK(nav_out.has_value());
  CHECK(!nav_out->FindBool("ok").value_or(true));
  CHECK(!nav_out->FindBool("inputDelivered").value_or(true));
  c5.Release();

  ardia::g_shim_refused_frame = &main_rfh;
  auto dlg = ardia::ParseActDialog(
      &wc, base::DictValue().Set("type", "alert").Set("message", "secret"));
  CHECK(dlg.type == "alert" && dlg.message.empty());
  ardia::g_shim_refused_frame = nullptr;

  ardia::ActCursors cursors;
  cursors.before_url = "https://a.example/1";
  cursors.before_main_nav_seq = 1;
  base::DictValue huge_delta;
  huge_delta.Set("snapshotGen", 5.0);
  huge_delta.Set("frameId", "MAIN-2");
  huge_delta.Set("mainNavSeq", 2.0);
  huge_delta.Set("text", std::string(950 * 1024, 'x'));
  base::DictValue bounded = ardia::AssembleActReply(
      ardia::ActAction::kNavigate, true, true, true, cursors,
      "https://a.example/2", "Page 2", 2, std::nullopt, std::nullopt,
      std::nullopt, base::DictValue(), base::DictValue(), std::move(huge_delta),
      true);
  CHECK(bounded.FindBool("navigated").value_or(false));
  CHECK(bounded.FindDict("pageDelta")->FindBool("fullRequired").value_or(false));

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

base::ListValue MakePointPair(double x, double y) {
  base::ListValue pair;
  pair.Append(x);
  pair.Append(y);
  return pair;
}

base::DictValue MakePointObj(double x, double y) {
  return base::DictValue().Set("x", x).Set("y", y);
}

void TestClickBatchArgs() {
  std::string err;

  base::ListValue mixed;
  mixed.Append(MakePointPair(10, 20));
  mixed.Append(MakePointObj(30.5, 40.25));
  auto parsed = ardia::ActArgsFromDict(
      base::DictValue()
          .Set("action", "clickBatch")
          .Set("points", std::move(mixed))
          .Set("clickCount", 2)
          .Set("modifiers", 8)
          .Set("delayMs", 50)
          .Set("force", true),
      &err);
  CHECK(parsed.has_value());
  CHECK(parsed->action == ardia::ActAction::kClickBatch);
  CHECK(std::string(ardia::ActActionName(parsed->action)) == "clickBatch");
  CHECK(parsed->batch_mode == ardia::ActBatchMode::kClick);
  CHECK(parsed->points.size() == 2);
  CHECK(parsed->points[0].x() == 10.0f && parsed->points[0].y() == 20.0f);
  CHECK(parsed->points[1].x() == 30.5f && parsed->points[1].y() == 40.25f);
  CHECK(parsed->click_count == 2);
  CHECK(parsed->modifiers == 8);
  CHECK(parsed->delay_ms == 50);
  CHECK(parsed->force);

  base::ListValue stroke_pts;
  stroke_pts.Append(MakePointPair(1, 2));
  stroke_pts.Append(MakePointPair(3, 4));
  auto stroke = ardia::ActArgsFromDict(
      base::DictValue()
          .Set("action", "clickBatch")
          .Set("points", std::move(stroke_pts))
          .Set("mode", "stroke")
          .Set("button", "right")
          .Set("clickCount", 1),
      &err);
  CHECK(stroke.has_value());
  CHECK(stroke->batch_mode == ardia::ActBatchMode::kStroke);
  CHECK(stroke->button == "right");
  CHECK(stroke->click_count == 1);

  CHECK(!ardia::ActArgsFromDict(base::DictValue().Set("action", "clickBatch"), &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", base::ListValue()),
             &err)
             .has_value());

  base::ListValue too_many;
  for (size_t i = 0; i < ardia::kMaxActBatchPoints + 1; ++i) {
    too_many.Append(MakePointPair(static_cast<double>(i), 1.0));
  }
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(too_many)),
             &err)
             .has_value());

  base::ListValue nan_pts;
  nan_pts.Append(MakePointPair(std::numeric_limits<double>::quiet_NaN(), 5.0));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(nan_pts)),
             &err)
             .has_value());

  base::ListValue inf_pts;
  inf_pts.Append(MakePointObj(1.0, std::numeric_limits<double>::infinity()));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(inf_pts)),
             &err)
             .has_value());

  base::ListValue oob_pts;
  oob_pts.Append(MakePointPair(ardia::kMaxActBatchCoordinate + 1.0, 0.0));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(oob_pts)),
             &err)
             .has_value());

  base::ListValue extra_key_obj;
  extra_key_obj.Append(base::DictValue().Set("x", 10).Set("y", 20).Set("z", 30));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(extra_key_obj)),
             &err)
             .has_value());

  base::ListValue ok_total_delay;
  for (int i = 0; i < 31; ++i) {
    ok_total_delay.Append(MakePointPair(i, i));
  }
  CHECK(ardia::ActArgsFromDict(
            base::DictValue()
                .Set("action", "clickBatch")
                .Set("points", std::move(ok_total_delay))
                .Set("delayMs", ardia::kMaxActBatchDelayMs),
            &err)
            .has_value());

  base::ListValue over_total_delay;
  for (int i = 0; i < 32; ++i) {
    over_total_delay.Append(MakePointPair(i, i));
  }
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(over_total_delay))
                 .Set("delayMs", ardia::kMaxActBatchDelayMs),
             &err)
             .has_value());

  base::ListValue bad_pair;
  bad_pair.Append(base::ListValue().Append(10));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(bad_pair)),
             &err)
             .has_value());

  base::ListValue bad_obj;
  bad_obj.Append(base::DictValue().Set("x", 10));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(bad_obj)),
             &err)
             .has_value());

  base::ListValue one_pt;
  one_pt.Append(MakePointPair(5, 5));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(one_pt))
                 .Set("mode", "stroke"),
             &err)
             .has_value());

  base::ListValue two_pts;
  two_pts.Append(MakePointPair(1, 2));
  two_pts.Append(MakePointPair(3, 4));
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", two_pts.Clone())
                 .Set("mode", "drag"),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", two_pts.Clone())
                 .Set("mode", "stroke")
                 .Set("clickCount", 2),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", two_pts.Clone())
                 .Set("delayMs", -1),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", two_pts.Clone())
                 .Set("delayMs", ardia::kMaxActBatchDelayMs + 1),
             &err)
             .has_value());
  CHECK(!ardia::ActArgsFromDict(
             base::DictValue()
                 .Set("action", "clickBatch")
                 .Set("points", std::move(two_pts))
                 .Set("ref", "e1"),
             &err)
             .has_value());
}

void TestClickBatchExecutionAndDialog() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-BATCH";
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://canvas.example/grid");
  wc.title = base::UTF8ToUTF16("Grid");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  struct MouseRecord {
    std::string type;
    double x = 0;
    double y = 0;
    std::optional<std::string> button;
    std::optional<int> click_count;
    std::optional<int> buttons;
    int modifiers = 0;
  };
  auto drain_mouse = [&](std::vector<MouseRecord>* out) {
    while (!env.cdp.sent.empty()) {
      auto call = std::move(env.cdp.sent.front());
      env.cdp.sent.erase(env.cdp.sent.begin());
      if (call.method == "Input.dispatchMouseEvent") {
        MouseRecord rec;
        rec.type = *call.params.FindString("type");
        rec.x = call.params.FindDouble("x").value_or(-1);
        rec.y = call.params.FindDouble("y").value_or(-1);
        if (const std::string* b = call.params.FindString("button")) {
          rec.button = *b;
        }
        rec.click_count = call.params.FindInt("clickCount");
        rec.buttons = call.params.FindInt("buttons");
        rec.modifiers = call.params.FindInt("modifiers").value_or(-1);
        out->push_back(std::move(rec));
      }
      std::move(call.done).Run(base::DictValue());
    }
  };

  ardia::ActArgs click_args;
  click_args.action = ardia::ActAction::kClickBatch;
  click_args.batch_mode = ardia::ActBatchMode::kClick;
  click_args.points = {{10.0f, 20.0f}, {30.0f, 40.0f}};
  click_args.button = "left";
  click_args.click_count = 2;
  click_args.modifiers = 8;
  click_args.delay_ms = 50;
  click_args.settle = false;
  click_args.observe_page = false;

  std::optional<base::DictValue> click_out;
  auto c1 = ardia::StartActOpCallback(
      &wc, std::move(click_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &click_out));

  std::vector<MouseRecord> click_events;
  drain_mouse(&click_events);
  CHECK(click_events.size() == 5);
  CHECK(!click_out.has_value());
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(50));
  drain_mouse(&click_events);
  CHECK(main_rfh.widget.redraw_callbacks.size() == 1);
  auto redraw1 = std::move(main_rfh.widget.redraw_callbacks.back());
  main_rfh.widget.redraw_callbacks.pop_back();
  std::move(redraw1).Run(true);

  CHECK(click_events.size() == 10);
  const char* expected_click_types[10] = {
      "mouseMoved", "mousePressed", "mouseReleased", "mousePressed", "mouseReleased",
      "mouseMoved", "mousePressed", "mouseReleased", "mousePressed", "mouseReleased",
  };
  for (size_t i = 0; i < 10; ++i) {
    CHECK(click_events[i].type == expected_click_types[i]);
    CHECK(click_events[i].modifiers == 8);
    CHECK(click_events[i].x == (i < 5 ? 10.0 : 30.0));
    CHECK(click_events[i].y == (i < 5 ? 20.0 : 40.0));
  }
  CHECK(!click_events[0].buttons.has_value());
  CHECK(click_events[1].button == "left" && click_events[1].click_count == 1 &&
        click_events[1].buttons == 1);
  CHECK(click_events[2].button == "left" && click_events[2].click_count == 1 &&
        click_events[2].buttons == 0);
  CHECK(click_events[3].button == "left" && click_events[3].click_count == 2 &&
        click_events[3].buttons == 1);
  CHECK(click_events[4].button == "left" && click_events[4].click_count == 2 &&
        click_events[4].buttons == 0);
  CHECK(click_out.has_value());
  CHECK(click_out->FindBool("ok").value_or(false));
  CHECK(*click_out->FindString("action") == "clickBatch");
  CHECK(click_out->FindBool("inputDelivered").value_or(false));
  CHECK(click_out->FindBool("presented").value_or(false));
  CHECK(*click_out->FindDict("details")->FindString("mode") == "click");
  CHECK(click_out->FindDict("details")->FindInt("count") == 2);
  CHECK(click_out->FindDict("details")->FindInt("completed") == 2);
  c1.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs stroke_args;
  stroke_args.action = ardia::ActAction::kClickBatch;
  stroke_args.batch_mode = ardia::ActBatchMode::kStroke;
  stroke_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}, {90.0f, 40.0f}};
  stroke_args.button = "left";
  stroke_args.delay_ms = 20;
  stroke_args.settle = false;
  stroke_args.observe_page = false;

  std::optional<base::DictValue> stroke_out;
  auto c2 = ardia::StartActOpCallback(
      &wc, std::move(stroke_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &stroke_out));

  std::vector<MouseRecord> stroke_events;
  drain_mouse(&stroke_events);
  CHECK(stroke_events.size() == 2);
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(20));
  drain_mouse(&stroke_events);
  CHECK(stroke_events.size() == 3);
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(20));
  drain_mouse(&stroke_events);
  CHECK(main_rfh.widget.redraw_callbacks.size() == 1);
  auto redraw2 = std::move(main_rfh.widget.redraw_callbacks.back());
  main_rfh.widget.redraw_callbacks.pop_back();
  std::move(redraw2).Run(true);

  CHECK(stroke_events.size() == 5);
  CHECK(stroke_events[0].type == "mouseMoved" && stroke_events[0].x == 10.0 &&
        stroke_events[0].y == 10.0 && !stroke_events[0].buttons.has_value());
  CHECK(stroke_events[1].type == "mousePressed" && stroke_events[1].x == 10.0 &&
        stroke_events[1].y == 10.0 && stroke_events[1].button == "left" &&
        stroke_events[1].click_count == 1 && stroke_events[1].buttons == 1);
  CHECK(stroke_events[2].type == "mouseMoved" && stroke_events[2].x == 50.0 &&
        stroke_events[2].y == 25.0 && stroke_events[2].buttons == 1);
  CHECK(stroke_events[3].type == "mouseMoved" && stroke_events[3].x == 90.0 &&
        stroke_events[3].y == 40.0 && stroke_events[3].buttons == 1);
  CHECK(stroke_events[4].type == "mouseReleased" && stroke_events[4].x == 90.0 &&
        stroke_events[4].y == 40.0 && stroke_events[4].button == "left" &&
        stroke_events[4].click_count == 1 && stroke_events[4].buttons == 0);
  CHECK(stroke_out.has_value());
  CHECK(stroke_out->FindBool("ok").value_or(false));
  CHECK(stroke_out->FindBool("inputDelivered").value_or(false));
  CHECK(*stroke_out->FindDict("details")->FindString("mode") == "stroke");
  CHECK(stroke_out->FindDict("details")->FindInt("count") == 3);
  CHECK(stroke_out->FindDict("details")->FindInt("completed") == 3);
  c2.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs dialog_args;
  dialog_args.action = ardia::ActAction::kClickBatch;
  dialog_args.batch_mode = ardia::ActBatchMode::kClick;
  dialog_args.points = {{1.0f, 1.0f}, {2.0f, 2.0f}, {3.0f, 3.0f}};
  dialog_args.settle = false;
  dialog_args.observe_page = false;

  std::optional<base::DictValue> dialog_out;
  auto c3 = ardia::StartActOpCallback(
      &wc, std::move(dialog_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &dialog_out));

  auto step_once = [&]() {
    CHECK(env.cdp.sent.size() == 1);
    auto call = std::move(env.cdp.sent.front());
    env.cdp.sent.clear();
    std::move(call.done).Run(base::DictValue());
  };
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Page.enable");
  step_once();
  step_once();
  step_once();
  step_once();
  step_once();
  CHECK(env.cdp.sent.size() == 1 &&
        *env.cdp.sent[0].params.FindString("type") == "mousePressed" &&
        env.cdp.sent[0].params.FindDouble("x") == 2.0);
  env.cdp.event_sink.Run(
      "Page.javascriptDialogOpening",
      base::DictValue().Set("type", "alert").Set("message", "Mid-batch halt"),
      "", 0, false);
  CHECK(dialog_out.has_value());
  CHECK(!dialog_out->FindBool("ok").value_or(true));
  CHECK(dialog_out->FindBool("inputDelivered").value_or(false));
  CHECK(*dialog_out->FindDict("jsDialog")->FindString("type") == "alert");
  CHECK(*dialog_out->FindDict("jsDialog")->FindString("message") ==
        "Mid-batch halt");
  CHECK(*dialog_out->FindDict("details")->FindString("reason") ==
        "interrupted by dialog");
  CHECK(*dialog_out->FindDict("details")->FindString("mode") == "click");
  CHECK(dialog_out->FindDict("details")->FindInt("count") == 3);
  CHECK(dialog_out->FindDict("details")->FindInt("completed") == 1);
  auto stale_ack = std::move(env.cdp.sent.front());
  env.cdp.sent.clear();
  std::move(stale_ack.done).Run(base::DictValue());
  CHECK(env.cdp.sent.empty());
  c3.Release();

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

void TestClickBatchPolicyAndCleanup() {
  base::OneShotTimer::ClearAll();
  base::TimeTicks::MockNow() = base::TimeTicks();
  ardia::FakeActEnv env;
  ardia::g_env = &env;
  ardia::ActiveFakeActCdp() = &env.cdp;

  content::RenderFrameHost main_rfh;
  main_rfh.token = "MAIN-BATCH-2";
  content::RenderFrameHost child_rfh;
  child_rfh.token = "SUB-1";
  child_rfh.parent = &main_rfh;
  main_rfh.children.push_back(&child_rfh);
  content::WebContents wc;
  wc.main_frame = &main_rfh;
  wc.committed_url = GURL("https://canvas.example/board");
  wc.title = base::UTF8ToUTF16("Board");
  ardia::WatchConsoleOf(&wc);
  ardia::WatchNetworkOf(&wc);
  ardia::RefStore::CreateForWebContents(&wc);

  auto step_once = [&]() {
    CHECK(!env.cdp.sent.empty());
    auto call = std::move(env.cdp.sent.front());
    env.cdp.sent.erase(env.cdp.sent.begin());
    std::move(call.done).Run(base::DictValue());
  };

  ardia::g_shim_refused_frame = &child_rfh;
  ardia::ActArgs blocked_args;
  blocked_args.action = ardia::ActAction::kClickBatch;
  blocked_args.points = {{10.0f, 10.0f}};
  blocked_args.settle = false;
  blocked_args.observe_page = false;
  std::optional<std::string> blocked_err;
  auto c_blocked = ardia::StartActOpCallback(
      &wc, std::move(blocked_args),
      base::BindOnce([](std::optional<std::string>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *out = res.error();
      }, &blocked_err));
  CHECK(blocked_err.has_value());
  CHECK(*blocked_err == "a frame in this tab can't be used");
  CHECK(env.cdp.sent.empty());
  c_blocked.Release();
  ardia::g_shim_refused_frame = nullptr;
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs cancel_args;
  cancel_args.action = ardia::ActAction::kClickBatch;
  cancel_args.batch_mode = ardia::ActBatchMode::kStroke;
  cancel_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}, {90.0f, 40.0f}};
  cancel_args.button = "left";
  cancel_args.modifiers = 8;
  cancel_args.delay_ms = 20;
  cancel_args.settle = false;
  cancel_args.observe_page = false;
  std::optional<std::string> cancel_err;
  auto c_cancel = ardia::StartActOpCallback(
      &wc, std::move(cancel_args),
      base::BindOnce([](std::optional<std::string>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *out = res.error();
      }, &cancel_err));
  step_once();
  step_once();
  step_once();
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(20));
  step_once();
  CHECK(env.cdp.sent.empty());
  c_cancel.RunAndReset();
  CHECK(cancel_err.has_value() && *cancel_err == "cancelled");
  CHECK(env.cdp.sent.size() == 1);
  CHECK(env.cdp.sent[0].method == "Input.dispatchMouseEvent");
  CHECK(*env.cdp.sent[0].params.FindString("type") == "mouseReleased");
  CHECK(env.cdp.sent[0].params.FindDouble("x") == 50.0);
  CHECK(env.cdp.sent[0].params.FindDouble("y") == 25.0);
  CHECK(*env.cdp.sent[0].params.FindString("button") == "left");
  CHECK(env.cdp.sent[0].params.FindInt("clickCount") == 1);
  CHECK(env.cdp.sent[0].params.FindInt("buttons") == 0);
  CHECK(env.cdp.sent[0].params.FindInt("modifiers") == 8);
  env.cdp.sent.clear();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs cdp_err_args;
  cdp_err_args.action = ardia::ActAction::kClickBatch;
  cdp_err_args.batch_mode = ardia::ActBatchMode::kStroke;
  cdp_err_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}, {90.0f, 40.0f}};
  cdp_err_args.button = "left";
  cdp_err_args.settle = false;
  cdp_err_args.observe_page = false;
  std::optional<base::DictValue> cdp_err_out;
  auto c_err = ardia::StartActOpCallback(
      &wc, std::move(cdp_err_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &cdp_err_out));
  step_once();
  step_once();
  step_once();
  CHECK(env.cdp.sent.size() == 1 &&
        *env.cdp.sent[0].params.FindString("type") == "mouseMoved");
  auto fail_move = std::move(env.cdp.sent.front());
  env.cdp.sent.clear();
  std::move(fail_move.done).Run(base::unexpected("target lost"));
  CHECK(cdp_err_out.has_value());
  CHECK(!cdp_err_out->FindBool("ok").value_or(true));
  CHECK(cdp_err_out->FindBool("inputDelivered").value_or(false));
  CHECK(cdp_err_out->FindDict("details")->FindInt("completed") == 1);
  CHECK(env.cdp.sent.size() == 1);
  CHECK(*env.cdp.sent[0].params.FindString("type") == "mouseReleased");
  CHECK(env.cdp.sent[0].params.FindDouble("x") == 50.0);
  CHECK(env.cdp.sent[0].params.FindDouble("y") == 25.0);
  CHECK(env.cdp.sent[0].params.FindInt("buttons") == 0);
  env.cdp.sent.clear();
  c_err.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs mid_policy_args;
  mid_policy_args.action = ardia::ActAction::kClickBatch;
  mid_policy_args.batch_mode = ardia::ActBatchMode::kStroke;
  mid_policy_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}};
  mid_policy_args.delay_ms = 20;
  mid_policy_args.settle = false;
  mid_policy_args.observe_page = false;
  std::optional<std::string> mid_policy_err;
  auto c_pol = ardia::StartActOpCallback(
      &wc, std::move(mid_policy_args),
      base::BindOnce([](std::optional<std::string>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(!res.has_value());
        *out = res.error();
      }, &mid_policy_err));
  step_once();
  step_once();
  step_once();
  CHECK(env.cdp.sent.empty());
  ardia::g_shim_refused_frame = &child_rfh;
  base::OneShotTimer::AdvanceAndRun(base::Milliseconds(20));
  CHECK(mid_policy_err.has_value());
  CHECK(*mid_policy_err == "a frame in this tab can't be used");
  CHECK(env.cdp.sent.empty());
  ardia::g_shim_refused_frame = nullptr;
  c_pol.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs stroke_dlg_args;
  stroke_dlg_args.action = ardia::ActAction::kClickBatch;
  stroke_dlg_args.batch_mode = ardia::ActBatchMode::kStroke;
  stroke_dlg_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}, {90.0f, 40.0f}};
  stroke_dlg_args.settle = false;
  stroke_dlg_args.observe_page = false;
  std::optional<base::DictValue> stroke_dlg_out;
  auto c_dlg = ardia::StartActOpCallback(
      &wc, std::move(stroke_dlg_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &stroke_dlg_out));
  step_once();
  step_once();
  step_once();
  CHECK(env.cdp.sent.size() == 1 &&
        *env.cdp.sent[0].params.FindString("type") == "mouseMoved");
  env.cdp.sent.clear();
  env.cdp.event_sink.Run(
      "Page.javascriptDialogOpening",
      base::DictValue().Set("type", "alert").Set("message", "Stroke alert"),
      "", 0, false);
  CHECK(stroke_dlg_out.has_value());
  CHECK(!stroke_dlg_out->FindBool("ok").value_or(true));
  CHECK(*stroke_dlg_out->FindDict("details")->FindString("reason") ==
        "interrupted by dialog");
  CHECK(env.cdp.sent.empty());
  c_dlg.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs pre_dlg_args;
  pre_dlg_args.action = ardia::ActAction::kClickBatch;
  pre_dlg_args.batch_mode = ardia::ActBatchMode::kClick;
  pre_dlg_args.points = {{12.0f, 14.0f}, {22.0f, 24.0f}};
  pre_dlg_args.settle = true;
  pre_dlg_args.observe_page = false;
  std::optional<base::DictValue> pre_dlg_out;
  auto c_pre_dlg = ardia::StartActOpCallback(
      &wc, std::move(pre_dlg_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &pre_dlg_out));
  CHECK(env.cdp.sent.size() == 1 && env.cdp.sent[0].method == "Page.enable");
  env.cdp.sent.clear();
  env.cdp.event_sink.Run(
      "Page.javascriptDialogOpening",
      base::DictValue().Set("type", "alert").Set("message", "Early alert"),
      "", 0, false);
  CHECK(pre_dlg_out.has_value());
  CHECK(!pre_dlg_out->FindBool("ok").value_or(true));
  CHECK(!pre_dlg_out->FindBool("inputDelivered").value_or(true));
  CHECK(*pre_dlg_out->FindDict("details")->FindString("mode") == "click");
  CHECK(pre_dlg_out->FindDict("details")->FindInt("count") == 2);
  CHECK(pre_dlg_out->FindDict("details")->FindInt("completed") == 0);
  c_pre_dlg.Release();
  base::SequencedTaskRunner::GetCurrentDefault()->Drain();

  ardia::ActArgs rel_err_args;
  rel_err_args.action = ardia::ActAction::kClickBatch;
  rel_err_args.batch_mode = ardia::ActBatchMode::kStroke;
  rel_err_args.points = {{10.0f, 10.0f}, {50.0f, 25.0f}};
  rel_err_args.button = "left";
  rel_err_args.settle = false;
  rel_err_args.observe_page = false;
  std::optional<base::DictValue> rel_err_out;
  auto c_rel_err = ardia::StartActOpCallback(
      &wc, std::move(rel_err_args),
      base::BindOnce([](std::optional<base::DictValue>* out,
                        base::expected<base::DictValue, std::string> res) {
        CHECK(res.has_value());
        *out = std::move(*res);
      }, &rel_err_out));
  step_once();
  step_once();
  step_once();
  step_once();
  CHECK(env.cdp.sent.size() == 1 &&
        *env.cdp.sent[0].params.FindString("type") == "mouseReleased");
  auto fail_release = std::move(env.cdp.sent.front());
  env.cdp.sent.clear();
  std::move(fail_release.done).Run(base::unexpected("transient release error"));
  CHECK(rel_err_out.has_value());
  CHECK(!rel_err_out->FindBool("ok").value_or(true));
  CHECK(env.cdp.sent.size() == 1);
  CHECK(*env.cdp.sent[0].params.FindString("type") == "mouseReleased");
  CHECK(env.cdp.sent[0].params.FindDouble("x") == 50.0);
  CHECK(env.cdp.sent[0].params.FindDouble("y") == 25.0);
  env.cdp.sent.clear();
  c_rel_err.Release();

  base::SequencedTaskRunner::GetCurrentDefault()->Drain();
  base::OneShotTimer::ClearAll();
  ardia::ActiveFakeActCdp() = nullptr;
  ardia::g_env = nullptr;
}

}

int main() {
  TestArgsAndMacClearKeys();
  TestArmedSettleFlowAndBudget();
  TestInputStagesDialogsAndFailures();
  TestClickBatchArgs();
  TestClickBatchExecutionAndDialog();
  TestClickBatchPolicyAndCleanup();
  std::puts("track b act scenarios passed");
  return 0;
}
