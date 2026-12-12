#pragma once
#include <cstdlib>
#include <sstream>
#include <string>
#include <string_view>
namespace base {
inline bool StringToInt(std::string_view text, int* out) {
  const std::string copy(text);
  char* end = nullptr;
  const long value = std::strtol(copy.c_str(), &end, 10);
  if (copy.empty() || *end != '\0') return false;
  *out = static_cast<int>(value);
  return true;
}
template <typename T>
std::string NumberToString(T value) {
  std::ostringstream out;
  out << value;
  return out.str();
}
}
