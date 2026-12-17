from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


def method(source, signature):
    start = source.index(signature)
    return source[start:source.index('\n}', start) + 2]


def callback(source, constructor):
    start = source.index('[](', source.index(constructor))
    return source[start:source.index('},', start) + 1]


class PipLifecycleTests(unittest.TestCase):
    def test_hide_blocks_input_and_cancels_the_press_across_reopen(self):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        tests = Path(__file__).resolve().parent
        pip = tests.parent / 'pip'
        overlay = (pip / 'ac_pip_window.cc').read_text()
        progress = (pip / 'ac_pip_controls.cc').read_text()
        patch = tests.parent.parents[4] / 'patches/chromium-pip-overlay-window.patch'
        chromium = '\n'.join(line[1:] for line in patch.read_text().splitlines() if line.startswith((' ', '+')))
        with tempfile.TemporaryDirectory(prefix='ardia-pip-fade-') as directory:
            root = Path(directory)
            methods = overlay[overlay.index('void ArdiaVideoOverlayWindow::ShowInactive'):
                              overlay.index('void ArdiaVideoOverlayWindow::HideIdleControlsUnlessPointerOnControl')]
            actions = ('TogglePlayPause', 'Replay10Seconds', 'Forward10Seconds', 'SeekForProgressBarInteraction')
            callbacks = '\n'.join(method(chromium, 'void VideoOverlayWindowViews::' + name + '(') for name in actions)
            (root / 'playback.inc').write_text(callbacks.replace('VideoOverlayWindowViews::', ''))
            mute = callback(chromium, 'std::make_unique<ToggleMuteButton>')
            back = callback(overlay, 'std::make_unique<ArdiaBackToTabButton>')
            (root / 'buttons.inc').write_text(f'auto mute = {mute};\nauto back = {back};\n')
            (root / 'overlay.inc').write_text(methods.replace(' ArdiaVideoOverlayWindow::', ' '))
            (root / 'progress.inc').write_text(progress[progress.index('bool ArdiaProgressBar::OnMousePressed'):
                                                        progress.index('ui::Cursor ArdiaProgressBar::GetCursor')])
            binary = root / 'fixture'
            subprocess.run([compiler, '-std=c++20', '-Wall', '-Wextra', '-Werror', '-Wno-unused-parameter', '-I', directory,
                            str(tests / 'pip_fade.cc'), '-o', str(binary)], check=True)
            for control in ('play', 'replay', 'forward', 'seek', 'mute', 'back', 'close'):
                for scenario in ('before-reset', 'during', 'held', 'reopen', 'player-gone'):
                    with self.subTest(control=control, scenario=scenario):
                        subprocess.run([str(binary), control, scenario], check=True, timeout=3)

    def test_pending_placement_cancels_on_hide_destroy_input_drag_resize_and_timeout(self):
        compiler = shutil.which('c++')
        if not compiler:
            self.skipTest('C++ compiler unavailable')
        source = (Path(__file__).resolve().parents[1] / 'pip/ac_pip_linux.cc').read_text()
        start = source.index('void ResizeFromNearestCorner(')
        end = source.index('\n};\n', source.index('class HyprlandPlacement :')) + len('\n};\n')
        observer = source[start:end]
        prelude = r'''
#include <algorithm>
#include <cassert>
#include <deque>
#include <functional>
#include <memory>
#include <optional>
#include <set>
#include <string>
#include <tuple>
#include <utility>
#include <vector>
#include <unistd.h>
#define FROM_HERE 0
template<class T> using raw_ptr = T*;
template<class T> using scoped_refptr = std::shared_ptr<T>;
namespace gfx {
struct Point {int a,b;int x()const{return a;}int y()const{return b;}};
struct Size {
 int w,h;
 int width()const{return w;}
 int height()const{return h;}
 bool operator==(const Size&)const=default;
};
struct Rect {
 int l,t;
 Size s;
 Rect(int x,int y,int w,int h):l(x),t(y),s{w,h}{}
 Rect(Point p,Size v):l(p.a),t(p.b),s(v){}
 int x()const{return l;}
 int y()const{return t;}
 int width()const{return s.w;}
 int height()const{return s.h;}
 int right()const{return l+s.w;}
 int bottom()const{return t+s.h;}
 Size size()const{return s;}
 Point origin()const{return {l,t};}
 Point CenterPoint()const{return {l+s.w/2,t+s.h/2};}
 void set_x(int x){l=x;}
 void set_y(int y){t=y;}
 void AdjustToFit(const Rect& r){
  s={std::min(s.w,r.s.w),std::min(s.h,r.s.h)};
  l=std::clamp(l,r.l,r.right()-s.w);t=std::clamp(t,r.t,r.bottom()-s.h);
 }
};
}
namespace ui {
struct Event {};
enum class EventType { kMousePressed, kKeyPressed, kTouchPressed, kMousewheel, kScroll };
struct EventObserver { virtual ~EventObserver()=default; virtual void OnEvent(const Event&) {} };
}
namespace base {
int now=0;
struct TimeTicks {
 int n=0;
 static TimeTicks Now() { return {now}; }
 friend TimeTicks operator+(TimeTicks t,int d) {return {t.n+d};}
 auto operator<=>(const TimeTicks&)const=default;
};
int Seconds(int n){return n*1000;}
int Milliseconds(int n){return n;}
template<class T> struct WeakPtr {
 T* value;
 std::weak_ptr<int> generation;
 explicit operator bool() const {return !generation.expired();}
 T* get()const{return value;}
};
template<class T> struct WeakPtrFactory {
 T* value;
 std::shared_ptr<int> generation=std::make_shared<int>(0);
 explicit WeakPtrFactory(T* v):value(v){}
 WeakPtr<T> GetWeakPtr(){return {value,generation};}
 void InvalidateWeakPtrs(){generation=std::make_shared<int>(0);}
};
template<class M,class T> auto BindOnce(M method,WeakPtr<T> weak) {
 return [=](auto&&...args){if(weak)std::invoke(method,weak.get(),std::forward<decltype(args)>(args)...);};
}
template<class F,class... A> requires(!std::is_member_function_pointer_v<F>)
auto BindOnce(F f,A...args){return std::bind_front(f,std::move(args)...);}
using RepeatingClosure=std::function<void()>;
struct OneShotTimer {
 std::function<void()> action;
 static inline std::set<OneShotTimer*> timers;
 OneShotTimer(){timers.insert(this);}
 ~OneShotTimer(){timers.erase(this);}
 void Stop(){action=nullptr;}
 template<class F> void Start(int,int,F f){action=std::move(f);}
};
void Timers(){for(auto* t:OneShotTimer::timers)if(t->action){auto f=std::move(t->action);f();}}
struct MayBlock {};
enum class TaskShutdownBehavior {SKIP_ON_SHUTDOWN};
struct Traits {Traits(MayBlock,TaskShutdownBehavior){}};
std::deque<std::function<void()>> tasks;
struct SequencedTaskRunner {
 template<class F> void PostTask(int,F f){tasks.push_back(std::move(f));}
};
struct ThreadPool {
 static std::shared_ptr<SequencedTaskRunner> CreateSequencedTaskRunner(Traits){return std::make_shared<SequencedTaskRunner>();}
 template<class F,class R> static void PostTaskAndReplyWithResult(int,Traits,F f,R reply){
  tasks.push_back([f=std::move(f),reply=std::move(reply)]()mutable{reply(f());});
 }
};
void Replies(){while(!tasks.empty()){auto f=std::move(tasks.front());tasks.pop_front();f();}}
template<class W,class O> struct ScopedObservation {
 O* observer;
 W* widget=nullptr;
 explicit ScopedObservation(O* o):observer(o){}
 ~ScopedObservation(){Reset();}
 void Observe(W* w){widget=w;w->AddObserver(observer);}
 void Reset(){if(widget){widget->RemoveObserver(observer);widget=nullptr;}}
};
}
namespace views {
struct Widget;
struct WidgetObserver {
 virtual ~WidgetObserver()=default;
 virtual void OnWidgetVisibilityChanged(Widget*,bool){}
 virtual void OnWidgetBoundsChanged(Widget*,const gfx::Rect&){}
 virtual void OnWidgetDestroying(Widget*){}
 virtual void OnWidgetDestroyed(Widget*){}
 virtual void OnWidgetUserDragStarted(Widget*){}
 virtual void OnWidgetUserResizeStarted(Widget*){}
};
struct Widget {
 bool visible=false;
 void* property=nullptr;
 gfx::Rect bounds{0,0,600,338};
 std::set<WidgetObserver*> observers;
 void SetNativeWindowProperty(const char*,void* value){property=value;}
 gfx::Rect GetWindowBoundsInScreen(){return bounds;}
 void SetSize(gfx::Size s){bounds={{0,0},s};auto copy=observers;for(auto* o:copy)o->OnWidgetBoundsChanged(this,bounds);}
 void AddObserver(WidgetObserver* o){observers.insert(o);}
 void RemoveObserver(WidgetObserver* o){observers.erase(o);}
 bool IsVisible(){return visible;}
 void Show(bool v){visible=v;auto copy=observers;for(auto* o:copy)o->OnWidgetVisibilityChanged(this,v);}
 ~Widget(){auto copy=observers;for(auto* o:copy)o->OnWidgetDestroying(this);for(auto* o:copy)o->OnWidgetDestroyed(this);}
 void Drag(){auto copy=observers;for(auto* o:copy)o->OnWidgetUserDragStarted(this);}
 void Resize(){auto copy=observers;for(auto* o:copy)o->OnWidgetUserResizeStarted(this);}
};
}
namespace display {
struct Display {gfx::Rect area;gfx::Rect work_area()const{return area;}};
struct Screen {
 static Screen* Get(){static Screen s;return &s;}
 std::vector<Display> GetAllDisplays(){return {{{0,0,2560,1440}},{{2560,0,1280,720}}};}
};
const Display* FindDisplayNearestPoint(const std::vector<Display>& all,gfx::Point p){return &all[p.x()>=2560];}
}
namespace aura {
struct Env {
 std::set<ui::EventObserver*> observers;
 static bool HasInstance(){return true;}
 static Env* GetInstance(){static Env e;return &e;}
 void AddEventObserver(ui::EventObserver* o,Env*,std::set<ui::EventType>){observers.insert(o);}
 void RemoveEventObserver(ui::EventObserver* o){observers.erase(o);}
 void Input(){auto copy=observers;for(auto* o:copy)o->OnEvent({});}
};
}
struct Rectangle {int x,y,width,height;bool operator==(const Rectangle&)const=default;};
struct Connection {bool valid=true;explicit operator bool()const{return valid;}};
struct HyprlandWindow {std::string address;Rectangle bounds;};
struct PlacementSnapshot {std::optional<Rectangle> bounds;Connection connection;};
int moves=0;
int fits=0;
std::vector<Rectangle> resizes;
Rectangle bounds{1280,38,600,338};
PlacementSnapshot InspectHyprland(const std::string&,const std::string&,int){return {bounds,{true}};}
std::optional<HyprlandWindow> FindHyprlandWindow(const std::string&,const std::string&,int){
 return HyprlandWindow{"address",bounds};
}
namespace ardia::pip_linux {
std::string PlacementCommand(const std::string&,int,const Rectangle&){return "move";}
void SendHyprland(Connection,const std::string&){++moves;}
std::string ResizeCommand(const std::string& address,const Rectangle& to){resizes.push_back(to);return address;}
std::optional<std::string> RequestHyprland(const std::string&,const std::string&){return "ok";}
}
'''
        checks = r'''
void tick(){base::Timers();base::Replies();}
void reset(){base::now=0;moves=0;fits=0;resizes.clear();bounds={1280,38,600,338};assert(base::tasks.empty());}
int main(){
 reset();
 {
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.Show(true);tick();assert(moves==0);tick();assert(moves==1);
  w.Show(false);w.Show(true);tick();assert(moves==1);
  tick();assert(moves==2);
 }
 reset();
 {
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.Show(true);tick();base::Timers();
  w.Show(false);w.Show(true);
  base::Replies();assert(moves==0);
  tick();assert(moves==0);
  tick();assert(moves==1);
 }
 reset();
 {
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.Show(true);tick();aura::Env::GetInstance()->Input();
  w.Show(true);tick();assert(moves==0);
 }
 for(int cancellation=0;cancellation<6;++cancellation){
  reset();
  auto w=std::make_unique<views::Widget>();
  new HyprlandPlacement(w.get(),"socket","identity",[]{++fits;});
  w->Show(true);tick();base::Timers();
  assert(!base::tasks.empty());
  if(cancellation==0)w->Show(false);
  if(cancellation==1)w.reset();
  if(cancellation==2)aura::Env::GetInstance()->Input();
  if(cancellation==3)w->Drag();
  if(cancellation==4)w->Resize();
  if(cancellation==5)base::now=1001;
  base::Replies();tick();assert(moves==0);
 }
 reset();
 {
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.Show(true);tick();bounds.width=800;tick();assert(moves==0);
  tick();assert(moves==1);
 }
 reset();
 {
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.SetSize({512,288});tick();assert(fits==0);
  w.Show(true);
  w.SetSize({600,338});w.SetSize({640,360});aura::Env::GetInstance()->Input();
  tick();assert(fits==1);
  w.SetSize({600,338});w.Show(false);tick();assert(fits==1);
  w.Show(true);base::now=1001;
  w.SetSize({640,360});tick();assert(fits==1);
 }
 const auto resized=[](Rectangle from,gfx::Size size){
  reset();
  views::Widget w;
  new HyprlandPlacement(&w,"socket","identity",[]{++fits;});
  w.Show(true);
  w.SetSize(size);
  bounds=from;
  static_cast<HyprlandPlacement*>(w.property)->Resize();
  base::Replies();
  return resizes;
 };
 using Sent=std::vector<Rectangle>;
 assert((resized({2252,1132,288,288},{512,288})==Sent{{2028,1132,512,288}}));
 assert((resized({20,1132,288,288},{284,505})==Sent{{20,915,284,505}}));
 assert((resized({2252,60,288,288},{512,288})==Sent{{2028,60,512,288}}));
 assert((resized({-100,20,288,288},{512,288})==Sent{{0,20,512,288}}));
 assert((resized({2600,40,288,288},{512,288})==Sent{{2600,40,512,288}}));
 assert(resized({20,20,512,288},{512,288}).empty());
 reset();
 assert(aura::Env::GetInstance()->observers.empty());
 assert(base::OneShotTimer::timers.empty());
}
'''
        with tempfile.TemporaryDirectory(prefix='ardia-pip-lifetime-') as directory:
            cpp = Path(directory) / 'lifetime.cc'
            binary = Path(directory) / 'lifetime'
            cpp.write_text(prelude + observer + checks)
            subprocess.run([compiler, '-std=c++23', '-Wall', '-Wextra', '-Werror',
                            str(cpp), '-o', str(binary)], check=True)
            subprocess.run([str(binary)], check=True, timeout=3)


if __name__ == '__main__':
    unittest.main()
