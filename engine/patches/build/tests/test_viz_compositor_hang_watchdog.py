from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[4]
NAME = 'chromium-viz-compositor-hang-watchdog.patch'
PATCH = REPO / 'engine/patches' / NAME
SERIES = REPO / 'engine/patches/series'
RUNNER = 'components/viz/service/main/viz_compositor_thread_runner_impl.cc'
RUNNER_HEADER = 'components/viz/service/main/viz_compositor_thread_runner_impl.h'
VIZ_MAIN = 'components/viz/service/main/viz_main_impl.cc'

HARNESS = r'''#include <atomic>
#include <cstdio>
#include <functional>
#include <iostream>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#define FROM_HERE 0
#define BUILDFLAG(flag) (BUILDFLAG_##flag)
#define LOG(severity) std::cerr

namespace base {

struct TimeDelta {
  long long us = 0;
  constexpr TimeDelta operator/(int n) const { return {us / n}; }
  constexpr TimeDelta operator*(int n) const { return {us * n}; }
  constexpr TimeDelta operator+(TimeDelta o) const { return {us + o.us}; }
  constexpr bool operator<(TimeDelta o) const { return us < o.us; }
};
inline std::ostream& operator<<(std::ostream& out, TimeDelta d) { return out << d.us / 1000000.0 << " s"; }
constexpr TimeDelta Seconds(long long s) { return {s * 1000000}; }
constexpr TimeDelta Minutes(long long m) { return Seconds(m * 60); }

long long now_us = 1000000;
struct TimeTicks {
  long long us = 0;
  static TimeTicks Now() { return {now_us}; }
  TimeDelta operator-(TimeTicks o) const { return {us - o.us}; }
  TimeTicks operator+(TimeDelta d) const { return {us + d.us}; }
  bool operator>=(TimeTicks o) const { return us >= o.us; }
};

template <class T>
class RefCountedThreadSafe {
 public:
  void AddRef() const { ++refs_; }
  void Release() const {
    if (--refs_ == 0) delete static_cast<const T*>(this);
  }

 private:
  mutable int refs_ = 0;
};

template <class T>
class scoped_refptr {
 public:
  scoped_refptr() = default;
  scoped_refptr(T* p) : p_(p) { if (p_) p_->AddRef(); }
  scoped_refptr(const scoped_refptr& o) : scoped_refptr(o.p_) {}
  scoped_refptr(scoped_refptr&& o) : p_(std::exchange(o.p_, nullptr)) {}
  scoped_refptr& operator=(scoped_refptr o) { std::swap(p_, o.p_); return *this; }
  ~scoped_refptr() { if (p_) p_->Release(); }
  T* get() const { return p_; }
  T* operator->() const { return p_; }
  T& operator*() const { return *p_; }
  void reset() { scoped_refptr().swap(*this); }
  void swap(scoped_refptr& o) { std::swap(p_, o.p_); }

 private:
  T* p_ = nullptr;
};

template <class T, class... A>
scoped_refptr<T> MakeRefCounted(A&&... a) { return scoped_refptr<T>(new T(std::forward<A>(a)...)); }
template <class T>
scoped_refptr<T> WrapRefCounted(T* p) { return scoped_refptr<T>(p); }

template <class T>
struct RefCountedData : RefCountedThreadSafe<RefCountedData<T>> {
  T data{};
};

template <class T>
struct UnretainedWrapper { T* p; };
template <class T>
UnretainedWrapper<T> Unretained(T* p) { return {p}; }

template <class T> T* Receiver(T* p) { return p; }
template <class T> T* Receiver(const scoped_refptr<T>& p) { return p.get(); }
template <class T> T* Receiver(UnretainedWrapper<T> p) { return p.p; }

template <class F, class First, class... Rest>
std::function<void()> BindOnce(F f, First first, Rest... rest) {
  if constexpr (std::is_member_function_pointer_v<F>) {
    return [=]() { (Receiver(first)->*f)(rest...); };
  } else {
    return [=]() { f(first, rest...); };
  }
}
template <class F, class... A>
std::function<void()> BindRepeating(F f, A... a) { return BindOnce(f, a...); }

struct SingleThreadTaskRunner : RefCountedThreadSafe<SingleThreadTaskRunner> {
  std::vector<std::function<void()>> queue;
  void PostTask(int, std::function<void()> task) { queue.push_back(std::move(task)); }
  void RunAll() {
    auto tasks = std::move(queue);
    queue.clear();
    for (auto& task : tasks) task();
  }
};

struct RepeatingTimer {
  std::function<void()> fire;
  void Start(int, TimeDelta, std::function<void()> callback) { fire = std::move(callback); }
  void Stop() { fire = nullptr; }
};

struct PowerSuspendObserver {
  virtual void OnSuspend() {}
  virtual void OnResume() {}

 protected:
  virtual ~PowerSuspendObserver() = default;
};

struct PowerMonitor {
  PowerSuspendObserver* observer = nullptr;
  bool suspended = false;
  static PowerMonitor* GetInstance() {
    static PowerMonitor monitor;
    return &monitor;
  }
  bool AddPowerSuspendObserverAndReturnSuspendedState(PowerSuspendObserver* o) {
    observer = o;
    return suspended;
  }
  void RemovePowerSuspendObserver(PowerSuspendObserver* o) {
    if (observer == o) observer = nullptr;
  }
};

struct Crashed {};
[[noreturn]] inline void ImmediateCrash() { throw Crashed{}; }
namespace debug {
inline bool BeingDebugged() { return true; }
}
struct PlatformThread {
  static void SetName(const char*) {}
};

}  // namespace base

template <class T>
using scoped_refptr = base::scoped_refptr<T>;

namespace gpu {
constexpr base::TimeDelta kGpuWatchdogTimeout = base::Seconds(25);
}

namespace viz {
namespace {
CONSTANTS
}  // namespace
WATCHDOG
}  // namespace viz

struct Rig {
  base::scoped_refptr<base::SingleThreadTaskRunner> compositor = base::MakeRefCounted<base::SingleThreadTaskRunner>();
  base::scoped_refptr<base::SingleThreadTaskRunner> gpu_main = base::MakeRefCounted<base::SingleThreadTaskRunner>();
  base::scoped_refptr<base::SingleThreadTaskRunner> watchdog = base::MakeRefCounted<base::SingleThreadTaskRunner>();
  base::scoped_refptr<viz::CompositorHangWatchdog> dog;
  int checks = 0;

  Rig() {
    dog = base::MakeRefCounted<viz::CompositorHangWatchdog>(compositor, gpu_main, watchdog);
    dog->Start();
    watchdog->RunAll();
  }

  bool Check(bool compositor_runs, bool gpu_main_runs, base::TimeDelta after = viz::kHangCheckInterval) {
    base::now_us += after.us;
    ++checks;
    try {
      Fire();
    } catch (base::Crashed&) {
      return true;
    }
    if (compositor_runs) compositor->RunAll();
    if (gpu_main_runs) gpu_main->RunAll();
    return false;
  }

  void Fire();
};

std::function<void()>* current_fire = nullptr;
void Rig::Fire() { (*current_fire)(); }

int CrashAt(Rig& rig, int healthy, int limit, bool gpu_main_runs) {
  for (int i = 0; i < healthy; ++i) {
    if (rig.Check(true, true)) return -1;
  }
  for (int i = 1; i <= limit; ++i) {
    if (rig.Check(false, gpu_main_runs)) return i;
  }
  return 0;
}

SCENARIO
'''

SCENARIOS = {
    'healthy': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  std::printf("%d\n", CrashAt(rig, 200, 0, true));
}
''',
    'hang': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  std::printf("%d\n", CrashAt(rig, 5, 40, true));
}
''',
    'gpu_main_hangs_too': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  std::printf("%d\n", CrashAt(rig, 5, 200, false));
}
''',
    'suspended': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  base::PowerMonitor::GetInstance()->observer->OnSuspend();
  for (int i = 1; i <= 40; ++i) {
    if (rig.Check(false, true)) { std::printf("crashed while suspended at %d\n", i); return 0; }
  }
  base::PowerMonitor::GetInstance()->observer->OnResume();
  for (int i = 1; i <= 40; ++i) {
    if (rig.Check(false, true)) {
      std::printf("%lld\n", (long long)i * viz::kHangCheckInterval.us / 1000000);
      return 0;
    }
  }
  std::printf("never\n");
}
''',
    'late_checks': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  for (int i = 1; i <= 200; ++i) {
    if (rig.Check(false, true, viz::kHangCheckInterval * 3)) { std::printf("%d\n", i); return 0; }
  }
  std::printf("0\n");
}
''',
    'intermittent': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  for (int i = 1; i <= 200; ++i) {
    if (rig.Check(i % 2 == 0, true)) { std::printf("%d\n", i); return 0; }
  }
  std::printf("0\n");
}
''',
    'stuck_then_late': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  if (rig.Check(true, true)) { std::printf("-1\n"); return 0; }
  for (int i = 1; i <= 2; ++i) {
    if (rig.Check(false, true)) { std::printf("%d\n", i); return 0; }
  }
  if (rig.Check(false, true, viz::kHangCheckInterval * 3)) { std::printf("late\n"); return 0; }
  if (rig.Check(false, true)) { std::printf("after late\n"); return 0; }
  std::printf("0\n");
}
''',
    'main_beat_from_an_old_hang': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  for (int i = 0; i < 3; ++i) rig.Check(true, true);
  if (rig.Check(false, false) || rig.Check(false, false) || rig.Check(false, true)) { std::printf("early\n"); return 0; }
  for (int i = 1; i <= 40; ++i) {
    if (rig.Check(false, true)) { std::printf("%d\n", i); return 0; }
  }
  std::printf("0\n");
}
''',
    'one_main_beat_at_a_time': r'''
int main() {
  Rig rig;
  current_fire = &rig.dog->timer_.fire;
  rig.Check(true, true);
  for (int i = 0; i < 6; ++i) rig.Check(false, false);
  std::printf("%zu\n", rig.gpu_main->queue.size());
}
''',
    'stop': r'''
int main() {
  {
    Rig rig;
    current_fire = &rig.dog->timer_.fire;
    rig.Check(true, true);
    rig.dog->Stop();
    rig.watchdog->RunAll();
    const bool timer_stopped = !rig.dog->timer_.fire;
    rig.dog.reset();
    std::printf("%d %d\n", base::PowerMonitor::GetInstance()->observer == nullptr, timer_stopped);
  }
}
''',
}


def patch_text():
    return PATCH.read_text()


def file_sections(text):
    return re.findall(r'^--- a/(\S+)\n\+\+\+ b/(\S+)$', text, re.M)


def section(text, path):
    body = text.split(f'+++ b/{path}\n', 1)[1]
    return body.split('\n--- a/', 1)[0]


def added(text, path):
    return '\n'.join(line[1:] for line in section(text, path).splitlines() if line.startswith('+'))


def watchdog_source(text):
    source = added(text, RUNNER)
    constants = source[source.index('constexpr base::TimeDelta kHangCheckInterval'):source.index('class CompositorHangWatchdog')]
    start = source.index('class CompositorHangWatchdog')
    end = source.index('\n};\n', start) + len('\n};\n')
    watchdog = source[start:end].replace(' private:', ' public:')
    return constants, watchdog


def run_scenario(name, windows=False):
    constants, watchdog = watchdog_source(patch_text())
    program = HARNESS.replace('CONSTANTS', constants).replace('WATCHDOG', watchdog).replace('SCENARIO', SCENARIOS[name])
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch)
        (root / 'harness.cc').write_text(program)
        compiled = subprocess.run(['clang++', '-std=c++20', f'-DBUILDFLAG_IS_WIN={int(windows)}', '-o',
                                   str(root / 'harness'), str(root / 'harness.cc')], capture_output=True, text=True)
        if compiled.returncode:
            raise AssertionError(compiled.stderr)
        return subprocess.run([str(root / 'harness')], check=True, capture_output=True, text=True).stdout.strip()


class VizCompositorHangWatchdogTest(unittest.TestCase):
    def test_series_applies_it_on_every_platform(self):
        lines = [raw.split() for raw in SERIES.read_text().splitlines() if NAME in raw.split()]
        self.assertEqual(lines, [['chromium', NAME]])

    def test_patch_changes_only_the_compositor_runner_and_viz_main(self):
        self.assertEqual(file_sections(patch_text()),
                         [(RUNNER, RUNNER), (RUNNER_HEADER, RUNNER_HEADER), (VIZ_MAIN, VIZ_MAIN)])

    def test_it_starts_only_where_the_gpu_watchdog_runs(self):
        main = added(patch_text(), VIZ_MAIN)
        self.assertIn('if (viz_compositor_thread_runner_impl_ && gpu_service_->watchdog_thread()) {', main)
        self.assertIn('gpu_service_->watchdog_thread()->task_runner());', main)

    def test_it_stops_before_the_compositor_thread_is_torn_down(self):
        runner = section(patch_text(), RUNNER)
        destructor = runner[runner.index('VizCompositorThreadRunnerImpl::~VizCompositorThreadRunnerImpl() {'):]
        self.assertLess(destructor.index('+    hang_watchdog_->Stop();'),
                        destructor.index('TearDownOnCompositorThread'))

    def test_the_crash_report_names_the_watchdog_thread(self):
        _, watchdog = watchdog_source(patch_text())
        crash = watchdog[watchdog.index('void Crash() {'):]
        self.assertLess(crash.index('base::PlatformThread::SetName("VizCompositorWatchdog");'),
                        crash.index('base::ImmediateCrash();'))

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_compositor_that_keeps_running_never_crashes(self):
        self.assertEqual(run_scenario('healthy'), '0')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_stuck_compositor_with_a_live_gpu_main_thread_crashes_after_a_full_watchdog_timeout(self):
        self.assertEqual(run_scenario('hang'), '3')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_stuck_gpu_main_thread_is_left_to_the_gpu_watchdog(self):
        self.assertEqual(run_scenario('gpu_main_hangs_too'), '0')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_it_waits_out_a_suspend_and_the_minute_after_resume(self):
        self.assertEqual(run_scenario('suspended'), '75')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_checks_that_run_late_never_count(self):
        self.assertEqual(run_scenario('late_checks'), '0')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_an_attached_debugger_skips_the_crash_on_windows(self):
        self.assertEqual(run_scenario('hang', windows=True), '0')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_stopping_it_ends_the_timer_and_the_power_observer(self):
        self.assertEqual(run_scenario('stop'), '1 1')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_main_thread_beat_from_an_earlier_hang_does_not_shorten_the_next_one(self):
        self.assertEqual(run_scenario('main_beat_from_an_old_hang'), '2')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_stuck_gpu_main_thread_gets_one_beat_not_a_pile(self):
        self.assertEqual(run_scenario('one_main_beat_at_a_time'), '1')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_compositor_that_recovers_between_checks_never_crashes(self):
        self.assertEqual(run_scenario('intermittent'), '0')

    @unittest.skipUnless(shutil.which('clang++'), 'requires clang++')
    def test_a_late_check_restarts_the_count(self):
        self.assertEqual(run_scenario('stuck_then_late'), '0')


if __name__ == '__main__':
    unittest.main()
