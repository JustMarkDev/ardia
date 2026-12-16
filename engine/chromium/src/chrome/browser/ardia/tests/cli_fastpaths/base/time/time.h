#pragma once
#include <algorithm>
#include <cstdint>

namespace base {

class TimeDelta {
 public:
  constexpr TimeDelta() = default;
  static constexpr TimeDelta FromUs(int64_t us) { TimeDelta d; d.us_ = us; return d; }
  constexpr int64_t InMilliseconds() const { return us_ / 1000; }
  constexpr int64_t InMicroseconds() const { return us_; }
  constexpr bool operator<(TimeDelta o) const { return us_ < o.us_; }
  constexpr bool operator<=(TimeDelta o) const { return us_ <= o.us_; }
  constexpr bool operator>(TimeDelta o) const { return us_ > o.us_; }
  constexpr bool operator>=(TimeDelta o) const { return us_ >= o.us_; }
  constexpr bool operator==(TimeDelta o) const { return us_ == o.us_; }
  constexpr TimeDelta operator+(TimeDelta o) const { return FromUs(us_ + o.us_); }
  constexpr TimeDelta operator-(TimeDelta o) const { return FromUs(us_ - o.us_); }
 private:
  int64_t us_ = 0;
};

constexpr TimeDelta Milliseconds(int64_t ms) { return TimeDelta::FromUs(ms * 1000); }
constexpr TimeDelta Seconds(int64_t s) { return TimeDelta::FromUs(s * 1000000); }

class TimeTicks {
 public:
  constexpr TimeTicks() = default;
  static TimeTicks& MockNow() {
    static TimeTicks now = TimeTicks() + Seconds(1000);
    return now;
  }
  static TimeTicks Now() { return MockNow(); }
  static void Advance(TimeDelta d) { MockNow().us_ += d.InMicroseconds(); }
  constexpr bool is_null() const { return us_ == 0; }
  constexpr TimeTicks operator+(TimeDelta d) const { TimeTicks t; t.us_ = us_ + d.InMicroseconds(); return t; }
  constexpr TimeTicks operator-(TimeDelta d) const { TimeTicks t; t.us_ = us_ - d.InMicroseconds(); return t; }
  constexpr TimeDelta operator-(TimeTicks o) const { return TimeDelta::FromUs(us_ - o.us_); }
  constexpr bool operator<(TimeTicks o) const { return us_ < o.us_; }
  constexpr bool operator<=(TimeTicks o) const { return us_ <= o.us_; }
  constexpr bool operator>(TimeTicks o) const { return us_ > o.us_; }
  constexpr bool operator>=(TimeTicks o) const { return us_ >= o.us_; }
  constexpr bool operator==(TimeTicks o) const { return us_ == o.us_; }
 private:
  int64_t us_ = 0;
};

class Time {
 public:
  static Time Now() {
    Time t;
    t.ms_ = 1795000000000.0 + static_cast<double>(TimeTicks::Now().operator-(TimeTicks()).InMilliseconds());
    return t;
  }
  double InMillisecondsFSinceUnixEpoch() const { return ms_; }
 private:
  double ms_ = 0.0;
};

}
