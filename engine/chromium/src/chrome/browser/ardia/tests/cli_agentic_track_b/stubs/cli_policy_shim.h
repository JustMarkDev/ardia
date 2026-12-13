#pragma once

#include <optional>
#include <string>
#include <string_view>

#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/devtools/devtools_availability_checker.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/common/pref_names.h"
#include "content/public/browser/browser_context.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace ardia {

inline bool g_shim_refuse_tab = false;
inline content::RenderFrameHost* g_shim_refused_frame = nullptr;

EngineCliCounts& CliCounts() {
  static EngineCliCounts c;
  return c;
}
base::DictValue EngineCliTotals() { return base::DictValue(); }
int RegisterCliOp(std::string_view, base::OnceClosure) { return 1; }
void FinishCliOp(int) {}
int CancelCliOps(std::string_view) { return 0; }
int CancelAllCliOps() { return 0; }
bool ValidCliOwner(std::string_view) { return true; }

bool CliRemoteDebuggingAllowed() {
  PrefService* local_state =
      g_browser_process ? g_browser_process->local_state() : nullptr;
  return local_state &&
         local_state->GetBoolean(prefs::kDevToolsRemoteDebuggingAllowed);
}

bool CliRefusedUrl(const GURL& url) {
  return url.SchemeIs("chrome") || url.SchemeIs("chrome-untrusted") ||
         url.SchemeIs("devtools") || url.SchemeIs("chrome-search");
}

bool CliPluginRefusedUrl(const GURL& url) {
  GURL current = url;
  for (int depth = 0; depth < 8; ++depth) {
    if (current.SchemeIs("blob") && current.spec().size() > 5) {
      current = GURL(current.spec().substr(5));
      if (current.SchemeIsFile()) return true;
      continue;
    }
    if (current.SchemeIs("filesystem") && current.spec().size() > 11) {
      current = GURL(current.spec().substr(11));
      if (current.SchemeIsFile()) return true;
      continue;
    }
    return CliRefusedUrl(current) || current.SchemeIs("ardia") ||
           current.SchemeIs("chrome-native") ||
           current.SchemeIs("chrome-extension") ||
           current.SchemeIs("view-source");
  }
  return true;
}

inline bool CliOriginPluginRestrictedShim(const url::Origin& origin) {
  const url::SchemeHostPort& tuple = origin.GetTupleOrPrecursorTupleIfOpaque();
  if (tuple.IsValid() &&
      (tuple.GetURL().SchemeIsFile() || CliPluginRefusedUrl(tuple.GetURL()))) {
    return true;
  }
  const GURL url = origin.GetURL();
  return url.is_valid() && (url.SchemeIsFile() || CliPluginRefusedUrl(url));
}

bool CliFramePluginRestricted(content::RenderFrameHost* frame) {
  for (content::RenderFrameHost* cur = frame; cur;
       cur = cur->GetParentOrOuterDocument()) {
    if (cur->GetWebUI() || cur->GetLastCommittedURL().SchemeIsFile() ||
        CliPluginRefusedUrl(cur->GetLastCommittedURL()) ||
        CliOriginPluginRestrictedShim(cur->GetLastCommittedOrigin())) {
      return true;
    }
  }
  return false;
}

bool CliFrameRefused(content::RenderFrameHost* frame) {
  if (!frame || frame == g_shim_refused_frame ||
      frame->GetBrowserContext()->IsOffTheRecord()) {
    return true;
  }
  for (content::RenderFrameHost* cur = frame; cur;
       cur = cur->GetParentOrOuterDocument()) {
    if (cur == g_shim_refused_frame || cur->GetWebUI() ||
        CliRefusedUrl(cur->GetLastCommittedURL())) {
      return true;
    }
    const url::SchemeHostPort& tuple =
        cur->GetLastCommittedOrigin().GetTupleOrPrecursorTupleIfOpaque();
    if (tuple.IsValid() && CliRefusedUrl(tuple.GetURL())) return true;
    Profile* profile = Profile::FromBrowserContext(cur->GetBrowserContext());
    if (profile && !IsInspectionAllowed(profile, cur)) return true;
  }
  return false;
}

bool CliAnyFrameRefused(content::WebContents* contents) {
  if (!contents || contents->IsBeingDestroyed()) return false;
  content::RenderFrameHost* main = contents->GetPrimaryMainFrame();
  if (!main) return false;
  bool refused = false;
  main->ForEachRenderFrameHostWithAction([&](content::RenderFrameHost* f) {
    if (CliFrameRefused(f)) {
      refused = true;
      return content::RenderFrameHost::FrameIterationAction::kStop;
    }
    return content::RenderFrameHost::FrameIterationAction::kContinue;
  });
  return refused;
}

bool CliShowsLocalFile(content::WebContents* contents) {
  if (!contents || contents->IsBeingDestroyed()) return false;
  if (contents->GetLastCommittedURL().SchemeIsFile() ||
      contents->GetVisibleURL().SchemeIsFile()) {
    return true;
  }
  bool local = false;
  if (content::RenderFrameHost* main = contents->GetPrimaryMainFrame()) {
    main->ForEachRenderFrameHostWithAction([&](content::RenderFrameHost* f) {
      if (f->GetLastCommittedURL().SchemeIsFile()) {
        local = true;
        return content::RenderFrameHost::FrameIterationAction::kStop;
      }
      return content::RenderFrameHost::FrameIterationAction::kContinue;
    });
  }
  return local;
}

bool CliShowsPluginRefusedUrl(content::WebContents* contents) {
  if (!contents || contents->IsBeingDestroyed()) return false;
  if (CliPluginRefusedUrl(contents->GetLastCommittedURL()) ||
      CliPluginRefusedUrl(contents->GetVisibleURL())) {
    return true;
  }
  bool refused = false;
  if (content::RenderFrameHost* main = contents->GetPrimaryMainFrame()) {
    main->ForEachRenderFrameHostWithAction([&](content::RenderFrameHost* f) {
      if (CliPluginRefusedUrl(f->GetLastCommittedURL()) ||
          CliOriginPluginRestrictedShim(f->GetLastCommittedOrigin())) {
        refused = true;
        return content::RenderFrameHost::FrameIterationAction::kStop;
      }
      return content::RenderFrameHost::FrameIterationAction::kContinue;
    });
  }
  return refused;
}

std::optional<std::string> CliTabRefusal(content::WebContents* contents) {
  if (g_shim_refuse_tab) return "refused by policy";
  if (!contents || contents->IsBeingDestroyed()) return "no such tab";
  if (contents->GetBrowserContext()->IsOffTheRecord()) {
    return "private tabs can't be read";
  }
  if (contents->GetWebUI() || CliRefusedUrl(contents->GetLastCommittedURL()) ||
      CliRefusedUrl(contents->GetVisibleURL())) {
    return "Ardia's own and chrome:// pages can't be read";
  }
  Profile* profile = Profile::FromBrowserContext(contents->GetBrowserContext());
  if (!CliRemoteDebuggingAllowed() ||
      (profile && !IsInspectionAllowed(profile, contents)) ||
      CliFrameRefused(contents->GetPrimaryMainFrame())) {
    return "DevTools is turned off for this tab by your administrator";
  }
  return std::nullopt;
}

CliPolicyWatch::CliPolicyWatch(content::WebContents*,
                               base::RepeatingClosure changed)
    : changed_(std::move(changed)) {}
CliPolicyWatch::~CliPolicyWatch() = default;
void CliPolicyWatch::Changed() {}
void CliPolicyWatch::MatcherInstalled() {}
void CliPolicyWatch::Settled() {}

}
