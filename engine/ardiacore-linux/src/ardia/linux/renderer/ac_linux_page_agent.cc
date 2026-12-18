#include "ardia/linux/renderer/ac_linux_page_agent.h"

#include <map>
#include <string>
#include <tuple>

#include "ardia/core/ac_page_script_report.h"
#include "ardia/desktop/renderer/favicon_links.h"
#include "ardia/linux/ac_linux_page_messages.h"
#include "ardia/linux/mojom/page.mojom.h"
#include "ardia/linux/page_script.h"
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
#include "third_party/blink/public/common/tokens/tokens.h"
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
#include "v8/include/v8-function.h"
#include "v8/include/v8-exception.h"
#include "v8/include/v8-json.h"
#include "v8/include/v8-object.h"
#include "v8/include/v8-isolate.h"
#include "v8/include/v8-local-handle.h"
#include "v8/include/v8-persistent-handle.h"
#include "v8/include/v8-primitive.h"

namespace blink {
BLINK_EXPORT void SetArdiaSubframeInputHook(void (*hook)(WebLocalFrame*));
}

namespace ardia {

namespace {

constexpr char kArdiaPageWorldPolicy[] = "script-src 'none'; object-src 'none'";

void ConfigureArdiaPageWorld() {
  static bool configured = false;
  if (configured) return;
  configured = true;
  blink::WebIsolatedWorldInfo info;
  info.security_origin = blink::WebSecurityOrigin(url::Origin());
  info.content_security_policy = blink::WebString::FromUtf8(kArdiaPageWorldPolicy);
  info.human_readable_name = blink::WebString::FromUtf8("Ardia");
  info.ignore_untrusted_ui_events = true;
  blink::SetIsolatedWorldInfo(ISOLATED_WORLD_ID_ARDIA_PAGE, info);
}

const blink::WebString& PageScriptSource() {
  static const base::NoDestructor<blink::WebString> source(
      blink::WebString::FromUtf8(base::StrCat({
          "(function(post) {", kFaviconLinks,
          R"((url => post("faviconLinks", JSON.stringify({url}))); return )",
          kArdiaLinuxPageScript, "(post); })"})));
  return *source;
}

const blink::WebURL& PageScriptUrl() {
  static const base::NoDestructor<blink::WebURL> url(GURL("ardia://page-script"));
  return *url;
}

bool FitsUtf8(v8::Isolate* isolate, v8::Local<v8::String> text, size_t limit) {
  return static_cast<size_t>(text->Length()) <= limit && text->Utf8Length(isolate) <= limit;
}

class LinuxPageAgent : public content::RenderFrameObserver,
                       public linux_page::mojom::PageAgent {
 public:
  explicit LinuxPageAgent(content::RenderFrame* frame)
      : content::RenderFrameObserver(frame), registered_frame_(frame) {
    static bool hooked = false;
    if (!hooked) {
      hooked = true;
      blink::SetArdiaSubframeInputHook(&LinuxPageAgent::OnSubframeInput);
    }
    Agents()[frame] = this;
    frame->GetAssociatedInterfaceRegistry()->AddInterface<linux_page::mojom::PageAgent>(
        base::BindRepeating(&LinuxPageAgent::Bind, weak_factory_.GetWeakPtr()));
  }

  ~LinuxPageAgent() override { Agents().erase(registered_frame_); }

  static LinuxPageAgent* For(content::RenderFrame* frame) {
    auto it = Agents().find(frame);
    return it == Agents().end() ? nullptr : it->second;
  }

  void OnDestruct() override { delete this; }

  void DidCommitProvisionalLoad(ui::PageTransition) override {
    Forget();
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (frame && frame->IsOutermostMainFrame()) {
      page_script_.Committed(frame->GetDocument().Token());
      MaybeReportPageScript();
    }
  }

  void WillReleaseScriptContext(v8::Local<v8::Context>, int32_t world_id) override {
    if (world_id == ISOLATED_WORLD_ID_ARDIA_PAGE || world_id == 0) {
      if (std::optional<blink::DocumentToken> reported = page_script_.Released();
          reported && host_.is_bound()) {
        blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
        if (frame && frame->IsOutermostMainFrame() &&
            !frame->GetDocument().IsPrerendering()) {
          host_->NotePageScript(*reported, 0);
        }
      }
      Forget();
    }
  }

  static void OnSubframeInput(blink::WebLocalFrame* web_frame) {
    if (!web_frame) return;
    content::RenderFrame* rf = content::RenderFrame::FromWebFrame(web_frame);
    if (LinuxPageAgent* agent = rf ? LinuxPageAgent::For(rf) : nullptr) {
      agent->EnsureDeferredInstalled();
    }
  }

  void RunAtDocumentStart() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame) return;
    const GURL url = frame->GetDocument().Url();
    if (!url.SchemeIsHTTPOrHTTPS() && !url.SchemeIsFile()) return;
    if (!frame->IsOutermostMainFrame()) {
      LinuxPageAgent* top_agent = LocalTopAgent(frame);
      if (top_agent && top_agent->main_blocks_autoplay_) {
        const std::string top_config = top_agent->subframe_config_;
        const std::string top_peek = top_agent->subframe_peek_config_;
        auto alive = weak_factory_.GetWeakPtr();
        Install();
        if (!alive || receive_.IsEmpty()) return;
        if (!top_config.empty()) {
          Call("config", top_config);
          if (!alive) return;
        }
        if (!top_peek.empty()) {
          Call("peekConfig", top_peek);
        }
        return;
      }
      Forget();
      deferred_subframe_ = true;
      return;
    }
    Install();
  }

  void EnsureDeferredInstalled() {
    if (!deferred_subframe_) return;
    auto alive = weak_factory_.GetWeakPtr();
    auto pending = std::move(pending_calls_);
    pending_calls_.clear();
    deferred_subframe_ = false;
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || frame->IsOutermostMainFrame()) return;
    const GURL url = frame->GetDocument().Url();
    if (!url.SchemeIsHTTPOrHTTPS() && !url.SchemeIsFile()) return;
    std::string top_config;
    std::string top_peek;
    if (!pending.count("config")) {
      if (LinuxPageAgent* top_agent = LocalTopAgent(frame)) {
        top_config = top_agent->subframe_config_;
        if (!pending.count("peekConfig")) {
          top_peek = top_agent->subframe_peek_config_;
        }
      }
    }
    Install();
    if (!alive || receive_.IsEmpty()) return;
    if (!top_config.empty()) {
      Call("config", top_config);
      if (!alive) return;
    }
    if (!top_peek.empty()) {
      Call("peekConfig", top_peek);
      if (!alive) return;
    }
    for (const auto& entry : pending) {
      if (!alive) return;
      Call(entry.first, entry.second);
    }
  }

  static size_t FindJsonValuePos(const std::string& json, const char* key) {
    const std::string needle = std::string("\"") + key + "\"";
    const size_t pos = json.find(needle);
    if (pos == std::string::npos) return std::string::npos;
    const size_t colon = json.find(':', pos + needle.size());
    if (colon == std::string::npos) return std::string::npos;
    return json.find_first_not_of(" \t\r\n", colon + 1);
  }

  static bool HasTrueBoolKey(const std::string& json, const char* key) {
    const size_t value = FindJsonValuePos(json, key);
    return value != std::string::npos && json.compare(value, 4, "true") == 0;
  }

  static bool HasNonNullKey(const std::string& json, const char* key) {
    const size_t value = FindJsonValuePos(json, key);
    return value != std::string::npos && json.compare(value, 4, "null") != 0;
  }

  static std::string DisableBoolKey(std::string json, const char* key) {
    const size_t value = FindJsonValuePos(json, key);
    if (value != std::string::npos && json.compare(value, 4, "true") == 0) {
      json.replace(value, 4, "false");
    }
    return json;
  }

  static bool NeedsImmediateConfigInstall(const std::string& kind,
                                          const std::string& json) {
    if (kind != "config") return false;
    return HasTrueBoolKey(json, "blockAutoplay") ||
           HasNonNullKey(json, "embedInputAgeMs");
  }

  static LinuxPageAgent* LocalTopAgent(blink::WebLocalFrame* frame) {
    blink::WebFrame* top = frame ? frame->Top() : nullptr;
    if (!top || !top->IsWebLocalFrame()) return nullptr;
    content::RenderFrame* top_rf =
        content::RenderFrame::FromWebFrame(top->ToWebLocalFrame());
    return top_rf ? LinuxPageAgent::For(top_rf) : nullptr;
  }

  void Call(const std::string& kind, const std::string& json) override {
    if (!ardiacore::LinuxPageMessageEnvelopeFits(kind, json)) return;
    blink::WebLocalFrame* self_frame = render_frame()->GetWebFrame();
    if (self_frame && self_frame->IsOutermostMainFrame()) {
      if (kind == "config") {
        main_blocks_autoplay_ = HasTrueBoolKey(json, "blockAutoplay");
        subframe_config_ = DisableBoolKey(json, "peekOtherSites");
        subframe_peek_config_.clear();
      } else if (kind == "peekConfig") {
        subframe_peek_config_ = DisableBoolKey(json, "otherSites");
      }
    }
    auto alive = weak_factory_.GetWeakPtr();
    if (deferred_subframe_) {
      if ((kind == "config" || kind == "peekConfig") &&
          !NeedsImmediateConfigInstall(kind, json)) {
        pending_calls_[kind] = json;
        return;
      }
      EnsureDeferredInstalled();
      if (!alive) return;
    }
    if (receive_.IsEmpty()) return;
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::Local<v8::Context> context = context_.Get(isolate);
    if (context.IsEmpty() || frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE) != context) {
      Forget();
      return;
    }
    v8::Context::Scope context_scope(context);
    v8::Local<v8::Value> args[] = {gin::StringToV8(isolate, kind), gin::StringToV8(isolate, json)};
    std::ignore = frame->CallFunctionEvenIfScriptDisabled(receive_.Get(isolate), v8::Undefined(isolate), 2, args);
  }

 private:
  static std::map<content::RenderFrame*, LinuxPageAgent*>& Agents() {
    static base::NoDestructor<std::map<content::RenderFrame*, LinuxPageAgent*>> agents;
    return *agents;
  }

  void Bind(mojo::PendingAssociatedReceiver<linux_page::mojom::PageAgent> receiver) {
    receivers_.Add(this, std::move(receiver));
  }

  void Forget() {
    deferred_subframe_ = false;
    pending_calls_.clear();
    main_blocks_autoplay_ = false;
    subframe_config_.clear();
    subframe_peek_config_.clear();
    receive_.Reset();
    context_.Reset();
    post_weak_factory_.InvalidateWeakPtrs();
  }

  void Install() {
    Forget();
    ConfigureArdiaPageWorld();
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    base::WeakPtr<LinuxPageAgent> alive = weak_factory_.GetWeakPtr();
    v8::Local<v8::Value> install = frame->ExecuteScriptInIsolatedWorldAndReturnValue(
        ISOLATED_WORLD_ID_ARDIA_PAGE,
        blink::WebScriptSource(PageScriptSource(), PageScriptUrl()),
        blink::BackForwardCacheAware::kAllow);
    if (!alive || install.IsEmpty() || !install->IsFunction()) return;
    const int32_t script_id = install.As<v8::Function>()->ScriptId();
    v8::Local<v8::Context> context = frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE);
    if (context.IsEmpty()) return;
    v8::Context::Scope context_scope(context);
    v8::Local<v8::Value> post = gin::CreateFunctionTemplate(
        isolate, base::BindRepeating(&LinuxPageAgent::Post, post_weak_factory_.GetWeakPtr()))
        ->GetFunction(context).ToLocalChecked();
    v8::Local<v8::Value> receive;
    const bool ran = frame->CallFunctionEvenIfScriptDisabled(install.As<v8::Function>(), v8::Undefined(isolate), 1, &post)
                         .ToLocal(&receive);
    if (!alive || !ran || !receive->IsFunction() ||
        frame->GetScriptContextFromWorldId(isolate, ISOLATED_WORLD_ID_ARDIA_PAGE) != context) {
      return;
    }
    receive_.Reset(isolate, receive.As<v8::Function>());
    context_.Reset(isolate, context);
    if (frame->IsOutermostMainFrame()) {
      page_script_.Installed(frame->GetDocument().Token(), script_id);
      MaybeReportPageScript();
    }
  }

  void MaybeReportPageScript() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || !frame->IsOutermostMainFrame()) return;
    blink::WebDocument document = frame->GetDocument();
    if (!page_script_.Ready(document.Token())) return;
    if (document.IsPrerendering()) {
      document.AddPostPrerenderingActivationStep(base::BindOnce(
          &LinuxPageAgent::MaybeReportPageScript, weak_factory_.GetWeakPtr()));
      return;
    }
    if (!host_.is_bound()) {
      render_frame()->GetRemoteAssociatedInterfaces()->GetInterface(&host_);
    }
    auto [reported, script_id] = page_script_.Take();
    host_->NotePageScript(reported, script_id);
  }

  void Post(gin::Arguments* args) {
    v8::Isolate* isolate = args->isolate();
    v8::Local<v8::Value> kind_value;
    if (!args->GetNext(&kind_value) || !kind_value->IsString() ||
        !FitsUtf8(isolate, kind_value.As<v8::String>(), ardiacore::kLinuxPageMessageKindMax)) {
      return;
    }
    const std::string kind = gin::V8ToString(isolate, kind_value);
    std::string json = "null";
    v8::Local<v8::Value> value;
    if (args->GetNext(&value) && value->IsString() && kind == "nowPlaying") {
      if (!FitsUtf8(isolate, value.As<v8::String>(), ardiacore::kLinuxNowPlayingBytesMax)) return;
      json = NowPlayingReport(isolate, value.As<v8::String>());
    } else if (!value.IsEmpty() && value->IsString()) {
      if (!FitsUtf8(isolate, value.As<v8::String>(), ardiacore::kLinuxPageMessageBytesMax)) return;
      json = gin::V8ToString(isolate, value);
    }
    if (!ardiacore::LinuxPageMessageKindOf(kind)) return;
    if (!host_.is_bound()) render_frame()->GetRemoteAssociatedInterfaces()->GetInterface(&host_);
    host_->Post(kind, json);
  }

  static std::string NowPlayingReport(v8::Isolate* isolate, v8::Local<v8::String> json) {
    v8::TryCatch try_catch(isolate);
    v8::Local<v8::Context> context = isolate->GetCurrentContext();
    v8::Local<v8::Value> parsed;
    if (context.IsEmpty() || !v8::JSON::Parse(context, json).ToLocal(&parsed) || !parsed->IsObject())
      return ardiacore::LinuxNowPlayingReport(false, false, "");
    v8::Local<v8::Object> state = parsed.As<v8::Object>();
    v8::Local<v8::Value> has_video;
    v8::Local<v8::Value> playback_state;
    const bool video = state->Get(context, gin::StringToV8(isolate, "hasVideo")).ToLocal(&has_video) && has_video->IsTrue();
    std::string playback;
    if (state->Get(context, gin::StringToV8(isolate, "playbackState")).ToLocal(&playback_state) &&
        playback_state->IsString() && playback_state.As<v8::String>()->Length() <= 8) {
      playback = gin::V8ToString(isolate, playback_state);
    }
    return ardiacore::LinuxNowPlayingReport(true, video, playback);
  }

  mojo::AssociatedReceiverSet<linux_page::mojom::PageAgent> receivers_;
  mojo::AssociatedRemote<linux_page::mojom::PageHost> host_;
  v8::Global<v8::Function> receive_;
  v8::Global<v8::Context> context_;
  ardiacore::PageScriptReport<blink::DocumentToken> page_script_;
  bool deferred_subframe_ = false;
  std::map<std::string, std::string> pending_calls_;
  bool main_blocks_autoplay_ = false;
  std::string subframe_config_;
  std::string subframe_peek_config_;
  raw_ptr<content::RenderFrame> registered_frame_;
  base::WeakPtrFactory<LinuxPageAgent> post_weak_factory_{this};
  base::WeakPtrFactory<LinuxPageAgent> weak_factory_{this};
};

}

void CreateLinuxPageAgent(content::RenderFrame* frame) {
  new LinuxPageAgent(frame);
}

void RunLinuxPageAgentAtDocumentStart(content::RenderFrame* frame) {
  if (LinuxPageAgent* agent = LinuxPageAgent::For(frame)) agent->RunAtDocumentStart();
}

}
