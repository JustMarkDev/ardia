#pragma once
#include <cstdint>
#include <string>
#include "base/containers/span.h"
#include "content/public/browser/browser_context.h"
#include "url/gurl.h"

namespace content {

class RenderFrameHost {
 public:
  BrowserContext* GetBrowserContext() const { return context; }
  void* GetWebUI() const { return nullptr; }
  const GURL& GetLastCommittedURL() const { return url; }
  BrowserContext* context = nullptr;
  GURL url;
};

class WebContents {
 public:
  bool IsBeingDestroyed() const { return false; }
  BrowserContext* GetBrowserContext() const { return context; }
  void* GetWebUI() const { return nullptr; }
  const GURL& GetLastCommittedURL() const { return url; }
  const GURL& GetVisibleURL() const { return url; }
  BrowserContext* context = nullptr;
  GURL url;
};

class DevToolsAgentHost {
 public:
  static inline constexpr char kTypeBrowser[] = "browser";
  static inline constexpr char kTypePage[] = "page";
  static inline constexpr char kTypeTab[] = "tab";
  std::string GetType() const { return type; }
  WebContents* GetWebContents() { return contents; }
  BrowserContext* GetBrowserContext() { return contents ? contents->context : nullptr; }
  GURL GetURL() const { return contents ? contents->url : GURL(); }
  std::string type = kTypePage;
  WebContents* contents = nullptr;
};

class DevToolsAgentHostClient {
 public:
  virtual ~DevToolsAgentHostClient() = default;
  virtual void DispatchProtocolMessage(DevToolsAgentHost*, base::span<const uint8_t>) = 0;
};

}
