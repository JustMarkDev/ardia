#include "ardia/core/renderer/ac_content_renderer_client.h"

#include <algorithm>
#include <map>
#include <optional>
#include <string>
#include <tuple>
#include <utility>

#include "base/containers/span.h"
#include "base/functional/bind.h"
#include "base/memory/raw_ptr.h"
#include "base/memory/weak_ptr.h"
#include "base/no_destructor.h"
#include "base/values.h"
#include "chrome/common/chrome_isolated_world_ids.h"
#include "content/public/common/isolated_world_ids.h"
#include "content/public/renderer/render_frame.h"
#include "content/public/renderer/render_frame_observer.h"
#include "content/public/renderer/render_thread.h"
#include "gin/arguments.h"
#include "gin/converter.h"
#include "gin/function_template.h"
#include "mojo/public/cpp/bindings/associated_receiver.h"
#include "mojo/public/cpp/bindings/associated_receiver_set.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "ardia/core/ac_page_limits.h"
#include "ardia/core/ac_page_script_report.h"
#include "ardia/core/ac_prerender_posts.h"
#include "ardia/core/renderer/ac_render_thread_observer.h"
#include "ardia/core/mojom/ardiacore.mojom.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_provider.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "third_party/blink/public/common/tokens/tokens.h"
#include "third_party/blink/public/platform/scheduler/web_agent_group_scheduler.h"
#include "third_party/blink/public/platform/web_string.h"
#include "third_party/blink/public/platform/web_url.h"
#include "third_party/blink/public/web/web_document.h"
#include "third_party/blink/public/web/web_document_loader.h"
#include "third_party/blink/public/web/web_local_frame.h"
#include "third_party/blink/public/web/web_node.h"
#include "third_party/blink/public/mojom/frame/user_activation_notification_type.mojom.h"
#include "third_party/blink/public/mojom/script/script_evaluation_params.mojom.h"
#include "third_party/blink/public/web/web_script_execution_callback.h"
#include "third_party/blink/public/web/web_script_source.h"
#include "url/gurl.h"
#include "v8/include/v8-context.h"
#include "v8/include/v8-function.h"
#include "v8/include/v8-isolate.h"
#include "v8/include/v8-local-handle.h"
#include "v8/include/v8-persistent-handle.h"
#include "v8/include/v8-primitive.h"

namespace blink {
BLINK_EXPORT bool ArdiaAllowsPageWindowDrag(const WebNode& hit,
                                            int app_script_id,
                                            double x,
                                            double y);
}

namespace ardiacore {

namespace {

constexpr char kPictureInPictureCandidates[] =
    "const videos = [...document.querySelectorAll('video')].filter((v) => "
    "v.readyState > 0 && v.clientWidth * v.clientHeight > 0);";

constexpr char kHasPictureInPictureCandidateScript[] =
    "return videos.length > 0;";

constexpr char kPictureInPictureForUserScript[] =
    "videos.sort((a, b) => (b.paused ? 0 : 1) - (a.paused ? 0 : 1) || "
    "b.clientWidth * b.clientHeight - a.clientWidth * a.clientHeight);"
    "if (!videos.length) return false;"
    "if (document.pictureInPictureElement === videos[0]) return true;"
    "return videos[0].requestPictureInPicture().then(() => true, () => false);";

std::string PictureInPictureScript(const char* body) {
  return std::string("(() => {") + kPictureInPictureCandidates + body + "})()";
}

bool FitsUtf8(v8::Isolate* isolate, v8::Local<v8::String> text, size_t limit) {
  return static_cast<size_t>(text->Length()) <= limit &&
         text->Utf8Length(isolate) <= limit;
}

blink::WebScriptSource Source(const std::string& code, const char* url) {
  return blink::WebScriptSource(blink::WebString::FromUtf8(code),
                                blink::WebURL(GURL(url)));
}

class ACPageObserver : public content::RenderFrameObserver,
                       public mojom::ACPage {
 public:
  explicit ACPageObserver(content::RenderFrame* frame)
      : content::RenderFrameObserver(frame), registered_frame_(frame) {
    Observers()[frame] = this;
    frame->GetAssociatedInterfaceRegistry()->AddInterface<mojom::ACPage>(
        base::BindRepeating(&ACPageObserver::BindPage,
                            weak_factory_.GetWeakPtr()));
  }

  ~ACPageObserver() override {
    Observers().erase(registered_frame_);
    AnswerAll();
  }

  void OnDestruct() override { delete this; }

  void DidCommitProvisionalLoad(ui::PageTransition transition) override {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || !frame->IsOutermostMainFrame()) {
      return;
    }
    page_script_.Committed(frame->GetDocument().Token());
    MaybeReportPageScript();
  }

  void DidCreateScriptContext(v8::Local<v8::Context> context,
                              int32_t world_id) override {
    if (world_id != content::ISOLATED_WORLD_ID_GLOBAL) {
      return;
    }
    if (!page_color_.empty() && IsMainErrorDocument()) {
      render_frame()->GetWebFrame()->ExecuteScript(
          Source(PageColorScript(), "ardia://page-color"));
    }
    if (render_frame()->GetWebFrame()->Parent() || IsWebDocument()) {
      InstallPageScript(context);
      return;
    }
    receive_.Reset();
    receive_context_.Reset();
    installed_for_web_ = false;
  }

  static ACPageObserver* For(content::RenderFrame* frame) {
    auto it = Observers().find(frame);
    return it == Observers().end() ? nullptr : it->second;
  }

  void RunAtDocumentStart() {
    if (!CanInstallPageScript() || !IsWebDocument()) {
      return;
    }
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::HandleScope handle_scope(frame->GetAgentGroupScheduler()->Isolate());
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    v8::Local<v8::Context> context = frame->MainWorldScriptContext();
    if (alive && !context.IsEmpty()) {
      InstallPageScript(context);
    }
  }

  bool IsWebDocument() {
    const blink::WebURL url = render_frame()->GetWebFrame()->GetDocument().Url();
    return url.ProtocolIs("http") || url.ProtocolIs("https") ||
           url.ProtocolIs("file");
  }

  bool CanInstallPageScript() const {
    return !installing_ && !installed_for_web_ &&
           !ACRenderThreadObserver::PageScript().code.IsEmpty();
  }

  void InstallPageScript(v8::Local<v8::Context> context) {
    if (!CanInstallPageScript()) {
      return;
    }
    installing_ = true;
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    RunPageScript(context);
    if (alive) {
      installing_ = false;
    }
  }

  void RunPageScript(v8::Local<v8::Context> context) {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::Context::Scope context_scope(context);
    receive_.Reset();
    installed_for_web_ = IsWebDocument();
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    v8::Local<v8::Value> install =
        frame->ExecuteScriptAndReturnValue(ACRenderThreadObserver::PageScript());
    if (!alive || install.IsEmpty() || !install->IsFunction()) {
      return;
    }
    const int script_id = install.As<v8::Function>()->ScriptId();
    v8::Local<v8::Value> post = PostFunction(isolate, context, std::nullopt);
    v8::Local<v8::Value> receive;
    const bool ran = frame
                         ->CallFunctionEvenIfScriptDisabled(
                             install.As<v8::Function>(), v8::Undefined(isolate),
                             1, &post)
                         .ToLocal(&receive);
    if (!alive || !ran || !receive->IsFunction() ||
        frame->MainWorldScriptContext() != context) {
      return;
    }
    page_script_id_ = script_id;
    receive_.Reset(isolate, receive.As<v8::Function>());
    receive_context_.Reset(isolate, context);
    if (installed_for_web_ && frame->IsOutermostMainFrame()) {
      page_script_.Installed(frame->GetDocument().Token(), script_id);
      MaybeReportPageScript();
    }
  }

  void WillReleaseScriptContext(v8::Local<v8::Context> context,
                                int32_t world_id) override {
    if (world_id != content::ISOLATED_WORLD_ID_GLOBAL) {
      return;
    }
    if (std::optional<blink::DocumentToken> reported =
            page_script_.Released();
        reported && host_.is_bound()) {
      blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
      if (frame && frame->IsOutermostMainFrame() &&
          !frame->GetDocument().IsPrerendering()) {
        host_->NotePageScript(*reported, 0);
      }
    }
    receive_.Reset();
    receive_context_.Reset();
    page_script_id_ = -1;
    installed_for_web_ = false;
    AnswerAll();
  }

  void CallPage(const std::string& kind, const std::string& json) override {
    if (receive_.IsEmpty()) {
      return;
    }
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::Local<v8::Context> context = receive_context_.Get(isolate);
    v8::Context::Scope context_scope(context);
    v8::Local<v8::Value> args[] = {gin::StringToV8(isolate, kind),
                                   gin::StringToV8(isolate, json)};
    std::ignore = frame->CallFunctionEvenIfScriptDisabled(
        receive_.Get(isolate), v8::Undefined(isolate), 2, args);
  }

  void PageWindowDragHit(const std::string& hit_test,
                         PageWindowDragHitCallback reply) override {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame->IsOutermostMainFrame() ||
        !GURL(frame->GetDocument().Url()).SchemeIsHTTPOrHTTPS()) {
      std::move(reply).Run(false);
      return;
    }
    auto* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope scope(isolate);
    auto alive = weak_factory_.GetWeakPtr();
    auto hit = frame->ExecuteScriptInIsolatedWorldAndReturnValue(
        ISOLATED_WORLD_ID_CHROME_INTERNAL,
        Source(hit_test, "ardia://page-window-drag"),
        blink::BackForwardCacheAware::kAllow);
    if (!alive || hit.IsEmpty() || !hit->IsArray()) {
      std::move(reply).Run(false);
      return;
    }
    auto location = hit.As<v8::Array>();
    v8::Local<v8::Context> context;
    v8::Local<v8::Value> target, x, y;
    const bool valid = location->Length() == 3 &&
                       location->GetCreationContext(isolate).ToLocal(&context) &&
                       location->Get(context, 0).ToLocal(&target) &&
                       location->Get(context, 1).ToLocal(&x) && x->IsNumber() &&
                       location->Get(context, 2).ToLocal(&y) && y->IsNumber();
    std::move(reply).Run(
        valid && alive &&
        blink::ArdiaAllowsPageWindowDrag(
            blink::WebNode::FromV8Value(isolate, target), page_script_id_,
            x.As<v8::Number>()->Value(), y.As<v8::Number>()->Value()));
  }

  void Execute(const std::string& code) override {
    render_frame()->GetWebFrame()->ExecuteScript(
        Source(code, "ardia://execute"));
  }

  bool HasPictureInPictureCandidate(blink::WebLocalFrame* frame) {
    v8::HandleScope handle_scope(frame->GetAgentGroupScheduler()->Isolate());
    v8::Local<v8::Value> found = frame->ExecuteScriptInIsolatedWorldAndReturnValue(
        ISOLATED_WORLD_ID_CHROME_INTERNAL,
        Source(PictureInPictureScript(kHasPictureInPictureCandidateScript),
               "ardia://picture-in-picture-candidate"),
        blink::BackForwardCacheAware::kAllow);
    return !found.IsEmpty() && found->IsTrue();
  }

  void PictureInPictureDocument(
      PictureInPictureDocumentCallback callback) override {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    const std::string document = frame->GetDocument().Token().ToString();
    if (!frame->IsOutermostMainFrame() || !HasPictureInPictureCandidate(frame) ||
        !alive || frame->GetDocument().Token().ToString() != document) {
      std::move(callback).Run(std::nullopt);
      return;
    }
    std::move(callback).Run(document);
  }

  void EnterPictureInPictureForUser(
      const std::string& document,
      EnterPictureInPictureForUserCallback callback) override {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    if (!frame->IsOutermostMainFrame() ||
        frame->GetDocument().Token().ToString() != document ||
        !HasPictureInPictureCandidate(frame) || !alive ||
        frame->GetDocument().Token().ToString() != document) {
      std::move(callback).Run(false);
      return;
    }
    v8::HandleScope handle_scope(frame->GetAgentGroupScheduler()->Isolate());
    const std::string script =
        PictureInPictureScript(kPictureInPictureForUserScript);
    const blink::WebScriptSource source =
        Source(script, "ardia://picture-in-picture-for-user");
    frame->NotifyUserActivation(
        blink::mojom::UserActivationNotificationType::kInteraction);
    frame->RequestExecuteScript(
        ISOLATED_WORLD_ID_CHROME_INTERNAL, base::span_from_ref(source),
        blink::mojom::UserActivationOption::kDoNotActivate,
        blink::mojom::EvaluationTiming::kSynchronous,
        blink::mojom::LoadEventBlockingOption::kDoNotBlock,
        base::BindOnce(
            [](EnterPictureInPictureForUserCallback callback,
               std::optional<base::Value> result, base::TimeTicks) {
              std::move(callback).Run(result && result->is_bool() &&
                                      result->GetBool());
            },
            std::move(callback)),
        blink::BackForwardCacheAware::kAllow,
        blink::mojom::WantResultOption::kWantResult,
        blink::mojom::PromiseResultOption::kAwait, blink::WebString());
    if (alive) {
      frame->ConsumeTransientUserActivation();
    }
  }

  void Evaluate(const std::string& code, EvaluateCallback callback) override {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    v8::Isolate* isolate = frame->GetAgentGroupScheduler()->Isolate();
    v8::HandleScope handle_scope(isolate);
    v8::Local<v8::Context> context = frame->MainWorldScriptContext();
    if (context.IsEmpty()) {
      std::move(callback).Run(std::nullopt);
      return;
    }
    v8::Context::Scope context_scope(context);
    v8::Local<v8::Value> fn = frame->ExecuteScriptAndReturnValue(
        Source("(function(post){'use strict';\n" + code + "\n})",
               "ardia://evaluate"));
    if (fn.IsEmpty() || !fn->IsFunction()) {
      std::move(callback).Run(std::nullopt);
      return;
    }
    const int id = ++last_evaluation_;
    evaluations_[id] = std::move(callback);
    v8::Local<v8::Value> post = PostFunction(isolate, context, id);
    v8::Local<v8::Value> result;
    base::WeakPtr<ACPageObserver> alive = weak_factory_.GetWeakPtr();
    const bool ran = frame
                         ->CallFunctionEvenIfScriptDisabled(
                             fn.As<v8::Function>(), v8::Undefined(isolate), 1,
                             &post)
                         .ToLocal(&result);
    if (alive && !ran) {
      Answer(id, std::nullopt);
    }
  }

  void SetPageColor(const std::string& color) override {
    const bool valid = color.size() <= 16 &&
                       std::all_of(color.begin(), color.end(), [](char c) {
                         return c >= 'a' && c <= 'z';
                       });
    const std::string next = valid ? color : std::string();
    if (next == page_color_) {
      return;
    }
    page_color_ = next;
    if (IsMainErrorDocument()) {
      render_frame()->GetWebFrame()->ExecuteScript(
          Source(PageColorScript(), "ardia://page-color"));
    }
  }

 private:
  static std::map<content::RenderFrame*, ACPageObserver*>& Observers() {
    static base::NoDestructor<std::map<content::RenderFrame*, ACPageObserver*>>
        observers;
    return *observers;
  }

  bool IsMainErrorDocument() {
    if (!render_frame()->IsMainFrame()) {
      return false;
    }
    blink::WebDocumentLoader* loader =
        render_frame()->GetWebFrame()->GetDocumentLoader();
    return loader && loader->HasUnreachableURL();
  }

  std::string PageColorScript() const {
    const std::string set =
        page_color_.empty()
            ? std::string("delete window.ardiaPageColor;")
            : "window.ardiaPageColor = \"" + page_color_ + "\";";
    return set + " window.dispatchEvent(new Event(\"ardiapagecolor\"));";
  }

  void BindPage(mojo::PendingAssociatedReceiver<mojom::ACPage> receiver) {
    page_receivers_.Add(this, std::move(receiver));
  }

  v8::Local<v8::Value> PostFunction(v8::Isolate* isolate,
                                    v8::Local<v8::Context> context,
                                    std::optional<int> evaluation) {
    return gin::CreateFunctionTemplate(
               isolate, base::BindRepeating(&ACPageObserver::Post,
                                            weak_factory_.GetWeakPtr(),
                                            evaluation))
        ->GetFunction(context)
        .ToLocalChecked();
  }

  void Post(std::optional<int> evaluation, gin::Arguments* args) {
    v8::Isolate* isolate = args->isolate();
    v8::Local<v8::Value> kind_value;
    if (!args->GetNext(&kind_value) || !kind_value->IsString() ||
        !FitsUtf8(isolate, kind_value.As<v8::String>(), kMaxPageMessageKind)) {
      return;
    }
    const std::string kind = gin::V8ToString(isolate, kind_value);
    const bool result = evaluation && kind == "result";
    const size_t limit =
        result ? kMaxEvaluationResultBytes : MaxPageMessageBytes(kind);
    std::string json = "null";
    v8::Local<v8::Value> value;
    if (args->GetNext(&value) && value->IsString()) {
      if (!FitsUtf8(isolate, value.As<v8::String>(), limit)) {
        if (result) {
          Answer(*evaluation, std::nullopt);
        }
        return;
      }
      json = gin::V8ToString(isolate, value);
    }
    if (result) {
      Answer(*evaluation, std::move(json));
      return;
    }
    blink::WebDocument document = render_frame()->GetWebFrame()->GetDocument();
    switch (prerender_posts_.Take(document.Token(), document.IsPrerendering(),
                                  kind, json)) {
      case PrerenderPosts<blink::DocumentToken>::Verdict::kSend:
        SendToHost(kind, json);
        return;
      case PrerenderPosts<blink::DocumentToken>::Verdict::kHold:
        return;
      case PrerenderPosts<blink::DocumentToken>::Verdict::kHoldUntilActivated:
        document.AddPostPrerenderingActivationStep(base::BindOnce(
            &ACPageObserver::SendPrerenderPosts, weak_factory_.GetWeakPtr(),
            document.Token()));
        return;
    }
  }

  void SendToHost(const std::string& kind, const std::string& json) {
    if (!host_.is_bound()) {
      render_frame()->GetRemoteAssociatedInterfaces()->GetInterface(&host_);
    }
    host_->Post(kind, json);
  }

  void SendPrerenderPosts(blink::DocumentToken document) {
    for (const auto& [kind, json] : prerender_posts_.Release(document)) {
      SendToHost(kind, json);
    }
  }

  void MaybeReportPageScript() {
    blink::WebLocalFrame* frame = render_frame()->GetWebFrame();
    if (!frame || !frame->IsOutermostMainFrame()) {
      return;
    }
    blink::WebDocument document = frame->GetDocument();
    if (!page_script_.Ready(document.Token())) {
      return;
    }
    if (document.IsPrerendering()) {
      document.AddPostPrerenderingActivationStep(
          base::BindOnce(&ACPageObserver::MaybeReportPageScript,
                         weak_factory_.GetWeakPtr()));
      return;
    }
    if (!host_.is_bound()) {
      render_frame()->GetRemoteAssociatedInterfaces()->GetInterface(&host_);
    }
    auto [reported, script_id] = page_script_.Take();
    host_->NotePageScript(reported, script_id);
  }

  void Answer(int id, std::optional<std::string> json) {
    auto it = evaluations_.find(id);
    if (it == evaluations_.end()) {
      return;
    }
    EvaluateCallback callback = std::move(it->second);
    evaluations_.erase(it);
    std::move(callback).Run(std::move(json));
  }

  void AnswerAll() {
    std::map<int, EvaluateCallback> pending = std::move(evaluations_);
    evaluations_.clear();
    for (auto& [id, callback] : pending) {
      std::move(callback).Run(std::nullopt);
    }
  }

  mojo::AssociatedReceiverSet<mojom::ACPage> page_receivers_;
  mojo::AssociatedRemote<mojom::ACPageHost> host_;
  PrerenderPosts<blink::DocumentToken> prerender_posts_;
  v8::Global<v8::Function> receive_;
  v8::Global<v8::Context> receive_context_;
  int page_script_id_ = -1;
  std::map<int, EvaluateCallback> evaluations_;
  int last_evaluation_ = 0;
  std::string page_color_;
  PageScriptReport<blink::DocumentToken> page_script_;
  bool installed_for_web_ = false;
  bool installing_ = false;
  raw_ptr<content::RenderFrame> registered_frame_;
  base::WeakPtrFactory<ACPageObserver> weak_factory_{this};
};

}

ACContentRendererClient::ACContentRendererClient() = default;
ACContentRendererClient::~ACContentRendererClient() = default;

void ACContentRendererClient::RenderThreadStarted() {
  ChromeContentRendererClient::RenderThreadStarted();
  observer_ = std::make_unique<ACRenderThreadObserver>();
  content::RenderThread::Get()->AddObserver(observer_.get());
}

void ACContentRendererClient::RenderFrameCreated(
    content::RenderFrame* render_frame) {
  ChromeContentRendererClient::RenderFrameCreated(render_frame);
  new ACPageObserver(render_frame);
}

void ACContentRendererClient::RunScriptsAtDocumentStart(
    content::RenderFrame* render_frame) {
  if (ACPageObserver* observer = ACPageObserver::For(render_frame)) {
    observer->RunAtDocumentStart();
  }
  ChromeContentRendererClient::RunScriptsAtDocumentStart(render_frame);
}

}
