#pragma once
#include <set>

namespace base {
template <typename Source, typename Observer>
class ScopedMultiSourceObservation {
 public:
  explicit ScopedMultiSourceObservation(Observer* observer) : observer_(observer) {}
  ~ScopedMultiSourceObservation() { RemoveAllObservations(); }
  void AddObservation(Source* source) {
    sources_.insert(source);
    source->AddObserver(observer_);
  }
  void RemoveObservation(Source* source) {
    sources_.erase(source);
    source->RemoveObserver(observer_);
  }
  void RemoveAllObservations() {
    while (!sources_.empty()) RemoveObservation(*sources_.begin());
  }
  bool IsObservingSource(Source* source) const { return sources_.contains(source); }

 private:
  Observer* observer_;
  std::set<Source*> sources_;
};
}
