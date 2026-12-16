#ifndef ARDIA_WIN_API_H_
#define ARDIA_WIN_API_H_

#include <optional>
#include <string>
#include <string_view>

#include "ardia/win/public/EngineApi.h"
#include "base/functional/callback.h"
#include "base/values.h"

namespace ardia_win {

using Reply = base::OnceCallback<void(base::DictValue)>;
using ValueReply = base::OnceCallback<void(base::Value)>;

const ArdiaEngineApi* EngineApi();

const ArdiaEngineApi* EngineApiV1();

void BeginApiStart();

void FinishApiStart(bool started);

void BeginApiStop();

void FinishApiStop();

void WatchEngineEvents();

void Emit(std::string_view topic, base::DictValue payload);

std::optional<std::string> AskQuestion(const base::DictValue& question);

base::DictValue Error(std::string_view message);

}

#endif
