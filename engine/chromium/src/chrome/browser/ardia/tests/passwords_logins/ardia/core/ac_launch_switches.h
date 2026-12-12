#pragma once
#include <optional>
#include <string>
#include <string_view>
namespace ardiacore {
inline std::optional<std::string> TestValue(std::string_view) { return std::nullopt; }
}
