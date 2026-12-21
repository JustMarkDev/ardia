#pragma once
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <variant>
#include <vector>
#include "base/strings/string_util.h"

namespace base {

class DictValue;
class ListValue;

class Value {
 public:
  enum class Type { NONE, BOOLEAN, INTEGER, DOUBLE, STRING, BINARY, DICT, LIST };
  Value() = default;
  explicit Value(bool value) : data_(value) {}
  explicit Value(int value) : data_(value) {}
  explicit Value(double value) : data_(value) {}
  explicit Value(std::string_view value) : data_(std::string(value)) {}
  explicit Value(const char* value) : data_(std::string(value)) {}
  explicit Value(std::string&& value) : data_(std::move(value)) {}
  explicit Value(DictValue&& value);
  explicit Value(ListValue&& value);
  Value(Value&&) noexcept = default;
  Value& operator=(Value&&) noexcept = default;
  ~Value() = default;

  Type type() const {
    switch (data_.index()) {
      case 1: return Type::BOOLEAN;
      case 2: return Type::INTEGER;
      case 3: return Type::DOUBLE;
      case 4: return Type::STRING;
      case 5: return Type::DICT;
      case 6: return Type::LIST;
    }
    return Type::NONE;
  }
  bool is_none() const { return type() == Type::NONE; }
  bool is_bool() const { return type() == Type::BOOLEAN; }
  bool is_int() const { return type() == Type::INTEGER; }
  bool is_double() const { return type() == Type::DOUBLE; }
  bool is_string() const { return type() == Type::STRING; }
  bool is_dict() const { return type() == Type::DICT; }
  bool is_list() const { return type() == Type::LIST; }
  bool GetBool() const { return std::get<bool>(data_); }
  int GetInt() const { return std::get<int>(data_); }
  double GetDouble() const {
    return is_int() ? static_cast<double>(std::get<int>(data_)) : std::get<double>(data_);
  }
  std::string& GetString() { return std::get<std::string>(data_); }
  const std::string& GetString() const { return std::get<std::string>(data_); }
  DictValue& GetDict() { return *std::get<std::unique_ptr<DictValue>>(data_); }
  const DictValue& GetDict() const { return *std::get<std::unique_ptr<DictValue>>(data_); }
  DictValue* GetIfDict() { return is_dict() ? &GetDict() : nullptr; }
  const DictValue* GetIfDict() const { return is_dict() ? &GetDict() : nullptr; }
  ListValue& GetList() { return *std::get<std::unique_ptr<ListValue>>(data_); }
  const ListValue& GetList() const { return *std::get<std::unique_ptr<ListValue>>(data_); }
  ListValue* GetIfList() { return is_list() ? &GetList() : nullptr; }
  const ListValue* GetIfList() const { return is_list() ? &GetList() : nullptr; }
  DictValue TakeDict() &&;
  Value Clone() const;

 private:
  std::variant<std::monostate, bool, int, double, std::string, std::unique_ptr<DictValue>, std::unique_ptr<ListValue>> data_;
};

class DictValue {
 public:
  DictValue() = default;
  DictValue(DictValue&&) noexcept = default;
  DictValue& operator=(DictValue&&) noexcept = default;
  DictValue&& Set(std::string_view key, Value value) && {
    entries_.insert_or_assign(std::string(key), std::move(value));
    return std::move(*this);
  }
  DictValue& Set(std::string_view key, Value value) & {
    entries_.insert_or_assign(std::string(key), std::move(value));
    return *this;
  }
  DictValue&& Set(std::string_view key, std::string value) && { return std::move(*this).Set(key, Value(std::move(value))); }
  DictValue& Set(std::string_view key, std::string value) & { return Set(key, Value(std::move(value))); }
  DictValue&& Set(std::string_view key, std::string_view value) && { return std::move(*this).Set(key, Value(std::string(value))); }
  DictValue& Set(std::string_view key, std::string_view value) & { return Set(key, Value(std::string(value))); }
  DictValue&& Set(std::string_view key, const char* value) && { return std::move(*this).Set(key, Value(value)); }
  DictValue& Set(std::string_view key, const char* value) & { return Set(key, Value(value)); }
  DictValue&& Set(std::string_view key, bool value) && { return std::move(*this).Set(key, Value(value)); }
  DictValue& Set(std::string_view key, bool value) & { return Set(key, Value(value)); }
  DictValue&& Set(std::string_view key, int value) && { return std::move(*this).Set(key, Value(value)); }
  DictValue& Set(std::string_view key, int value) & { return Set(key, Value(value)); }
  DictValue&& Set(std::string_view key, double value) && { return std::move(*this).Set(key, Value(value)); }
  DictValue& Set(std::string_view key, double value) & { return Set(key, Value(value)); }
  DictValue&& Set(std::string_view key, DictValue value) && { return std::move(*this).Set(key, Value(std::move(value))); }
  DictValue& Set(std::string_view key, DictValue value) & { return Set(key, Value(std::move(value))); }
  DictValue&& Set(std::string_view key, ListValue value) &&;
  DictValue& Set(std::string_view key, ListValue value) &;
  const Value* Find(std::string_view key) const {
    auto found = entries_.find(key);
    return found != entries_.end() ? &found->second : nullptr;
  }
  Value* Find(std::string_view key) {
    auto found = entries_.find(key);
    return found != entries_.end() ? &found->second : nullptr;
  }
  const std::string* FindString(std::string_view key) const {
    const Value* v = Find(key);
    return v && v->is_string() ? &v->GetString() : nullptr;
  }
  std::string* FindString(std::string_view key) {
    Value* v = Find(key);
    return v && v->is_string() ? &v->GetString() : nullptr;
  }
  std::optional<int> FindInt(std::string_view key) const {
    const Value* v = Find(key);
    return v && v->is_int() ? std::optional<int>(v->GetInt()) : std::nullopt;
  }
  std::optional<bool> FindBool(std::string_view key) const {
    const Value* v = Find(key);
    return v && v->is_bool() ? std::optional<bool>(v->GetBool()) : std::nullopt;
  }
  std::optional<double> FindDouble(std::string_view key) const {
    const Value* v = Find(key);
    return v && (v->is_double() || v->is_int()) ? std::optional<double>(v->GetDouble()) : std::nullopt;
  }
  const DictValue* FindDict(std::string_view key) const {
    const Value* v = Find(key);
    return v && v->is_dict() ? &v->GetDict() : nullptr;
  }
  DictValue* FindDict(std::string_view key) {
    Value* v = Find(key);
    return v && v->is_dict() ? &v->GetDict() : nullptr;
  }
  const ListValue* FindList(std::string_view key) const {
    const Value* v = Find(key);
    return v && v->is_list() ? &v->GetList() : nullptr;
  }
  ListValue* FindList(std::string_view key) {
    Value* v = Find(key);
    return v && v->is_list() ? &v->GetList() : nullptr;
  }
  DictValue Clone() const {
    DictValue out;
    for (const auto& [k, v] : entries_) out.entries_.emplace(k, v.Clone());
    return out;
  }
  template <class Map, class Entry>
  class Iterator {
   public:
    using Inner = decltype(std::declval<Map&>().begin());
    explicit Iterator(Inner inner) : inner_(inner) {}
    Entry operator*() const { return Entry(inner_->first, inner_->second); }
    Iterator& operator++() { ++inner_; return *this; }
    bool operator!=(const Iterator& other) const { return inner_ != other.inner_; }
   private:
    Inner inner_;
  };
  using Entries = std::map<std::string, Value, std::less<>>;
  using MutableIterator = Iterator<Entries, std::pair<const std::string&, Value&>>;
  using ConstIterator = Iterator<const Entries, std::pair<const std::string&, const Value&>>;
  MutableIterator begin() { return MutableIterator(entries_.begin()); }
  MutableIterator end() { return MutableIterator(entries_.end()); }
  ConstIterator begin() const { return ConstIterator(entries_.begin()); }
  ConstIterator end() const { return ConstIterator(entries_.end()); }
  size_t size() const { return entries_.size(); }
  bool empty() const { return entries_.empty(); }

 private:
  Entries entries_;
};

class ListValue {
 public:
  ListValue() = default;
  ListValue(ListValue&&) noexcept = default;
  ListValue& operator=(ListValue&&) noexcept = default;
  ListValue&& Append(Value value) && { items_.push_back(std::move(value)); return std::move(*this); }
  ListValue& Append(Value value) & { items_.push_back(std::move(value)); return *this; }
  ListValue&& Append(int value) && { return std::move(*this).Append(Value(value)); }
  ListValue& Append(int value) & { return Append(Value(value)); }
  ListValue&& Append(double value) && { return std::move(*this).Append(Value(value)); }
  ListValue& Append(double value) & { return Append(Value(value)); }
  ListValue&& Append(std::string value) && { return std::move(*this).Append(Value(std::move(value))); }
  ListValue& Append(std::string value) & { return Append(Value(std::move(value))); }
  ListValue&& Append(const char* value) && { return std::move(*this).Append(Value(value)); }
  ListValue& Append(const char* value) & { return Append(Value(value)); }
  ListValue&& Append(DictValue value) && { return std::move(*this).Append(Value(std::move(value))); }
  ListValue& Append(DictValue value) & { return Append(Value(std::move(value))); }
  ListValue&& Append(ListValue value) && { return std::move(*this).Append(Value(std::move(value))); }
  ListValue& Append(ListValue value) & { return Append(Value(std::move(value))); }
  size_t size() const { return items_.size(); }
  bool empty() const { return items_.empty(); }
  void clear() { items_.clear(); }
  template <typename Predicate>
  size_t EraseIf(Predicate predicate) { return std::erase_if(items_, predicate); }
  bool contains(std::string_view s) const {
    for (const auto& item : items_) {
      if (item.is_string() && item.GetString() == s) return true;
    }
    return false;
  }
  Value& front() { return items_.front(); }
  const Value& front() const { return items_.front(); }
  Value& operator[](size_t i) { return items_[i]; }
  const Value& operator[](size_t i) const { return items_[i]; }
  auto begin() { return items_.begin(); }
  auto end() { return items_.end(); }
  auto begin() const { return items_.begin(); }
  auto end() const { return items_.end(); }
  ListValue Clone() const {
    ListValue out;
    out.items_.reserve(items_.size());
    for (const auto& item : items_) out.items_.push_back(item.Clone());
    return out;
  }

 private:
  std::vector<Value> items_;
};

inline Value::Value(DictValue&& value) : data_(std::make_unique<DictValue>(std::move(value))) {}
inline Value::Value(ListValue&& value) : data_(std::make_unique<ListValue>(std::move(value))) {}
inline DictValue&& DictValue::Set(std::string_view key, ListValue value) && { return std::move(*this).Set(key, Value(std::move(value))); }
inline DictValue& DictValue::Set(std::string_view key, ListValue value) & { return Set(key, Value(std::move(value))); }
inline DictValue Value::TakeDict() && { return std::move(GetDict()); }
inline Value Value::Clone() const {
  switch (type()) {
    case Type::BOOLEAN: return Value(GetBool());
    case Type::INTEGER: return Value(GetInt());
    case Type::DOUBLE: return Value(GetDouble());
    case Type::STRING: return Value(std::string_view(GetString()));
    case Type::DICT: return Value(GetDict().Clone());
    case Type::LIST: return Value(GetList().Clone());
    default: return Value();
  }
}

}
