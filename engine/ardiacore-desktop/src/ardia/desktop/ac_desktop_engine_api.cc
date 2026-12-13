#include "ardia/desktop/ac_desktop_engine_api.h"

#include <cmath>
#include <limits>
#include <utility>

#include "ardia/desktop/ac_desktop_paths.h"
#include "base/files/file_path.h"
#include "base/json/json_reader.h"
#include "base/json/json_writer.h"
#include "chrome/browser/profiles/profile.h"

namespace ardia::desktop {

std::string SerializeJson(base::ValueView value) {
  return base::WriteJson(value).value_or("{}");
}

base::DictValue OkDict() {
  base::DictValue result;
  result.Set("ok", true);
  return result;
}

base::DictValue ErrorDict(std::string_view message) {
  base::DictValue result;
  result.Set("error", message);
  return result;
}

std::string StringArg(const base::DictValue& args, std::string_view key) {
  const std::string* value = args.FindString(key);
  return value ? *value : std::string();
}

std::optional<int> OptionalIntArg(const base::DictValue& args,
                                  std::string_view key) {
  if (std::optional<int> value = args.FindInt(key)) {
    return *value;
  }
  if (std::optional<double> value = args.FindDouble(key)) {
    if (!std::isfinite(*value) || std::trunc(*value) != *value ||
        *value < std::numeric_limits<int>::min() ||
        *value > std::numeric_limits<int>::max()) {
      return std::nullopt;
    }
    return static_cast<int>(*value);
  }
  return std::nullopt;
}

void RunEngineServiceCall(std::string_view name,
                          bool off_the_record,
                          ardia::Secret args,
                          Profile* profile,
                          EngineServiceCall call,
                          EngineServiceError error) {
  if (!profile) {
    std::move(error).Run("profile not loaded");
    return;
  }
  const std::string directory =
      ardia::desktop_paths::Text(profile->GetOriginalProfile()->GetPath());
  if (!off_the_record) {
    std::move(call).Run(name, directory, args.value());
    return;
  }
  std::optional<base::Value> parsed =
      base::JSONReader::Read(args.value(), base::JSON_PARSE_RFC);
  if (!parsed || !parsed->is_dict()) {
    if (parsed) {
      ardia::Cleanse(*parsed);
    }
    std::move(error).Run("bad arguments");
    return;
  }
  parsed->GetDict().Set("offTheRecord", true);
  std::string marked = SerializeJson(parsed->GetDict());
  ardia::Cleanse(*parsed);
  std::move(call).Run(name, directory, marked);
  ardia::Cleanse(marked);
}

}
