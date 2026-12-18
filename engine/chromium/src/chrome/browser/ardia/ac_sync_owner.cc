// Copyright 2026 Ardia. Apache-2.0.

#include <utility>

#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/time/time.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/ardia/ac_reauth.h"
#include "components/device_reauth/device_reauth_metrics_util.h"

namespace {

constexpr char16_t kSyncRecoveryPhrasePurpose[] =
    u"show your sync recovery phrase";

}

AC_PROFILE_CALL(ac_sync_owner_confirm) {
  if (!ardia::ReauthAvailable()) {
    return call.TakeReply().Error(
        "OS authentication is unavailable on this platform");
  }
  ardia::Reauth(call.profile(),
                device_reauth::DeviceAuthSource::kPasswordManager,
                kSyncRecoveryPhrasePurpose, base::TimeDelta(),
                base::BindOnce(
                    [](ardia::Reply reply, bool granted) {
                      reply.Send(base::DictValue().Set("granted", granted));
                    },
                    call.TakeReply()));
}
