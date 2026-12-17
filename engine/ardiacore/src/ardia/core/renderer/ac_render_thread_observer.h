#ifndef ARDIA_CORE_RENDERER_AC_RENDER_THREAD_OBSERVER_H_
#define ARDIA_CORE_RENDERER_AC_RENDER_THREAD_OBSERVER_H_

#include <string>
#include <utility>

#include "ardia/core/mojom/ardiacore.mojom.h"
#include "base/functional/bind.h"
#include "base/memory/discardable_memory_allocator.h"
#include "base/no_destructor.h"
#include "content/public/renderer/render_thread_observer.h"
#include "mojo/public/cpp/bindings/associated_receiver_set.h"
#include "third_party/blink/public/common/associated_interfaces/associated_interface_registry.h"
#include "third_party/blink/public/web/web_script_source.h"
#include "url/gurl.h"

namespace ardiacore {

class ACRenderThreadObserver : public content::RenderThreadObserver,
                               public mojom::ACRendererConfig {
 public:
  void RegisterMojoInterfaces(
      blink::AssociatedInterfaceRegistry* associated_interfaces) override {
    associated_interfaces->AddInterface<mojom::ACRendererConfig>(
        base::BindRepeating(&ACRenderThreadObserver::Bind,
                            base::Unretained(this)));
  }
  void UnregisterMojoInterfaces(
      blink::AssociatedInterfaceRegistry* associated_interfaces) override {
    associated_interfaces->RemoveInterface(mojom::ACRendererConfig::Name_);
  }

  static const blink::WebScriptSource& PageScript() {
    return ScriptSource();
  }

  void SetPageScript(const std::string& script) override {
    ScriptSource().code = blink::WebString::FromUtf8(script);
  }

  void ReleaseFreeDiscardableMemory() override {
    if (base::DiscardableMemoryAllocator::HasInstance()) {
      base::DiscardableMemoryAllocator::GetInstance()->ReleaseFreeMemory();
    }
  }

 private:
  static blink::WebScriptSource& ScriptSource() {
    static base::NoDestructor<blink::WebScriptSource> script(
        blink::WebString(), blink::WebURL(GURL("ardia://page-script")));
    return *script;
  }

  void Bind(mojo::PendingAssociatedReceiver<mojom::ACRendererConfig> receiver) {
    receivers_.Add(this, std::move(receiver));
  }

  mojo::AssociatedReceiverSet<mojom::ACRendererConfig> receivers_;
};

}

#endif
