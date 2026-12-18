#include "ardia/win/renderer/win_page_agent.h"

#include <map>
#include <string>
#include <tuple>
#include <utility>

#include "ardia/desktop/renderer/favicon_links.h"
#include "ardia/win/mojom/page_links.mojom.h"
#include "ardia/win/page_links_internal.h"
#include "ardia/win/page_links_script.h"
#include "ardia/win/page_theme_script.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/strings/strcat.h"
#include "chrome/common/chrome_isolated_world_ids.h"
#include "content/public/renderer/render_frame.h"
#include "content/public/renderer/render_frame_observer.h"
#include "gin/arguments.h"
#include "gin/converter.h"
#include "gin/function_template.h"
#include "mojo/public/cpp/bindings/associated_receiver_set.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_provider.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "third_party/blink/public/platform/scheduler/web_agent_group_scheduler.h"
#include "third_party/blink/public/platform/web_isolated_world_info.h"
#include "third_party/blink/public/platform/web_security_origin.h"
#include "third_party/blink/public/platform/web_string.h"
#include "third_party/blink/public/platform/web_url.h"
#include "third_party/blink/public/web/web_document.h"
#include "third_party/blink/public/web/web_local_frame.h"
#include "third_party/blink/public/web/web_script_source.h"
#include "url/gurl.h"
#include "url/origin.h"
#include "v8/include/v8-context.h"
#include "v8/include/v8-exception.h"
#include "v8/include/v8-function.h"
#include "v8/include/v8-isolate.h"
#include "v8/include/v8-json.h"
#include "v8/include/v8-local-handle.h"
#include "v8/include/v8-object.h"
#include "v8/include/v8-persistent-handle.h"
#include "v8/include/v8-primitive.h"

namespace blink {
BLINK_EXPORT void SetArdiaSubframeInputHook(void (*hook)(WebLocalFrame*));
}

namespace ardia_win {

namespace {

void ConfigureArdiaPageWorld() {
  static bool configured = false;
  if (configured) return;
  configured = true;
  blink::WebIsolatedWorldInfo info;
  info.security_origin = blink::WebSecurityOrigin(url::Origin());
  info.content_security_policy =
      blink::WebString::FromUtf8("script-src 'none'; object-src 'none'");
  info.human_readable_name = blink::WebString::FromUtf8(links::kWorld);
  info.ignore_untrusted_ui_events = true;
  blink::SetIsolatedWorldInfo(ISOLATED_WORLD_ID_ARDIA_PAGE, info);
}

v8::Local<v8::Function> Lookup(v8::Isolate* isolate,
                               v8::Local<v8::Context> context,
                               const char* object,
                               const char* method) {
  v8::Local<v8::Value> api;
  v8::Local<v8::Value> function;
  if (!context->Global()->Get(context, gin::StringToV8(isolate, object)).ToLocal(&api) ||
      !api->IsObject() ||
      !api.As<v8::Object>()->Get(context, gin::StringToV8(isolate, method)).ToLocal(&function) ||
      !function->IsFunction()) {
    return {};
  }
  return function.As<v8::Function>();
}

class WinPageAgent : public content::RenderFrameObserver,
                     public mojom::PageLinksAgent {
 public:
  explicit WinPageAgent(content::RenderFrame* frame)
      : content::RenderFrameObserver(frame), registered_frame_(frame) {
    Agents()[frame] = this;
    frame->GetAssociatedInterfaceRegistry()->AddInterface<mojom::PageLinksAgent>(
        base::BindRepeating(&WinPageAgent::Bind, weak_factory_.GetWeakPtr()));
  }

  ~WinPageAgent() override { Agents().erase(registered_frame_); }

  static WinPageAgent* For(content::RenderFrame* frame) {
    auto it = Agents().find(frame);
    return it == Agents().end() ? nullptr : it->second;
  }

  void OnDestruct() override { delete this; }

  void ClearSubframePendingConfig() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || !frame->IsOutermostMainFrame()) {
      pending_config_json_.clear();
    }
  }

  void DidCommitProvisionalLoad(ui::PageTransition) override {
    ClearSubframePendingConfig();
    Forget();
  }

  void WillReleaseScriptContext(v8::Local<v8::Context>, int32_t world_id) override {
    if (world_id == ISOLATED_WORLD_ID_ARDIA_PAGE || world_id == 0) {
      ClearSubframePendingConfig();
      Forget();
    }
  }

  static void PrepareSubframe(blink::WebLocalFrame* web_frame) {
    if (!web_frame) return;
    blink::WebFrame* top = web_frame->Top();
    if (!top || !top->IsWebLocalFrame()) return;
    content::RenderFrame* rf = content::RenderFrame::FromWebFrame(web_frame);
    WinPageAgent* agent = rf ? WinPageAgent::For(rf) : nullptr;
    if (!agent || agent->IsInstalledForCurrentContext() || !agent->Scriptable()) {
      return;
    }
    content::RenderFrame* top_rf =
        content::RenderFrame::FromWebFrame(top->ToWebLocalFrame());
    WinPageAgent* top_agent = top_rf ? WinPageAgent::For(top_rf) : nullptr;
    std::string cfg = agent->pending_config_json_;
    if (cfg.empty() && top_agent) {
      cfg = top_agent->pending_config_json_;
    }
    if (cfg.empty() && (!top_agent || top_agent->context_.IsEmpty())) return;
    auto alive = agent->weak_factory_.GetWeakPtr();
    agent->Install(true);
    if (!alive || agent->context_.IsEmpty()) return;
    if (!cfg.empty()) agent->Call(agent->config_fn_, &cfg);
  }

  void RunAtDocumentStart() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || !frame->IsOutermostMainFrame()) return;
    if (!IsInstalledForCurrentContext() && Scriptable()) Install(true);
  }

  void Configure(const std::string& json) override {
    if (json.size() <= links::kLongestMessage) {
      pending_config_json_ = json;
    }
    Call(config_fn_, &json);
  }

  void Sync(const std::string& json, bool rebind) override {
    auto alive = weak_factory_.GetWeakPtr();
    if (rebind) host_.reset();
    if (json.size() <= links::kLongestMessage) {
      pending_config_json_ = json;
    }
    const bool had_context = IsInstalledForCurrentContext();
    if (!had_context) {
      blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
      if (!frame || !frame->IsOutermostMainFrame() || !Scriptable()) return;
      Install(false);
      if (!alive || context_.IsEmpty()) return;
    }
    Configure(json);
    if (!alive || context_.IsEmpty()) return;
    NotifyReady(false);
    if (had_context && !resend_fn_.IsEmpty() && !Prerendering()) {
      Call(resend_fn_, nullptr);
    }
  }

  void ResampleTheme() override { Call(resample_fn_, nullptr); }

  void Refuse(const std::string& json) override { Call(refused_fn_, &json); }

 private:
  static std::map<content::RenderFrame*, WinPageAgent*>& Agents() {
    static base::NoDestructor<std::map<content::RenderFrame*, WinPageAgent*>> agents;
    return *agents;
  }

  void Bind(mojo::PendingAssociatedReceiver<mojom::PageLinksAgent> receiver) {
    receivers_.Add(this, std::move(receiver));
  }

  mojom::PageLinksHost* GetHost() {
    if (!host_.is_bound()) {
      render_frame()->GetRemoteAssociatedInterfaces()->GetInterface(&host_);
    }
    return host_.get();
  }

  bool Prerendering() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    return !frame || frame->GetDocument().IsPrerendering();
  }

  void NotifyReady(bool need_config) {
    if (context_.IsEmpty()) return;
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) return;
    blink::WebDocument document = frame->GetDocument();
    if (document.IsPrerendering()) {
      document.AddPostPrerenderingActivationStep(base::BindOnce(
          &WinPageAgent::NotifyReady, post_weak_factory_.GetWeakPtr(), need_config));
      return;
    }
    GetHost()->Ready(need_config);
  }

  bool Scriptable() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) return false;
    const GURL url = frame->GetDocument().Url();
    return url.SchemeIsHTTPOrHTTPS() || url.SchemeIsFile();
  }

  void Forget() {
    config_fn_.Reset();
    refused_fn_.Reset();
    resample_fn_.Reset();
    resend_fn_.Reset();
    context_.Reset();
    post_weak_factory_.InvalidateWeakPtrs();
  }

  bool IsInstalledForCurrentContext() {
    if (context_.IsEmpty()) return false;
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) {
      Forget();
      return false;
    }
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    if (frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE) !=
        context_.Get(isolate)) {
      ClearSubframePendingConfig();
      Forget();
      return false;
    }
    return true;
  }

  void Install(bool notify_ready) {
    Forget();
    ConfigureArdiaPageWorld();
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) return;
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::TryCatch try_catch(isolate);
    auto alive = weak_factory_.GetWeakPtr();
    static const base::NoDestructor<blink::WebString> links_script(
        blink::WebString::FromUtf8(kLinkScript));
    static const base::NoDestructor<blink::WebURL> links_url(GURL("ardia://page-links"));
    std::ignore = frame->ExecuteScriptInIsolatedWorldAndReturnValue(
        ISOLATED_WORLD_ID_ARDIA_PAGE, blink::WebScriptSource(*links_script, *links_url),
        blink::BackForwardCacheAware::kAllow);
    if (!alive) return;
    v8::Local<v8::Context> context =
        frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE);
    if (context.IsEmpty()) return;
    v8::Context::Scope context_scope(context);
    v8::Local<v8::Function> send;
    if (!gin::CreateFunctionTemplate(
             isolate, base::BindRepeating(&WinPageAgent::SendFromJS,
                                          post_weak_factory_.GetWeakPtr()))
             ->GetFunction(context).ToLocal(&send) ||
        !context->Global()->Set(context, gin::StringToV8(isolate, links::kBinding), send)
             .FromMaybe(false)) {
      return;
    }
    if (frame->IsOutermostMainFrame()) {
      static const base::NoDestructor<blink::WebString> theme_script(
          blink::WebString::FromUtf8(base::StrCat({
              kThemeScript, ";", ardia::kFaviconLinks,
              R"((url => globalThis.ardiaPeekSend(JSON.stringify({kind:"faviconLinks", data:{url}})));)"})));
      static const base::NoDestructor<blink::WebURL> theme_url(GURL("ardia://page-theme"));
      std::ignore = frame->ExecuteScriptInIsolatedWorldAndReturnValue(
          ISOLATED_WORLD_ID_ARDIA_PAGE, blink::WebScriptSource(*theme_script, *theme_url),
          blink::BackForwardCacheAware::kAllow);
      if (!alive || frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE) != context) {
        return;
      }
      resample_fn_.Reset(isolate, Lookup(isolate, context, "ardiaTheme", "resample"));
      resend_fn_.Reset(isolate, Lookup(isolate, context, "ardiaTheme", "resend"));
    }
    v8::Local<v8::Function> config = Lookup(isolate, context, "ardiaPeek", "config");
    v8::Local<v8::Function> refused = Lookup(isolate, context, "ardiaPeek", "refused");
    if (config.IsEmpty() || refused.IsEmpty()) {
      Forget();
      return;
    }
    config_fn_.Reset(isolate, config);
    refused_fn_.Reset(isolate, refused);
    context_.Reset(isolate, context);
    if (notify_ready) NotifyReady(true);
  }

  void Call(const v8::Global<v8::Function>& function, const std::string* json) {
    if ((json && json->size() > links::kLongestMessage) || function.IsEmpty() ||
        !IsInstalledForCurrentContext()) {
      return;
    }
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) return;
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::Local<v8::Context> context = context_.Get(isolate);
    v8::Context::Scope context_scope(context);
    v8::TryCatch try_catch(isolate);
    v8::Local<v8::Value> parsed;
    if (json && !v8::JSON::Parse(context, gin::StringToV8(isolate, *json)).ToLocal(&parsed)) {
      return;
    }
    std::ignore = frame->CallFunctionEvenIfScriptDisabled(
        function.Get(isolate), v8::Undefined(isolate), json ? 1 : 0,
        json ? &parsed : nullptr);
  }

  void SendFromJS(gin::Arguments* args) {
    if (Prerendering()) return;
    v8::Isolate* isolate = args->isolate();
    v8::Local<v8::Value> value;
    if (!args->GetNext(&value) || !value->IsString()) return;
    v8::Local<v8::String> text = value.As<v8::String>();
    if (static_cast<size_t>(text->Length()) > links::kLongestMessage ||
        text->Utf8Length(isolate) > links::kLongestMessage) {
      return;
    }
    GetHost()->Send(gin::V8ToString(isolate, value));
  }

  mojo::AssociatedReceiverSet<mojom::PageLinksAgent> receivers_;
  mojo::AssociatedRemote<mojom::PageLinksHost> host_;
  v8::Global<v8::Function> config_fn_;
  v8::Global<v8::Function> refused_fn_;
  v8::Global<v8::Function> resample_fn_;
  v8::Global<v8::Function> resend_fn_;
  v8::Global<v8::Context> context_;
  std::string pending_config_json_;
  raw_ptr<content::RenderFrame> registered_frame_;
  base::WeakPtrFactory<WinPageAgent> post_weak_factory_{this};
  base::WeakPtrFactory<WinPageAgent> weak_factory_{this};
};

}

void CreateWinPageAgent(content::RenderFrame* frame) {
  static bool hooked = false;
  if (!hooked) {
    hooked = true;
    blink::SetArdiaSubframeInputHook(&WinPageAgent::PrepareSubframe);
  }
  new WinPageAgent(frame);
}

void RunWinPageAgentAtDocumentStart(content::RenderFrame* frame) {
  if (WinPageAgent* agent = WinPageAgent::For(frame)) agent->RunAtDocumentStart();
}

}
