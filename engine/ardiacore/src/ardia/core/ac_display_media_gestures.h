#ifndef ARDIA_CORE_AC_DISPLAY_MEDIA_GESTURES_H_
#define ARDIA_CORE_AC_DISPLAY_MEDIA_GESTURES_H_

#include <algorithm>
#include <cstddef>
#include <deque>
#include <utility>

namespace ardiacore {

template <typename Origin, typename Time, typename Duration>
class RecentGestures {
 public:
  RecentGestures(Duration lifespan, size_t capacity)
      : lifespan_(lifespan), capacity_(capacity ? capacity : 1) {}

  RecentGestures(const RecentGestures&) = delete;
  RecentGestures& operator=(const RecentGestures&) = delete;

  void Note(const Origin& origin, Time at) {
    std::erase_if(gestures_, [&](const Gesture& gesture) {
      return gesture.first == origin || !Fresh(gesture.second, at);
    });
    while (gestures_.size() >= capacity_) {
      gestures_.pop_front();
    }
    gestures_.emplace_back(origin, at);
  }

  bool Allows(const Origin& origin, Time now) const {
    return std::ranges::any_of(gestures_, [&](const Gesture& gesture) {
      return gesture.first == origin && Fresh(gesture.second, now);
    });
  }

  void Clear() { gestures_.clear(); }

  size_t size() const { return gestures_.size(); }

 private:
  using Gesture = std::pair<Origin, Time>;

  bool Fresh(Time at, Time now) const {
    return !(now < at) && now - at < lifespan_;
  }

  Duration lifespan_;
  size_t capacity_;
  std::deque<Gesture> gestures_;
};

}

#endif
