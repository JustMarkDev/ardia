#pragma once
#include <string>
#include <string_view>
namespace base {
inline bool EscapeJSONString(std::string_view text, bool put_in_quotes, std::string* out) {
  if (put_in_quotes) out->push_back('"');
  for (char c : text) {
    if (c == '"' || c == '\\') out->push_back('\\');
    out->push_back(c);
  }
  if (put_in_quotes) out->push_back('"');
  return true;
}
inline bool EscapeJSONString(std::u16string_view text, bool put_in_quotes, std::string* out) {
  std::string ascii;
  for (char16_t c : text) ascii.push_back(c < 0x80 ? static_cast<char>(c) : '?');
  return EscapeJSONString(ascii, put_in_quotes, out);
}
}
