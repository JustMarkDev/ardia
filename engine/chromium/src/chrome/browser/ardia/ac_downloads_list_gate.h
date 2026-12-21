// Copyright 2026 Ardia. Apache-2.0.

#ifndef CHROME_BROWSER_ARDIA_AC_DOWNLOADS_LIST_GATE_H_
#define CHROME_BROWSER_ARDIA_AC_DOWNLOADS_LIST_GATE_H_

#include <algorithm>
#include <utility>
#include <vector>

namespace ardia {

template <typename Source, typename Answer>
class DownloadsListGate {
 public:
  void Await(Source source) {
    if (std::find(loading_.begin(), loading_.end(), source) == loading_.end()) {
      loading_.push_back(source);
    }
  }

  std::vector<Answer> Loaded(Source source) {
    loading_.erase(std::remove(loading_.begin(), loading_.end(), source),
                   loading_.end());
    return Due();
  }

  std::vector<Answer> Ask(Answer answer) {
    asked_.push_back(std::move(answer));
    return Due();
  }

  std::vector<Answer> Close() {
    loading_.clear();
    return std::exchange(asked_, {});
  }

  bool open() const { return loading_.empty(); }
  size_t waiting() const { return asked_.size(); }

 private:
  std::vector<Answer> Due() {
    if (!open()) {
      return {};
    }
    return std::exchange(asked_, {});
  }

  std::vector<Source> loading_;
  std::vector<Answer> asked_;
};

}

#endif
