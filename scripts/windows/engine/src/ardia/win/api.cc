#include "ardia/win/api.h"

#include <windows.h>

#include <optional>
#include <string>
#include <utility>

#include "ardia/desktop/ac_desktop_engine_api.h"
#include "ardia/win/ac_calls.h"
#include "ardia/win/host.h"
#include "ardia/win/main.h"
#include "ardia/win/profiles.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/json/json_reader.h"
#include "chrome/browser/ardia/ac_sensitive_args.h"
#include "chrome/browser/profiles/profile.h"

extern "C" void ac_engine_set_event_sink(ac_engine_event_t sink, void* context);

namespace ardia_win {

namespace {

ArdiaEngineEventSink g_sink = nullptr;
void* g_sink_context = nullptr;

void Deliver(ArdiaEngineReply reply, uintptr_t context, base::DictValue result) {
  if (reply) {
    reply(reinterpret_cast<void*>(context),
          ardia::desktop::SerializeJson(result).c_str());
  }
}

void SetEventSink(ArdiaEngineEventSink sink, void* context) {
  g_sink = sink;
  g_sink_context = context;
}

void HostCall(const char* verb,
              const char* args_json,
              uint64_t window_handle,
              ArdiaEngineReply reply,
              void* context) {
  Reply done = base::BindOnce(&Deliver, reply,
                              reinterpret_cast<uintptr_t>(context));
  std::optional<base::DictValue> args = base::JSONReader::ReadDict(
      args_json && *args_json ? args_json : "{}", base::JSON_PARSE_RFC);
  if (!args) {
    std::move(done).Run(Error("bad arguments"));
    return;
  }
  Host::Get()->Call(verb ? verb : "", std::move(*args),
                    reinterpret_cast<HWND>(static_cast<uintptr_t>(window_handle)),
                    std::move(done));
}

std::optional<std::string> CanonicalProfileNameFromPath(
    const base::FilePath& as_path) {
  if (!as_path.IsAbsolute()) {
    return std::nullopt;
  }
  const std::string base_name = as_path.BaseName().AsUTF8Unsafe();
  if (base_name == "Default") {
    return NameOfProfilePath(as_path);
  }
  if (!base_name.starts_with("Ardia ")) {
    return std::nullopt;
  }
  const std::string decoded = NameOfProfilePath(as_path);
  if (decoded.empty()) {
    return std::nullopt;
  }
  const ProfileName canonical = ParseProfileName(decoded);
  if (canonical.off_the_record || canonical.directory != base_name) {
    return std::nullopt;
  }
  return decoded;
}

std::optional<std::string> ResolveEngineCallProfile(
    std::string_view profile_name) {
  if (profile_name.find('\\') == std::string_view::npos &&
      profile_name.find('/') == std::string_view::npos) {
    return std::string(profile_name);
  }
  const base::FilePath as_path = base::FilePath::FromUTF8Unsafe(profile_name);
  if (!as_path.IsAbsolute()) {
    return std::string(profile_name);
  }
  return CanonicalProfileNameFromPath(as_path);
}

void EngineCall(const char* name,
                const char* profile_name,
                const char* args_json,
                ArdiaEngineReply reply,
                void* context) {
  const std::string service = name ? name : "";
  ac_engine_call_t call = FindEngineCall(service);
  const uintptr_t reply_context = reinterpret_cast<uintptr_t>(context);
  if (!call) {
    Deliver(reply, reply_context, Error("unknown call"));
    return;
  }
  std::optional<std::string> resolved =
      ResolveEngineCallProfile(profile_name ? profile_name : "");
  if (!resolved) {
    Deliver(reply, reply_context, Error("unknown profile"));
    return;
  }
  std::string profile = std::move(*resolved);
  WithProfile(
      profile,
      base::BindOnce(
          [](ac_engine_call_t call, std::string service,
             bool off_the_record, ardia::Secret args, ArdiaEngineReply reply,
             uintptr_t context, Profile* profile) {
            ardia::desktop::RunEngineServiceCall(
                service, off_the_record, std::move(args), profile,
                base::BindOnce(
                    [](ac_engine_call_t call, ArdiaEngineReply reply,
                       uintptr_t context, std::string_view,
                       const std::string& directory,
                       const std::string& arguments) {
                      call(directory.c_str(), arguments.c_str(), reply,
                           reinterpret_cast<void*>(context));
                    },
                    call, reply, context),
                base::BindOnce(
                    [](ArdiaEngineReply reply, uintptr_t context,
                       std::string_view message) {
                      Deliver(reply, context, Error(message));
                    },
                    reply, context));
          },
          call, service, ParseProfileName(profile).off_the_record,
          ardia::Secret(std::string(args_json && *args_json ? args_json : "{}")),
          reply, reply_context));
}

void OnEngineEvent(void* context, const char* topic, const char* json) {
  std::optional<base::DictValue> payload =
      base::JSONReader::ReadDict(json ? json : "{}", base::JSON_PARSE_RFC);
  if (!payload) {
    return;
  }
  if (const std::string* directory = payload->FindString("profile")) {
    payload->Set("profile", NameOfProfilePath(
                                base::FilePath::FromUTF8Unsafe(*directory)));
  }
  base::DictValue event;
  event.Set("topic", topic ? topic : "");
  event.Set("payload", std::move(*payload));
  Emit("engine", std::move(event));
}

const ArdiaEngineApi kApi = {ARDIA_ENGINE_API_VERSION, sizeof(ArdiaEngineApi),
                             &SetEventSink,             &HostCall,
                             &EngineCall,               &TestGateDecision};

}

const ArdiaEngineApi* EngineApi() {
  return &kApi;
}

void WatchEngineEvents() {
  ac_engine_set_event_sink(&OnEngineEvent, nullptr);
}

void Emit(std::string_view topic, base::DictValue payload) {
  if (!g_sink) {
    return;
  }
  std::string name(topic);
  g_sink(g_sink_context, name.c_str(),
         ardia::desktop::SerializeJson(payload).c_str());
}

base::DictValue Error(std::string_view message) {
  return ardia::desktop::ErrorDict(message);
}

}
