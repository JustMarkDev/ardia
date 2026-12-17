#include "chrome/browser/ardia/ac_memory_mac.h"

#include "ardia/core/mojom/ardiacore.mojom.h"
#include "base/functional/bind.h"
#include "base/process/process.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/profiles/profile.h"
#include "chrome/browser/profiles/profile_manager.h"
#include "chrome/browser/webdata_services/web_data_service_factory.h"
#include "components/autofill/core/browser/webdata/autofill_webdata_backend.h"
#include "components/autofill/core/browser/webdata/autofill_webdata_service.h"
#include "components/webdata/common/web_database.h"
#include "components/webdata_services/web_data_service_wrapper.h"
#include "content/public/browser/render_process_host.h"
#include "ipc/ipc_channel_proxy.h"
#include "mojo/public/cpp/bindings/associated_remote.h"
#include "sql/database.h"

namespace ardia {
namespace {

void TrimWebDatabase(autofill::AutofillWebDataBackend* backend) {
  if (WebDatabase* database = backend->GetDatabase()) {
    database->GetSQLConnection()->TrimMemory();
  }
}

void TrimLoadedDatabaseCaches(ProfileManager* profiles) {
  if (!profiles) {
    return;
  }
  for (Profile* profile : profiles->GetLoadedProfiles()) {
    if (!profile->IsRegularProfile() || profile->ShutdownStarted()) {
      continue;
    }
    auto* data = WebDataServiceFactory::GetForProfileIfExists(
        profile, ServiceAccessType::IMPLICIT_ACCESS);
    if (!data) {
      continue;
    }
    for (const auto& service : {data->GetProfileAutofillWebData(),
                                data->GetAccountAutofillWebData()}) {
      if (service) {
        service->GetAutofillBackend(base::BindOnce(&TrimWebDatabase));
      }
    }
  }
}

void ReleaseUnusedRendererMemory() {
  for (auto it = content::RenderProcessHost::AllHostsIterator(); !it.IsAtEnd();
       it.Advance()) {
    auto* host = it.GetCurrentValue();
    if (!host->IsInitializedAndNotDead() || host->VisibleClientCount() ||
        host->GetPriority() != base::Process::Priority::kBestEffort) {
      continue;
    }
    if (IPC::ChannelProxy* channel = host->GetChannel()) {
      mojo::AssociatedRemote<ardiacore::mojom::ACRendererConfig> config;
      channel->GetRemoteAssociatedInterface(&config);
      config->ReleaseFreeDiscardableMemory();
    }
  }
}

}

void ScheduleMacCacheTrim() {
  if (g_browser_process && !g_browser_process->IsShuttingDown()) {
    TrimLoadedDatabaseCaches(g_browser_process->profile_manager());
    ReleaseUnusedRendererMemory();
  }
}

}
