#include <fcntl.h>
#include <poll.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#include <algorithm>
#include <cassert>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <functional>
#include <limits>
#include <optional>
#include <sstream>
#include <string>
#include <vector>

#include "ardia/linux/ac_linux_hand_off.cc"
#include "ardia/linux/ac_linux_open_urls.cc"

namespace hand_off = ardiacore::linux_hand_off;

namespace {

using Strings = std::vector<std::string>;
using namespace std::string_literals;

constexpr int64_t kStart = 1000;

class ScriptedPacer final : public hand_off::Pacer {
 public:
  int64_t now = kStart;
  int sleeps = 0;
  int polls = 0;
  int interrupted_polls = 0;
  Strings events;
  std::function<void()> on_sleep;
  std::function<void()> on_poll;

  int64_t Now() override { return now; }

  void Sleep(int64_t milliseconds) override {
    events.push_back("sleep");
    now += milliseconds;
    ++sleeps;
    if (on_sleep) on_sleep();
  }

  int Poll(pollfd* fds, nfds_t count, int milliseconds) override {
    events.push_back("poll");
    ++polls;
    if (interrupted_polls > 0) {
      --interrupted_polls;
      errno = EINTR;
      return -1;
    }
    if (on_poll) on_poll();
    const int ready = poll(fds, count, 0);
    if (ready == 0) now += milliseconds;
    return ready;
  }
};

std::string Read(const std::string& path) {
  std::ifstream file(path);
  std::stringstream text;
  text << file.rdbuf();
  return text.str();
}

void Write(const std::string& path, const std::string& text) {
  std::ofstream file(path, std::ios::trunc);
  file << text;
}

std::string Made(const std::string& folder) {
  assert(mkdir(folder.c_str(), 0700) == 0 || errno == EEXIST);
  return folder;
}

std::string Mine() {
  return std::to_string(getpid()) + "\n";
}

bool StartsWith(const std::string& text, const std::string& prefix) {
  return text.rfind(prefix, 0) == 0;
}

bool Has(const std::string& text, const std::string& part) {
  return text.find(part) != std::string::npos;
}

hand_off::Descriptor HoldExclusive(const std::string& path, const std::string& pid) {
  hand_off::Descriptor fd(open(path.c_str(), O_RDWR | O_CREAT | O_CLOEXEC, 0600));
  assert(fd.valid());
  assert(flock(fd.get(), LOCK_EX | LOCK_NB) == 0);
  assert(ftruncate(fd.get(), 0) == 0);
  assert(pwrite(fd.get(), pid.data(), pid.size(), 0) == static_cast<ssize_t>(pid.size()));
  return fd;
}

bool Locked(const std::string& path) {
  hand_off::Descriptor fd(open(path.c_str(), O_RDONLY | O_CLOEXEC));
  assert(fd.valid());
  if (flock(fd.get(), LOCK_EX | LOCK_NB) == 0) return false;
  assert(errno == EWOULDBLOCK);
  return true;
}

class Server {
 public:
  Server(const std::string& path, int backlog) {
    listener_ = hand_off::Descriptor(socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0));
    assert(listener_.valid());
    sockaddr_un address = {};
    address.sun_family = AF_UNIX;
    assert(path.size() < sizeof(address.sun_path));
    memcpy(address.sun_path, path.data(), path.size());
    assert(bind(listener_.get(), reinterpret_cast<const sockaddr*>(&address), sizeof(address)) == 0);
    assert(listen(listener_.get(), backlog) == 0);
  }

  std::function<std::string(const std::string& line, size_t index)> answer;
  bool hang_up = false;
  bool accepting = true;
  Strings lines;

  void Pump() {
    if (!peer_.valid() && accepting) {
      const int fd = accept4(listener_.get(), nullptr, nullptr, SOCK_CLOEXEC | SOCK_NONBLOCK);
      if (fd >= 0) peer_ = hand_off::Descriptor(fd);
    }
    if (!peer_.valid()) return;
    char chunk[4096];
    for (;;) {
      const ssize_t count = recv(peer_.get(), chunk, sizeof(chunk), MSG_DONTWAIT);
      if (count <= 0) break;
      buffer_.append(chunk, static_cast<size_t>(count));
    }
    for (size_t newline = buffer_.find('\n'); newline != std::string::npos; newline = buffer_.find('\n')) {
      lines.push_back(buffer_.substr(0, newline + 1));
      buffer_.erase(0, newline + 1);
      if (hang_up) {
        peer_ = hand_off::Descriptor();
        return;
      }
      if (answer) Send(answer(lines.back(), lines.size()));
    }
  }

  void Send(const std::string& text) {
    if (text.empty()) return;
    assert(send(peer_.get(), text.data(), text.size(), MSG_NOSIGNAL) == static_cast<ssize_t>(text.size()));
  }

  int listener() const { return listener_.get(); }

 private:
  hand_off::Descriptor listener_;
  hand_off::Descriptor peer_;
  std::string buffer_;
};

std::string Opened(size_t id) {
  return "{\"id\":" + std::to_string(id) + ",\"result\":{\"opened\":true}}\n";
}

std::string OpenedCount(size_t id, size_t count) {
  return "{\"id\":" + std::to_string(id) + ",\"result\":{\"opened\":" + std::to_string(count) + "}}\n";
}

std::string Unknown(size_t id, const std::string& method) {
  return "{\"id\":" + std::to_string(id) + ",\"error\":{\"code\":\"unknown_method\",\"message\":\"There's no method " +
         method + ".\"}}\n";
}

bool Asks(const std::string& line, const std::string& method) {
  return Has(line, "\"method\":\"" + method + "\"");
}

size_t BatchSize(const std::string& line) {
  if (!Asks(line, "open_urls")) return 0;
  const std::optional<hand_off::Json> request = hand_off::JsonReader(line.substr(0, line.size() - 1)).Document();
  assert(request);
  const hand_off::Json* params = request->Find("params");
  assert(params);
  const hand_off::Json* urls = params->Find("urls");
  assert(urls && urls->kind == hand_off::Json::Kind::kArray);
  return urls->items.size();
}

std::string Opens(const std::string& line, size_t index) {
  const size_t batch = BatchSize(line);
  return batch > 0 ? OpenedCount(index, batch) : Opened(index);
}

std::string LaunchOnlyRefusal(size_t id) {
  return "{\"id\":" + std::to_string(id) + ",\"error\":{\"code\":\"refused\",\"message\":\"" +
         std::string(hand_off::kLaunchOnlyRefusal) + "\"}}\n";
}

std::string BeforeBatchesToALaunch(const std::string& line, size_t index) {
  if (Asks(line, "open_urls") || Asks(line, "open_window")) return LaunchOnlyRefusal(index);
  return Opened(index);
}

std::string BeforeBatches(const std::string& line, size_t index) {
  if (Asks(line, "open_urls")) return Unknown(index, "open_urls");
  if (Asks(line, "open_window")) return Unknown(index, "open_window");
  return Opened(index);
}

hand_off::Launch LaunchFor(const std::string& directory, Strings urls, Strings argv = {"ardia"}) {
  return hand_off::Launch{directory, std::move(argv), [urls] { return urls; }};
}

hand_off::LockState Held(std::string*) {
  return hand_off::LockState::kHeld;
}

hand_off::Holder Me() {
  return [] { return std::optional<pid_t>(getpid()); };
}

void EngineLock(const std::string& directory) {
  const std::string folder = directory + "/new/data";
  ScriptedPacer pacer;
  hand_off::EngineLock lock;
  const hand_off::Outcome outcome = hand_off::ClaimEngine(folder, &lock);
  assert(outcome.verdict == hand_off::Verdict::kContinue);
  assert(outcome.out.empty() && outcome.err.empty());
  assert(lock.fd.valid() && lock.ours);
  int releases = 0;
  const hand_off::Outcome after =
      hand_off::HandOffAfterSingleton(LaunchFor(folder, {"https://a/"}), pacer, &lock, [&] { ++releases; });
  assert(after.verdict == hand_off::Verdict::kContinue);
  assert(after.out.empty() && after.err.empty());
  assert(releases == 0);
  assert(lock.ours);
  assert(pacer.events.empty());
  const std::string path = folder + "/ardia-engine.lock";
  struct stat status = {};
  assert(lstat(path.c_str(), &status) == 0);
  assert(S_ISREG(status.st_mode) && (status.st_mode & 0777) == 0600 && status.st_nlink == 1);
  assert(stat(folder.c_str(), &status) == 0 && (status.st_mode & 0777) == 0700);
  assert(Read(path) == Mine());
  assert((fcntl(lock.fd.get(), F_GETFD) & FD_CLOEXEC) != 0);
  assert(Locked(path));
  const std::string app_lock = folder + "/ardia.lock";
  hand_off::Descriptor claim(open(app_lock.c_str(), O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0666));
  assert(claim.valid());
  assert(flock(claim.get(), LOCK_EX | LOCK_NB) == 0);
  lock.fd = hand_off::Descriptor();
  assert(!Locked(path));
}

void EngineLockRefused(const std::string& directory) {
  const std::string path = directory + "/ardia-engine.lock";
  const auto refused = [&](const std::string& why) {
    hand_off::EngineLock lock;
    const hand_off::Outcome outcome = hand_off::ClaimEngine(directory, &lock);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == "Ardia hand-off: Ardia didn't start because " + path + why + ", so it can't be the lock.");
    assert(!lock.fd.valid() && !lock.ours);
  };
  Write(directory + "/target", "");
  assert(symlink((directory + "/target").c_str(), path.c_str()) == 0);
  refused(" is a link");
  assert(Read(directory + "/target").empty());
  assert(unlink(path.c_str()) == 0);
  assert(mkdir(path.c_str(), 0700) == 0);
  refused(" isn't a regular file");
  assert(rmdir(path.c_str()) == 0);
  assert(mkfifo(path.c_str(), 0600) == 0);
  refused(" isn't a regular file");
  assert(unlink(path.c_str()) == 0);
  assert(link((directory + "/target").c_str(), path.c_str()) == 0);
  refused(" has other names");
}

void Earlier(const std::string& directory) {
  const std::string path = directory + "/ardia.lock";
  int releases = 0;
  const auto release = [&] { ++releases; };
  ScriptedPacer pacer;
  assert(hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/"}), pacer, release, true).verdict ==
         hand_off::Verdict::kContinue);
  assert(releases == 0);
  Write(path, "999999\n");
  assert(hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/"}), pacer, release, true).verdict ==
         hand_off::Verdict::kContinue);
  assert(releases == 0);
  assert(!Locked(path));
  hand_off::Descriptor shared(open(path.c_str(), O_RDONLY | O_CLOEXEC));
  assert(flock(shared.get(), LOCK_SH | LOCK_NB) == 0);
  assert(hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/"}), pacer, release, true).verdict ==
         hand_off::Verdict::kContinue);
  shared = hand_off::Descriptor();
  assert(pacer.events.empty());
  assert(unlink(path.c_str()) == 0);
  assert(symlink((directory + "/elsewhere").c_str(), path.c_str()) == 0);
  const hand_off::Outcome link = hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/"}), pacer, release, true);
  assert(link.verdict == hand_off::Verdict::kFailed);
  assert(link.err == "Ardia hand-off: Ardia didn't start because " + path + " is a link, so it can't be the lock.");
  assert(releases == 1);
  assert(pacer.events.empty());
}

void EarlierReleasesFirst(const std::string& directory) {
  const std::string path = directory + "/ardia.lock";
  hand_off::Descriptor earlier = HoldExclusive(path, Mine());
  ScriptedPacer pacer;
  const auto release = [&] { pacer.events.push_back("release"); };
  int bound_after = 4;
  std::optional<Server> server;
  pacer.on_sleep = [&] {
    if (--bound_after == 0) {
      server.emplace(directory + "/ArdiaControl.sock", 8);
      server->answer = Opens;
    }
  };
  pacer.on_poll = [&] {
    if (server) server->Pump();
  };
  const hand_off::Outcome outcome =
      hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/", "https://b/"}), pacer, release, false);
  assert(outcome.verdict == hand_off::Verdict::kHandedOff);
  assert(outcome.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " +
                            directory + ", so it opened the 2 links.");
  assert(pacer.events.front() == "release");
  assert(std::count(pacer.events.begin(), pacer.events.end(), "release") == 1);
  assert(pacer.sleeps == 4);
  assert((server->lines == Strings{hand_off::OpenUrlsRequest(1, {"https://a/", "https://b/"})}));
  assert(Locked(path));
}

void EarlierQuits(const std::string& directory) {
  const std::string path = directory + "/ardia.lock";
  hand_off::Descriptor earlier = HoldExclusive(path, Mine());
  ScriptedPacer pacer;
  int releases = 0;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == 3) earlier = hand_off::Descriptor();
  };
  const hand_off::Outcome outcome =
      hand_off::HandOffToEarlier(LaunchFor(directory, {"https://a/"}), pacer, [&] { ++releases; }, false);
  assert(outcome.verdict == hand_off::Verdict::kFailed);
  assert(outcome.err == "Ardia hand-off: An earlier Ardia was using " + directory +
                            " but quit before it took this launch. Open Ardia again.");
  assert(releases == 1);
  assert(pacer.sleeps == 3);
  assert(!Locked(path));
}

void Requests() {
  auto launch = LaunchFor("folder", {"https://a/"});
  launch.activation.token = "abc\"123";
  assert(hand_off::FirstRequest(launch) ==
         "{\"id\":1,\"method\":\"open_url\",\"params\":{\"url\":\"https://a/\"},\"activationToken\":\"abc\\\"123\"}\n");
  launch.activation.background = true;
  assert(hand_off::FirstRequest(launch)->ends_with(",\"focus\":false}\n"));
  assert(hand_off::OpenUrlRequest(1, "https://example.com/") ==
         "{\"id\":1,\"method\":\"open_url\",\"params\":{\"url\":\"https://example.com/\"}}\n");
  assert(hand_off::OpenUrlRequest(12, std::string("a\"b\\c\nd\x01\x7f", 9)) ==
         "{\"id\":12,\"method\":\"open_url\",\"params\":{\"url\":\"a\\\"b\\\\c\\u000ad\\u0001\\u007f\"}}\n");
  assert(hand_off::OpenUrlsRequest(3, {"https://b/", "https://a/\"x"}) ==
         "{\"id\":3,\"method\":\"open_urls\",\"params\":{\"urls\":[\"https://b/\",\"https://a/\\\"x\"]}}\n");
  assert(hand_off::OpenWindowRequest(1, false, {}) ==
         "{\"id\":1,\"method\":\"open_window\",\"params\":{\"private\":false,\"urls\":[]}}\n");
  assert(hand_off::OpenWindowRequest(2, true, {"chrome://version/", "https://a/"}) ==
         "{\"id\":2,\"method\":\"open_window\",\"params\":{\"private\":true,\"urls\":[\"chrome://version/\",\"https://a/\"]}}\n");
  assert(hand_off::LinksRequest(1, {"https://a/"}) == hand_off::OpenUrlRequest(1, "https://a/"));
  assert(hand_off::LinksRequest(1, {"https://b/", "https://a/"}) == hand_off::OpenUrlsRequest(1, {"https://b/", "https://a/"}));
  assert(!hand_off::SentAsOneBatch({}) && !hand_off::SentAsOneBatch({"https://a/"}));
  const Strings huge(40, "https://a/" + std::string(ardia::linux_open_urls::kUrlBytes - 20, 'a'));
  assert(hand_off::OpenUrlsRequest(1, huge).size() > hand_off::kLineLimit);
  assert(!hand_off::SentAsOneBatch(huge));
  assert(hand_off::LinksRequest(1, huge) == hand_off::OpenUrlRequest(1, huge.front()));
}

void Plans() {
  using Kind = hand_off::Plan::Kind;
  const hand_off::Plan bare = hand_off::PlanLaunch({"ardia"}, {});
  assert(bare.kind == Kind::kWindow && bare.bare && !bare.private_window && bare.window_urls.empty() && bare.reason.empty());
  const hand_off::Plan links = hand_off::PlanLaunch({"ardia"}, {"https://b/", "https://a/"});
  assert(links.kind == Kind::kLinks && links.takeable.urls == (Strings{"https://b/", "https://a/"}));
  const hand_off::Plan foreign = hand_off::PlanLaunch({"ardia"}, {"https://a/", "chrome://settings/", ""});
  assert(foreign.kind == Kind::kWindow && !foreign.bare && !foreign.private_window);
  assert(foreign.window_urls == (Strings{"https://a/", "chrome://settings/"}));
  assert(foreign.reason == "it takes only http, https and file links from other apps");
  assert(foreign.unread == 1 && !foreign.switched);
  const hand_off::Plan unreadable = hand_off::PlanLaunch({"ardia"}, {"https://a/", ""});
  assert(unreadable.kind == Kind::kLinks && unreadable.takeable.urls == (Strings{"https://a/"}));
  assert(unreadable.takeable.asked == 2 && unreadable.takeable.unsupported == 1);
  const hand_off::Plan nothing_read = hand_off::PlanLaunch({"ardia"}, {"", ""});
  assert(nothing_read.kind == Kind::kLinks && nothing_read.takeable.urls.empty());
  const hand_off::Plan unread_window = hand_off::PlanLaunch({"ardia", "--new-window"}, {""});
  assert(unread_window.kind == Kind::kWindow && unread_window.switched && unread_window.window_urls.empty());
  assert(unread_window.unread == 1 && !unread_window.bare);
  const hand_off::Plan search = hand_off::PlanLaunch({"ardia"}, {"? launch words"});
  assert(search.kind == Kind::kWindow && search.window_urls == (Strings{"? launch words"}));
  Strings crowded(65, "https://a/");
  crowded.push_back("mailto:a@b.c");
  assert(hand_off::PlanLaunch({"ardia"}, crowded).kind == Kind::kLinks);
  const hand_off::Plan incognito = hand_off::PlanLaunch({"ardia", " --incognito "}, {});
  assert(incognito.kind == Kind::kWindow && incognito.private_window && !incognito.bare && incognito.window_urls.empty());
  assert(incognito.reason == "--incognito needs a launch of its own");
  const hand_off::Plan app = hand_off::PlanLaunch({"ardia", "--app=https://app.example/"}, {});
  assert(app.kind == Kind::kWindow && !app.private_window && app.window_urls == (Strings{"https://app.example/"}));
  const hand_off::Plan both = hand_off::PlanLaunch({"ardia", "-new-window", "--incognito"}, {"", "https://a/"});
  assert(both.kind == Kind::kWindow && both.private_window && both.window_urls == (Strings{"https://a/"}));
  assert(both.reason == "--new-window needs a launch of its own");
  const hand_off::Plan guest = hand_off::PlanLaunch({"ardia", "--new-window", "--guest"}, {"https://a/"});
  assert(guest.kind == Kind::kRefuse && guest.reason == "--guest needs a launch of its own");
  const hand_off::Plan escaped = hand_off::PlanLaunch({"ardia", "--", "--incognito"}, {"https://a/"});
  assert(escaped.kind == Kind::kLinks);
  const hand_off::Plan flood = hand_off::PlanLaunch({"ardia", "--incognito"}, Strings(65, "https://a/"));
  assert(flood.kind == Kind::kRefuse && flood.reason == "it takes at most 64 links at once from another app");
}

struct Running {
  std::string directory;
  hand_off::Descriptor engine;
  Server server;
  ScriptedPacer pacer;

  Running(const std::string& folder, const std::string& pid, int backlog = 8)
      : directory(Made(folder)),
        engine(HoldExclusive(folder + "/ardia-engine.lock", pid)),
        server(folder + "/ArdiaControl.sock", backlog) {
    server.answer = Opens;
    pacer.on_poll = [this] { server.Pump(); };
  }

  hand_off::Outcome HandOff(Strings urls, Strings argv = {"ardia"}, bool owner_seen = false) {
    hand_off::EngineLock lock;
    const hand_off::Outcome claimed = hand_off::ClaimEngine(directory, &lock);
    assert(claimed.verdict == hand_off::Verdict::kContinue);
    assert(claimed.out.empty() && claimed.err.empty());
    assert(lock.fd.valid() && !lock.ours);
    lock.profile_owner_seen = owner_seen;
    assert(server.lines.empty());
    const size_t start = pacer.events.size();
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor(directory, std::move(urls), std::move(argv)), pacer, &lock, [this] { pacer.events.push_back("release"); });
    const auto from = pacer.events.begin() + static_cast<std::ptrdiff_t>(start);
    const auto release = std::find(from, pacer.events.end(), "release");
    assert(release != pacer.events.end());
    assert(std::all_of(from, release, [](const std::string& event) { return event == "sleep" || event == "poll"; }));
    assert(std::count(from, pacer.events.end(), "release") == 1);
    grace_sleeps = static_cast<int>(release - from);
    assert(!lock.ours);
    return outcome;
  }

  int grace_sleeps = 0;
};

std::string Refusal(const std::string& directory, const std::string& why) {
  return "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is using " + directory +
         " and this launch couldn't hand off to it, because " + why + ". Quit it first, or pass --data-dir to run another.";
}

void Deliver(const std::string& directory) {
  Running running(directory, Mine());
  running.pacer.interrupted_polls = 2;
  const Strings urls = {"https://example.com/", "file:///tmp/a%20b.html"};
  const hand_off::Outcome outcome = running.HandOff(urls);
  assert(outcome.verdict == hand_off::Verdict::kHandedOff);
  assert(outcome.err.empty());
  assert(outcome.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " +
                            directory + ", so it opened the 2 links.");
  assert((running.server.lines == Strings{hand_off::OpenUrlsRequest(1, urls)}));
  assert(running.pacer.sleeps == 0);
  assert(running.pacer.now == kStart);
  Running one(directory + "/one", Mine());
  assert(one.HandOff({"https://a/"}).out ==
         "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
             "/one, so it opened the link.");
  Running none(directory + "/none", Mine());
  const hand_off::Outcome bare = none.HandOff({});
  assert(bare.verdict == hand_off::Verdict::kHandedOff);
  assert(bare.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
                         "/none, so it opened a new window.");
  assert((none.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {})}));
  Running many(directory + "/many", Mine());
  const hand_off::Outcome capped = many.HandOff(Strings(70, "https://a/"));
  assert(capped.verdict == hand_off::Verdict::kFailed);
  assert(capped.err == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
                           "/many, but it opened only 64 of 70 links, because it takes at most 64 links at once from "
                           "another app.");
  assert((many.server.lines == Strings{hand_off::OpenUrlsRequest(1, Strings(64, "https://a/"))}));
  Running mixed(directory + "/mixed", Mine());
  Strings links(65, "https://a/");
  links.push_back("mailto:a@b.c");
  assert(mixed.HandOff(links).err ==
         "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
             "/mixed, but it opened only 64 of 66 links, because it takes at most 64 links at once, and only http, https "
             "and file links, from another app.");
  assert(mixed.server.lines.size() == 1);
  Running odd(directory + "/odd", Mine());
  const hand_off::Outcome foreign = odd.HandOff({"https://a/", "mailto:a@b.c"});
  assert(foreign.verdict == hand_off::Verdict::kHandedOff);
  assert(foreign.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
                            "/odd, so it opened the 2 links in a new window.");
  assert((odd.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {"https://a/", "mailto:a@b.c"})}));
}

void Batch(const std::string& directory) {
  const Strings urls = {"https://c/", "https://a/", "https://b/"};
  Running running(directory, Mine());
  const hand_off::Outcome outcome = running.HandOff(urls);
  assert(outcome.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
                            ", so it opened the 3 links.");
  assert((running.server.lines == Strings{hand_off::OpenUrlsRequest(1, urls)}));
  Running older(directory + "/older", Mine());
  older.server.answer = BeforeBatches;
  const hand_off::Outcome one_by_one = older.HandOff(urls);
  assert(one_by_one.verdict == hand_off::Verdict::kHandedOff);
  assert(one_by_one.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " +
                               directory + "/older, so it opened the 3 links.");
  assert((older.server.lines == Strings{hand_off::OpenUrlsRequest(1, urls), hand_off::OpenUrlRequest(2, urls[0]),
                                        hand_off::OpenUrlRequest(3, urls[1]), hand_off::OpenUrlRequest(4, urls[2])}));
  Running launch_only(directory + "/launch-only", Mine());
  launch_only.server.answer = BeforeBatchesToALaunch;
  assert(launch_only.HandOff(urls).out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) +
                                               ") is running with " + directory + "/launch-only, so it opened the 3 links.");
  assert(launch_only.server.lines.size() == 4);
  Running other_refusal(directory + "/other-refusal", Mine());
  other_refusal.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"error\":{\"code\":\"refused\",\"message\":\"Not now.\"}}\n";
  };
  assert(other_refusal.HandOff(urls).err == Refusal(directory + "/other-refusal", "it refused the links: Not now."));
  assert(other_refusal.server.lines.size() == 1);
  Running partly(directory + "/partly", Mine());
  partly.server.answer = [](const std::string&, size_t index) { return OpenedCount(index, 2); };
  assert(partly.HandOff(urls).err == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " +
                                         directory + "/partly, but it opened only 2 of 3 links, because it refused a link.");
  Running none(directory + "/none", Mine());
  none.server.answer = [](const std::string&, size_t index) { return OpenedCount(index, 0); };
  assert(none.HandOff(urls).err == Refusal(directory + "/none", "it refused 3 links"));
  Running refused(directory + "/refused", Mine());
  refused.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"error\":{\"code\":\"bad_request\",\"message\":\"nope\"}}\n";
  };
  assert(refused.HandOff(urls).err == Refusal(directory + "/refused", "it refused the links: nope"));
  assert(refused.server.lines.size() == 1);
  const Strings huge(40, "https://a/" + std::string(ardia::linux_open_urls::kUrlBytes - 20, 'a'));
  Running long_links(directory + "/long", Mine());
  assert(long_links.HandOff(huge).verdict == hand_off::Verdict::kHandedOff);
  assert(long_links.server.lines.size() == huge.size());
  assert(long_links.server.lines.front() == hand_off::OpenUrlRequest(1, huge.front()));
}

void Window(const std::string& directory) {
  const std::string pid = std::to_string(getpid());
  const auto opened = [&](const std::string& folder, const std::string& what) {
    return "Ardia hand-off: Another Ardia (pid " + pid + ") is running with " + folder + ", so it opened " + what + ".";
  };
  Running incognito(directory + "/incognito", Mine());
  const hand_off::Outcome private_window = incognito.HandOff({"https://a/"}, {"ardia", "--incognito", "https://a/"});
  assert(private_window.verdict == hand_off::Verdict::kHandedOff);
  assert(private_window.out == opened(directory + "/incognito", "the link in a new private window"));
  assert((incognito.server.lines == Strings{hand_off::OpenWindowRequest(1, true, {"https://a/"})}));
  assert(incognito.grace_sleeps == hand_off::kGraceMilliseconds / hand_off::kGraceRetryMilliseconds);
  Running fresh(directory + "/fresh", Mine());
  assert(fresh.HandOff({}, {"ardia", "--new-window"}).out == opened(directory + "/fresh", "a new window"));
  assert((fresh.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {})}));
  Running app(directory + "/app", Mine());
  assert(app.HandOff({}, {"ardia", "--app=https://app.example/"}).out ==
         opened(directory + "/app", "the link in a new window"));
  assert((app.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {"https://app.example/"})}));
  Running several(directory + "/several", Mine());
  assert(several.HandOff({"https://b/", "https://a/"}, {"ardia", "--incognito", "--new-window", "https://b/", "https://a/"})
             .out == opened(directory + "/several", "the 2 links in a new private window"));
  assert((several.server.lines == Strings{hand_off::OpenWindowRequest(1, true, {"https://b/", "https://a/"})}));
  Running private_only(directory + "/private-only", Mine());
  assert(private_only.HandOff({}, {"ardia", "--incognito"}).out ==
         opened(directory + "/private-only", "a new private window"));
  Running foreign(directory + "/foreign", Mine());
  assert(foreign.HandOff({"chrome://version/"}).out == opened(directory + "/foreign", "the link in a new window"));
  assert((foreign.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {"chrome://version/"})}));
  Running older(directory + "/older", Mine());
  older.server.answer = BeforeBatches;
  assert(older.HandOff({"https://a/"}, {"ardia", "--incognito", "https://a/"}).err ==
         Refusal(directory + "/older", "--incognito needs a launch of its own"));
  assert((older.server.lines == Strings{hand_off::OpenWindowRequest(1, true, {"https://a/"})}));
  Running older_bare(directory + "/older-bare", Mine());
  older_bare.server.answer = BeforeBatches;
  const hand_off::Outcome still_running = older_bare.HandOff({});
  assert(still_running.verdict == hand_off::Verdict::kHandedOff);
  assert(still_running.out == "Ardia hand-off: Another Ardia (pid " + pid + ") is already running with " + directory +
                                  "/older-bare.");
  Running launch_only_bare(directory + "/launch-only-bare", Mine());
  launch_only_bare.server.answer = BeforeBatchesToALaunch;
  assert(launch_only_bare.HandOff({}).out == "Ardia hand-off: Another Ardia (pid " + pid + ") is already running with " +
                                                 directory + "/launch-only-bare.");
  Running launch_only_private(directory + "/launch-only-private", Mine());
  launch_only_private.server.answer = BeforeBatchesToALaunch;
  assert(launch_only_private.HandOff({}, {"ardia", "--incognito"}).err ==
         Refusal(directory + "/launch-only-private", "--incognito needs a launch of its own"));
  Running older_foreign(directory + "/older-foreign", Mine());
  older_foreign.server.answer = BeforeBatches;
  assert(older_foreign.HandOff({"mailto:a@b.c"}).err ==
         Refusal(directory + "/older-foreign", "it takes only http, https and file links from other apps"));
  Running refused(directory + "/refused", Mine());
  refused.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"error\":{\"code\":\"failed\",\"message\":\"Ardia is quitting.\"}}\n";
  };
  assert(refused.HandOff({}, {"ardia", "--new-window"}).err ==
         Refusal(directory + "/refused", "it refused to open a window: Ardia is quitting."));
  Running partly(directory + "/partly", Mine());
  partly.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"result\":{\"opened\":true,\"links\":1}}\n";
  };
  assert(partly.HandOff({"https://a/", "mailto:a@b.c"}).err ==
         "Ardia hand-off: Another Ardia (pid " + pid + ") is running with " + directory +
             "/partly, but it opened only 1 of 2 links in a new window, because it refused a link.");
  Running unread(directory + "/unread", Mine());
  unread.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"result\":{\"opened\":true,\"links\":1}}\n";
  };
  assert(unread.HandOff({"mailto:a@b.c", ""}).err ==
         "Ardia hand-off: Another Ardia (pid " + pid + ") is running with " + directory +
             "/unread, but it opened only 1 of 2 links in a new window, because a link couldn't be read.");
  assert((unread.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {"mailto:a@b.c"})}));
  Running mixed_unread(directory + "/mixed-unread", Mine());
  assert(mixed_unread.HandOff({"https://a/", ""}).err ==
         "Ardia hand-off: Another Ardia (pid " + pid + ") is running with " + directory +
             "/mixed-unread, but it opened only 1 of 2 links, because it takes only http, https and file links from "
             "other apps.");
  assert((mixed_unread.server.lines == Strings{hand_off::OpenUrlRequest(1, "https://a/")}));
  Running only_unread(directory + "/only-unread", Mine());
  assert(only_unread.HandOff({"", ""}).err ==
         Refusal(directory + "/only-unread", "it takes only http, https and file links from other apps"));
  assert(only_unread.server.lines.empty());
  const std::vector<std::pair<std::string, decltype(&BeforeBatches)>> olders = {{"unknown", &BeforeBatches},
                                                                               {"launch-only", &BeforeBatchesToALaunch}};
  for (const auto& [name, older] : olders) {
    const std::string folder = directory + "/mixed-older-" + name;
    Running mixed_older(folder, Mine());
    mixed_older.server.answer = older;
    assert(mixed_older.HandOff({"https://a/", "mailto:a@b.c"}).err ==
           "Ardia hand-off: Another Ardia (pid " + pid + ") is running with " + folder +
               ", but it opened only 1 of 2 links, because it takes only http, https and file links from other apps.");
    assert((mixed_older.server.lines == Strings{hand_off::OpenWindowRequest(1, false, {"https://a/", "mailto:a@b.c"}),
                                                hand_off::OpenUrlRequest(2, "https://a/")}));
  }
  Running counted(directory + "/counted", Mine());
  counted.server.answer = [](const std::string&, size_t index) {
    return "{\"id\":" + std::to_string(index) + ",\"result\":{\"opened\":true,\"links\":2}}\n";
  };
  assert(counted.HandOff({"https://a/", "chrome://version/"}).out == opened(directory + "/counted", "the 2 links in a new window"));
  Running flooded(directory + "/flooded", Mine());
  assert(flooded.HandOff(Strings(65, "https://a/"), {"ardia", "--incognito"}).err ==
         Refusal(directory + "/flooded", "it takes at most 64 links at once from another app"));
  assert(flooded.server.lines.empty());
}

void RefusedLink(const std::string& directory) {
  Running running(directory, Mine());
  running.server.answer = [](const std::string& line, size_t index) {
    if (index == 3) return std::string("{\"id\":3,\"error\":{\"code\":\"bad_request\",\"message\":\"no\\nway\"}}\n");
    return BeforeBatches(line, index);
  };
  const hand_off::Outcome outcome = running.HandOff({"https://a/", "https://b/", "https://c/"});
  assert(outcome.verdict == hand_off::Verdict::kFailed);
  assert(outcome.err == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " +
                            directory + ", but it opened only 2 of 3 links, because it refused a link: no\\nway.");
  assert(running.server.lines.size() == 4);
}

void Closed(const std::string& directory) {
  Running running(directory, Mine());
  running.server.answer = [](const std::string&, size_t) {
    return std::string("{\"id\":null,\"error\":{\"code\":\"refused\",\"message\":\"Too many programs\"}}\n");
  };
  const hand_off::Outcome outcome = running.HandOff({"https://a/", "https://b/"});
  assert(outcome.err == Refusal(directory, "it refused: Too many programs"));
  assert(running.server.lines.size() == 1);
}

void Invalid(const std::string& directory) {
  const Strings replies = {"{\"id\":1,\"result\":{\"opened\":false}}\n", "{\"id\":7,\"result\":{\"opened\":2}}\n",
                           "{\"id\":1,\"result\":{\"opened\":true}}\n", "{\"id\":1,\"result\":{\"opened\":3}}\n",
                           "{\"id\":1,\"result\":{\"opened\":-1}}\n", "{\"id\":1,\"result\":{\"opened\":1.5}}\n",
                           "not json\n",
                           "{\"id\":1,\"result\":{\"opened\":true},\"extra\":" + std::string(hand_off::kJsonDepth + 1, '[') +
                               std::string(hand_off::kJsonDepth + 1, ']') + "}\n"};
  for (size_t index = 0; index < replies.size(); ++index) {
    const std::string reply = replies[index];
    const std::string folder = directory + "/" + std::to_string(index);
    Running running(folder, Mine());
    running.server.answer = [reply](const std::string&, size_t) { return reply; };
    const hand_off::Outcome outcome = running.HandOff({"https://a/", "https://b/"});
    assert(outcome.err == Refusal(folder, "it sent an invalid reply"));
    assert(running.server.lines.size() == 1);
  }
  Running deepest(directory + "/deepest", Mine());
  deepest.server.answer = [](const std::string&, size_t) {
    return "{\"id\":" + std::string("1") + ",\"result\":{\"opened\":true},\"extra\":" +
           std::string(hand_off::kJsonDepth, '[') + std::string(hand_off::kJsonDepth, ']') + "}\n";
  };
  assert(deepest.HandOff({"https://a/"}).verdict == hand_off::Verdict::kHandedOff);
}

void HungUp(const std::string& directory) {
  Running running(directory, Mine());
  running.server.hang_up = true;
  const hand_off::Outcome outcome = running.HandOff({"https://a/", "https://b/"});
  assert(outcome.err == Refusal(directory, "it hung up before it answered"));
  assert(running.server.lines.size() == 1);
}

void Saturated(const std::string& directory) {
  Running running(directory, Mine(), 0);
  running.server.accepting = false;
  const std::string socket_path = directory + "/ArdiaControl.sock";
  hand_off::Descriptor queued(socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0));
  sockaddr_un address = {};
  address.sun_family = AF_UNIX;
  memcpy(address.sun_path, socket_path.data(), socket_path.size());
  assert(connect(queued.get(), reinterpret_cast<const sockaddr*>(&address), sizeof(address)) == 0);
  hand_off::Descriptor full(socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0));
  assert(connect(full.get(), reinterpret_cast<const sockaddr*>(&address), sizeof(address)) != 0 && errno == EAGAIN);
  int rechecks = 0;
  const hand_off::Reach reach = hand_off::ReachSocket(
      socket_path, running.pacer, kStart + hand_off::kWaitMilliseconds,
      [&](std::string*) {
        ++rechecks;
        return hand_off::LockState::kHeld;
      },
      Me());
  assert(!reach.socket.valid() && !reach.released);
  assert(reach.problem == "it didn't take the connection within 15 seconds");
  assert(running.pacer.now == kStart + hand_off::kWaitMilliseconds);
  assert(running.pacer.sleeps == hand_off::kWaitMilliseconds / hand_off::kRetryMilliseconds);
  assert(rechecks == running.pacer.sleeps + 1);
  const hand_off::Outcome outcome = running.HandOff({"https://a/"});
  assert(outcome.err == Refusal(directory, "it didn't take the connection within 15 seconds"));
  assert(running.grace_sleeps == hand_off::kGraceMilliseconds / hand_off::kGraceRetryMilliseconds);
  assert(running.server.lines.empty());
}

void NeverAnswers(const std::string& directory) {
  Running running(directory, Mine());
  running.server.answer = nullptr;
  const hand_off::Outcome outcome = running.HandOff({"https://a/", "https://b/"});
  assert(outcome.err == Refusal(directory, "it didn't answer within 15 seconds"));
  assert(running.pacer.now == kStart + hand_off::kGraceMilliseconds + hand_off::kWaitMilliseconds);
  assert(running.pacer.sleeps == 0);
  assert(running.server.lines.size() == 1);
}

void Fragments(const std::string& directory, int64_t step, bool in_time) {
  Running running(directory, Mine());
  running.server.answer = nullptr;
  const Strings fragments = {"{\"id\":1,", "\"result\":", "{\"opened\":", "true}}\n"};
  size_t next = 0;
  running.pacer.on_poll = [&] {
    running.server.Pump();
    if (next < fragments.size()) {
      running.server.Send(fragments[next++]);
      running.pacer.now += step;
    }
  };
  const hand_off::Outcome outcome = running.HandOff({"https://a/"});
  if (in_time) {
    assert(outcome.verdict == hand_off::Verdict::kHandedOff);
    assert(next == fragments.size());
  } else {
    assert(outcome.err == Refusal(directory, "it didn't answer within 15 seconds"));
    assert(next == 3);
    assert(running.pacer.now == kStart + 3 * step);
  }
}

void Late(const std::string& directory) {
  hand_off::Descriptor engine = HoldExclusive(directory + "/ardia-engine.lock", Mine());
  ScriptedPacer pacer;
  std::optional<Server> server;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == 7) {
      server.emplace(directory + "/ArdiaControl.sock", 8);
      server->answer = Opens;
    }
  };
  pacer.on_poll = [&] {
    if (server) server->Pump();
  };
  hand_off::EngineLock lock;
  assert(hand_off::ClaimEngine(directory, &lock).verdict == hand_off::Verdict::kContinue);
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(directory, {"https://a/"}), pacer, &lock, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kHandedOff);
  assert(releases == 1);
  assert(pacer.sleeps == 7);
  assert(server->lines.size() == 1);
}

void NeverBound(const std::string& directory) {
  hand_off::Descriptor engine = HoldExclusive(directory + "/ardia-engine.lock", Mine());
  ScriptedPacer pacer;
  hand_off::EngineLock lock;
  assert(hand_off::ClaimEngine(directory, &lock).verdict == hand_off::Verdict::kContinue);
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(directory, {"https://a/"}), pacer, &lock, [] {});
  assert(outcome.err == Refusal(directory, "its control socket didn't open within 15 seconds"));
  assert(pacer.now == kStart + hand_off::kGraceMilliseconds + hand_off::kWaitMilliseconds);
  assert(pacer.sleeps == hand_off::kGraceMilliseconds / hand_off::kGraceRetryMilliseconds +
                             hand_off::kWaitMilliseconds / hand_off::kRetryMilliseconds);
}

constexpr int kGraceSleeps = static_cast<int>(hand_off::kGraceMilliseconds / hand_off::kGraceRetryMilliseconds);

void Restart(const std::string& directory) {
  const std::string path = directory + "/ardia-engine.lock";
  hand_off::Descriptor engine = HoldExclusive(path, "1\n");
  ScriptedPacer pacer;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == 5) engine = hand_off::Descriptor();
  };
  hand_off::EngineLock lock;
  assert(hand_off::ClaimEngine(directory, &lock).verdict == hand_off::Verdict::kContinue);
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(directory, {"https://a/"}), pacer, &lock, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kContinue);
  assert(outcome.out.empty() && outcome.err.empty());
  assert(releases == 0);
  assert(lock.ours);
  assert(pacer.sleeps == 5);
  assert(pacer.now == kStart + 5 * hand_off::kGraceRetryMilliseconds);
  assert(Read(path) == Mine());
  assert(Locked(path));
  const std::string earlier_folder = Made(directory + "/earlier");
  hand_off::Descriptor earlier = HoldExclusive(earlier_folder + "/ardia.lock", "1\n");
  ScriptedPacer earlier_pacer;
  earlier_pacer.on_sleep = [&] {
    if (earlier_pacer.sleeps == 3) earlier = hand_off::Descriptor();
  };
  const hand_off::Outcome upgraded =
      hand_off::HandOffToEarlier(LaunchFor(earlier_folder, {"https://a/"}), earlier_pacer, [&] { ++releases; }, true);
  assert(upgraded.verdict == hand_off::Verdict::kContinue);
  assert(releases == 0);
  assert(earlier_pacer.sleeps == 3);
}

void Released(const std::string& directory) {
  const std::string path = directory + "/ardia-engine.lock";
  hand_off::Descriptor engine = HoldExclusive(path, "1\n");
  ScriptedPacer pacer;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == kGraceSleeps + 5) engine = hand_off::Descriptor();
  };
  hand_off::EngineLock lock;
  assert(hand_off::ClaimEngine(directory, &lock).verdict == hand_off::Verdict::kContinue);
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(directory, {"https://a/"}), pacer, &lock, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kFailed);
  assert(outcome.err == "Ardia hand-off: The Ardia that was using " + directory +
                            " quit before it took this launch. Open Ardia again.");
  assert(releases == 1);
  assert(!lock.ours);
  const int other = open(path.c_str(), O_RDWR | O_CLOEXEC);
  assert(other >= 0 && flock(other, LOCK_EX | LOCK_NB) == 0);
  close(other);
  assert(pacer.sleeps == kGraceSleeps + 5);
  assert(Read(path) == "1\n");
}

void FreeAtRetry(const std::string& directory) {
  const std::string path = directory + "/ardia-engine.lock";
  hand_off::Descriptor engine = HoldExclusive(path, "1\n");
  hand_off::EngineLock lock;
  assert(hand_off::ClaimEngine(directory, &lock).verdict == hand_off::Verdict::kContinue);
  assert(lock.fd.valid() && !lock.ours);
  assert(Read(path) == "1\n");
  engine = hand_off::Descriptor();
  ScriptedPacer pacer;
  int releases = 0;
  const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
      LaunchFor(directory, {"https://a/"}, {"ardia", "--incognito", "https://a/"}), pacer, &lock, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kContinue);
  assert(outcome.out.empty() && outcome.err.empty());
  assert(lock.ours);
  assert(releases == 0);
  assert(pacer.events.empty());
  assert(Read(path) == Mine());
  assert(Locked(path));
  hand_off::Descriptor earlier = HoldExclusive(directory + "/ardia.lock", Mine());
  const hand_off::Outcome earlier_outcome = hand_off::HandOffAfterSingleton(LaunchFor(directory, {"https://a/"}), pacer,
                                                                            &lock, [&] { ++releases; });
  assert(earlier_outcome.err == Refusal(directory, "its control socket didn't open within 15 seconds"));
  assert(releases == 1);
  assert(lock.ours);
  assert(pacer.sleeps == kGraceSleeps + hand_off::kWaitMilliseconds / hand_off::kRetryMilliseconds);
}

void Peer(const std::string& directory) {
  const Strings pids = {std::to_string(getpid() + 1) + "\n", "garbage\n", ""};
  for (size_t index = 0; index < pids.size(); ++index) {
    const std::string folder = directory + "/" + std::to_string(index);
    Running running(folder, pids[index]);
    const hand_off::Outcome outcome = running.HandOff({"https://a/"});
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(Has(outcome.err, " is using " + folder + " and this launch couldn't hand off to it, because the control socket "
                            "isn't served by the Ardia that holds the folder."));
    assert(StartsWith(outcome.err, index == 0 ? "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid() + 1) + ")"
                                              : "Ardia hand-off: Another Ardia is using"));
    assert(running.server.lines.empty());
  }
}

void Switches(const std::string& directory) {
  using Optional = std::optional<std::string>;
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--incognito"}) == Optional("incognito"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "-incognito", "https://a/"}) == Optional("incognito"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--profile-directory=Profile 1"}) == Optional("profile-directory"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--app=https://a/"}) == Optional("app"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--new-window", "https://a/"}) == Optional("new-window"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--guest"}) == Optional("guest"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--no-startup-window", "--data-dir", "/x", "--background"}) ==
         Optional("no-startup-window"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "--data-dir", "/x", "--background", "https://a/"}) == std::nullopt);
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "https://a/", "--", "--incognito"}) == std::nullopt);
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", " --incognito ", "https://a/"}) == Optional("incognito"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "\t--guest\n"}) == Optional("guest"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "\v--profile-directory=Profile 1\r"}) == Optional("profile-directory"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "\f-incognito"}) == Optional("incognito"));
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", "https://a/", " -- ", "--incognito"}) == std::nullopt);
  assert(hand_off::SwitchNeedingOwnLaunch({"ardia", " - ", "  "}) == std::nullopt);
  assert(hand_off::LaunchArgs({"/x", "https://a/"}, {"ardia", "--data-dir", " /x ", "https://a/"}) ==
         Strings({"https://a/"}));
  assert(hand_off::LaunchArgs({"--data-dir", "/x", "https://a/"}, {"ardia", " -- ", "--data-dir", "/x", "https://a/"}) ==
         Strings({"--data-dir", "/x", "https://a/"}));
  assert(hand_off::LaunchArgs({"/x", "https://a/"}, {"ardia", "--data-dir", "/x", " -- ", "https://a/"}) ==
         Strings({"https://a/"}));
  assert(hand_off::SwitchNeedingOwnLaunch({"--incognito"}) == std::nullopt);
  assert(hand_off::SwitchNeedingOwnLaunch({}) == std::nullopt);
  Running running(directory, Mine());
  const hand_off::Outcome outcome = running.HandOff({"https://a/"}, {"ardia", "--profile-directory=Profile 1", "https://a/"});
  assert(outcome.verdict == hand_off::Verdict::kFailed);
  assert(outcome.err == Refusal(directory, "--profile-directory needs a launch of its own"));
  assert(running.server.lines.empty());
  assert(running.pacer.sleeps == kGraceSleeps && running.pacer.polls == 0);
  const std::string silent = Made(directory + "/silent");
  hand_off::Descriptor engine = HoldExclusive(silent + "/ardia-engine.lock", Mine());
  hand_off::EngineLock stolen;
  assert(hand_off::ClaimEngine(silent, &stolen).verdict == hand_off::Verdict::kContinue);
  stolen.profile_owner_seen = true;
  ScriptedPacer quiet;
  int releases = 0;
  const hand_off::Outcome refused = hand_off::HandOffAfterSingleton(
      LaunchFor(silent, {"https://a/"}, {"ardia", "--new-window", "--guest", "https://a/"}), quiet, &stolen,
      [&] { ++releases; });
  assert(refused.err == Refusal(silent, "--guest needs a launch of its own"));
  assert(releases == 1);
  assert(quiet.events.empty());
  const std::string restarting = Made(directory + "/restarting");
  std::optional<hand_off::Descriptor> dying(HoldExclusive(restarting + "/ardia-engine.lock", Mine()));
  hand_off::EngineLock relaunch;
  assert(hand_off::ClaimEngine(restarting, &relaunch).verdict == hand_off::Verdict::kContinue);
  ScriptedPacer exiting;
  exiting.on_sleep = [&] {
    if (exiting.sleeps == 3) dying.reset();
  };
  int restarted_releases = 0;
  const hand_off::Outcome restarted = hand_off::HandOffAfterSingleton(
      LaunchFor(restarting, {}, {"ardia", "--profile-directory=Profile 1"}), exiting, &relaunch,
      [&] { ++restarted_releases; });
  assert(restarted.verdict == hand_off::Verdict::kContinue && restarted.err.empty());
  assert(restarted_releases == 0 && relaunch.ours);
  const std::string lingering = Made(directory + "/lingering");
  hand_off::Descriptor held = HoldExclusive(lingering + "/ardia-engine.lock", Mine());
  hand_off::EngineLock beside;
  assert(hand_off::ClaimEngine(lingering, &beside).verdict == hand_off::Verdict::kContinue);
  ScriptedPacer graced;
  int graced_releases = 0;
  const hand_off::Outcome after_grace = hand_off::HandOffAfterSingleton(
      LaunchFor(lingering, {"https://a/"}, {"ardia", "--kiosk", "https://a/"}), graced, &beside,
      [&] { graced.events.push_back("release"); ++graced_releases; });
  assert(after_grace.err == Refusal(lingering, "--kiosk needs a launch of its own"));
  assert(graced_releases == 1 && graced.events.back() == "release");
  assert(graced.now == kStart + hand_off::kGraceMilliseconds);
  Running padded(directory + "/padded", Mine());
  const hand_off::Outcome private_launch = padded.HandOff({"https://a/"}, {"ardia", " --guest ", "https://a/"});
  assert(private_launch.verdict == hand_off::Verdict::kFailed);
  assert(private_launch.err == Refusal(directory + "/padded", "--guest needs a launch of its own"));
  assert(padded.server.lines.empty() && padded.pacer.polls == 0);
  Running windowless(directory + "/windowless", Mine());
  const hand_off::Outcome windowless_launch =
      windowless.HandOff({"https://a/"}, {"ardia", "--no-startup-window", "https://a/"});
  assert(windowless_launch.verdict == hand_off::Verdict::kFailed);
  assert(windowless_launch.err == Refusal(directory + "/windowless", "--no-startup-window needs a launch of its own"));
  assert(windowless.server.lines.empty() && windowless.pacer.polls == 0);
  Running ordinary(directory + "/ordinary", Mine());
  const hand_off::Outcome ordinary_launch =
      ordinary.HandOff({"https://a/"}, {"ardia", "--data-dir", directory + "/ordinary", "--background", "https://a/"});
  assert(ordinary_launch.verdict == hand_off::Verdict::kHandedOff);
  assert((ordinary.server.lines == Strings{hand_off::OpenUrlRequest(1, "https://a/")}));
}

void HeldContinues(const std::string& directory) {
  const std::string pid = std::to_string(getpid() + 1) + "\n";
  Running running(directory, pid);
  hand_off::EngineLock lock;
  const hand_off::Outcome outcome = hand_off::ClaimEngine(directory, &lock);
  assert(outcome.verdict == hand_off::Verdict::kContinue);
  assert(outcome.out.empty() && outcome.err.empty());
  assert(lock.fd.valid() && !lock.ours);
  assert(Read(directory + "/ardia-engine.lock") == pid);
  assert(Locked(directory + "/ardia-engine.lock"));
  running.server.Pump();
  assert(running.server.lines.empty());
  assert(running.pacer.events.empty());
}

void ProfileOwner(const std::string& directory) {
  const auto parsed = hand_off::ParseSingletonLock("box-42");
  assert(parsed && parsed->host == "box" && parsed->pid == 42);
  const auto dashed = hand_off::ParseSingletonLock("my-host-name-7");
  assert(dashed && dashed->host == "my-host-name" && dashed->pid == 7);
  const auto trailing = hand_off::ParseSingletonLock("box--3");
  assert(trailing && trailing->host == "box-" && trailing->pid == 3);
  for (const char* target : {"box", "box-", "-42", "box-0", "box-+3", "box-4x", ""}) {
    assert(!hand_off::ParseSingletonLock(target));
  }
  const std::string ardia = "/usr/lib/ardia/ardia";
  assert(hand_off::MisjudgedByChromium(ardia, ardia));
  assert(hand_off::MisjudgedByChromium(ardia + " (deleted)", ardia));
  assert(hand_off::MisjudgedByChromium("/usr/lib/ardia/chrome (deleted)", ardia));
  assert(hand_off::MisjudgedByChromium("/opt/helium/helium", "/opt/helium/helium (deleted)"));
  assert(!hand_off::MisjudgedByChromium("/usr/lib/ardia/chrome", ardia));
  assert(!hand_off::MisjudgedByChromium("/opt/chromium/chrome", ardia));
  assert(!hand_off::MisjudgedByChromium("/usr/bin/bash", ardia));
  assert(!hand_off::MisjudgedByChromium("", ardia));
  std::string owner_executable = ardia;
  bool alive = true;
  hand_off::ProfileProbe probe;
  probe.host = "box";
  probe.self = 10;
  probe.own_executable = ardia;
  probe.executable_of = [&](pid_t pid) -> std::optional<std::string> {
    if (pid != 42 || !alive) return std::nullopt;
    return owner_executable;
  };
  const std::string lock = directory + "/SingletonLock";
  assert(!hand_off::MisjudgedOwner(directory, probe));
  const auto point = [&](const std::string& target) {
    unlink(lock.c_str());
    assert(symlink(target.c_str(), lock.c_str()) == 0);
  };
  point("box-42");
  assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  owner_executable = "/usr/lib/ardia/chrome";
  assert(!hand_off::MisjudgedOwner(directory, probe));
  owner_executable = ardia;
  alive = false;
  assert(!hand_off::MisjudgedOwner(directory, probe));
  alive = true;
  for (const char* target : {"elsewhere-42", "box-10", "garbage"}) {
    point(target);
    assert(!hand_off::MisjudgedOwner(directory, probe));
  }
  point("box-42");
  std::vector<std::pair<pid_t, pid_t>> parents = {{42, 30}, {30, 10}};
  probe.parent_of = [&](pid_t pid) -> std::optional<pid_t> {
    for (const auto& [child, parent] : parents) {
      if (child == pid) return parent;
    }
    return std::nullopt;
  };
  assert(!hand_off::MisjudgedOwner(directory, probe));
  parents = {{42, 30}, {30, 1}};
  assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  parents.clear();
  for (pid_t pid = 42; pid < 42 + hand_off::kAncestorHops; ++pid) parents.emplace_back(pid, pid + 1);
  parents.emplace_back(42 + hand_off::kAncestorHops, 10);
  assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  parents = {{42, 42}};
  assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  probe.parent_of = nullptr;
  std::optional<std::string> command_line;
  probe.command_line_of = [&](pid_t pid) {
    assert(pid == 42);
    return command_line;
  };
  assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  for (const std::string& child : {"/usr/lib/ardia/ardia\0--type=renderer\0--lang=en\0"s,
                                   "/usr/lib/ardia/ardia\0--type=zygote\0"s, "ardia\0--no-sandbox\0--type=utility\0"s}) {
    command_line = child;
    assert(!hand_off::MisjudgedOwner(directory, probe));
  }
  for (const std::string& browser : {"/usr/lib/ardia/ardia\0https://a/\0"s, "ardia\0--\0--type=renderer\0"s,
                                     "ardia\0--typed=x\0-type=renderer\0"s, "ardia"s}) {
    command_line = browser;
    assert(hand_off::MisjudgedOwner(directory, probe) == std::optional<pid_t>(42));
  }
  assert(hand_off::ChildProcessCommandLine("--type=gpu-process"));
  assert(!hand_off::ChildProcessCommandLine(""));
  probe.host.clear();
  assert(!hand_off::MisjudgedOwner(directory, probe));
}

hand_off::Owner Owned(pid_t pid) {
  return [pid] { return std::optional<pid_t>(pid); };
}

void ProfileGuard(const std::string& directory) {
  bool seen = false;
  const std::string answering = Made(directory + "/answering");
  Server server(answering + "/SingletonSocket", 8);
  ScriptedPacer pacer;
  assert(hand_off::GuardProfile(answering, Owned(42), {}, pacer, &seen) == hand_off::OwnerSocket::kAnswered);
  assert(seen && pacer.sleeps == 0);
  ScriptedPacer idle;
  assert(hand_off::GuardProfile(answering, [] { return std::optional<pid_t>(); }, {}, idle, &seen) == hand_off::OwnerSocket::kUnknown);
  assert(!seen && idle.events.empty());
  const std::string silent = Made(directory + "/silent");
  ScriptedPacer waiting;
  assert(hand_off::GuardProfile(silent, Owned(42), {}, waiting, &seen) == hand_off::OwnerSocket::kSilent);
  assert(seen);
  assert(waiting.sleeps == hand_off::kGraceMilliseconds / hand_off::kRetryMilliseconds);
  assert(waiting.now == kStart + hand_off::kGraceMilliseconds);
  const std::string late = Made(directory + "/late");
  ScriptedPacer starting;
  std::optional<Server> bound;
  starting.on_sleep = [&] {
    if (starting.sleeps == 5) bound.emplace(late + "/SingletonSocket", 8);
  };
  assert(hand_off::GuardProfile(late, Owned(42), {}, starting, &seen) == hand_off::OwnerSocket::kAnswered);
  assert(starting.sleeps == 5);
  ScriptedPacer quitting;
  int asked = 0;
  assert(hand_off::GuardProfile(silent, [&] { return ++asked <= 3 ? std::optional<pid_t>(42) : std::optional<pid_t>(); },
                                {}, quitting, &seen) == hand_off::OwnerSocket::kUnknown);
  assert(seen && quitting.sleeps == 2);
  ScriptedPacer replaced;
  int looked = 0;
  assert(hand_off::GuardProfile(silent, [&] { return std::optional<pid_t>(++looked <= 3 ? 42 : 43); }, {}, replaced,
                                &seen) == hand_off::OwnerSocket::kSilent);
  assert(replaced.now == kStart + hand_off::kGraceMilliseconds);
  const std::string deep = Made(directory + "/" + std::string(120, 'd'));
  const auto aged_by_settled = [](pid_t) { return std::optional<int64_t>(3600 * 1000); };
  ScriptedPacer too_long;
  assert(hand_off::GuardProfile(deep, Owned(42), aged_by_settled, too_long, &seen) == hand_off::OwnerSocket::kSilent);
  assert(seen && too_long.events.empty());
  ScriptedPacer unlinked_young;
  assert(hand_off::GuardProfile(deep, Owned(42), {}, unlinked_young, &seen) == hand_off::OwnerSocket::kSilent);
  assert(unlinked_young.now == kStart + hand_off::kGraceMilliseconds);
  ScriptedPacer linking;
  linking.on_sleep = [&] {
    if (linking.sleeps == 6) {
      assert(symlink((answering + "/SingletonSocket").c_str(), (deep + "/SingletonSocket").c_str()) == 0);
    }
  };
  assert(hand_off::GuardProfile(deep, Owned(42), {}, linking, &seen) == hand_off::OwnerSocket::kAnswered);
  assert(linking.sleeps == 6);
  unlink((deep + "/SingletonSocket").c_str());
  assert(symlink("relative/SingletonSocket", (deep + "/SingletonSocket").c_str()) == 0);
  ScriptedPacer relative;
  assert(hand_off::GuardProfile(deep, Owned(42), aged_by_settled, relative, &seen) == hand_off::OwnerSocket::kSilent);
  assert(relative.events.empty());
  unlink((deep + "/SingletonSocket").c_str());
  assert(symlink((answering + "/SingletonSocket").c_str(), (deep + "/SingletonSocket").c_str()) == 0);
  ScriptedPacer followed;
  assert(hand_off::GuardProfile(deep, Owned(42), {}, followed, &seen) == hand_off::OwnerSocket::kAnswered);
  assert(seen && followed.events.empty());
  std::vector<pid_t> aged;
  const auto aged_by = [&aged](int64_t milliseconds) {
    return [&aged, milliseconds](pid_t pid) {
      aged.push_back(pid);
      return std::optional<int64_t>(milliseconds);
    };
  };
  ScriptedPacer settled;
  assert(hand_off::GuardProfile(silent, Owned(42), aged_by(hand_off::kSettledOwnerMilliseconds), settled, &seen) ==
         hand_off::OwnerSocket::kSilent);
  assert(seen && settled.events.empty() && aged == std::vector<pid_t>({42}));
  ScriptedPacer settled_answering;
  assert(hand_off::GuardProfile(answering, Owned(42), aged_by(3600 * 1000), settled_answering, &seen) ==
         hand_off::OwnerSocket::kAnswered);
  assert(seen && settled_answering.events.empty());
  ScriptedPacer long_running;
  assert(hand_off::GuardProfile(silent, Owned(42), aged_by(3600 * 1000), long_running, &seen) == hand_off::OwnerSocket::kSilent);
  assert(seen && long_running.events.empty());
  ScriptedPacer nearly_settled;
  assert(hand_off::GuardProfile(silent, Owned(42), aged_by(hand_off::kSettledOwnerMilliseconds - 1500), nearly_settled,
                                &seen) == hand_off::OwnerSocket::kSilent);
  assert(nearly_settled.now == kStart + 1500);
  ScriptedPacer just_started;
  assert(hand_off::GuardProfile(silent, Owned(42), aged_by(200), just_started, &seen) == hand_off::OwnerSocket::kSilent);
  assert(just_started.now == kStart + hand_off::kGraceMilliseconds);
  ScriptedPacer switched;
  int glanced = 0;
  assert(hand_off::GuardProfile(
             silent, [&] { return std::optional<pid_t>(++glanced <= 3 ? 42 : 43); },
             [](pid_t pid) { return std::optional<int64_t>(pid == 42 ? 200 : 60000); }, switched, &seen) == hand_off::OwnerSocket::kSilent);
  assert(seen && switched.sleeps == 2 && switched.now == kStart + 2 * hand_off::kRetryMilliseconds);
  ScriptedPacer unknown_age;
  assert(hand_off::GuardProfile(silent, Owned(42), [](pid_t) { return std::optional<int64_t>(); }, unknown_age, &seen) ==
         hand_off::OwnerSocket::kSilent);
  assert(unknown_age.now == kStart + hand_off::kGraceMilliseconds);
}

void StartingHolder(const std::string& directory) {
  const std::string profile = Made(directory + "/starting");
  const pid_t holder = getpid() + 1;
  std::optional<hand_off::Descriptor> held(HoldExclusive(profile + "/ardia-profile.lock", std::to_string(holder) + "\n"));
  hand_off::EngineLock second;
  assert(hand_off::ClaimProfile(profile, &second.profile).verdict == hand_off::Verdict::kContinue);
  assert(second.profile.fd.valid() && !second.profile.ours);
  int aged_asks = 0;
  const auto aged = [&aged_asks](std::optional<int64_t> milliseconds) {
    return [&aged_asks, milliseconds] {
      ++aged_asks;
      return milliseconds;
    };
  };
  const hand_off::Owner none = [] { return std::optional<pid_t>(); };
  ScriptedPacer linking;
  hand_off::AwaitStartingHolder(second.profile, [&] { return linking.sleeps >= 3 ? std::optional<pid_t>(holder) : std::nullopt; },
                                aged(200), linking);
  assert(linking.sleeps == 3 && aged_asks == 3);
  ScriptedPacer settled;
  hand_off::AwaitStartingHolder(second.profile, none, aged(hand_off::kSettledOwnerMilliseconds), settled);
  assert(settled.events.empty());
  ScriptedPacer nearly;
  hand_off::AwaitStartingHolder(second.profile, none, aged(hand_off::kSettledOwnerMilliseconds - 120), nearly);
  assert(nearly.now == kStart + 120);
  ScriptedPacer unknown;
  hand_off::AwaitStartingHolder(second.profile, none, aged(std::nullopt), unknown);
  assert(unknown.now == kStart + hand_off::kGraceMilliseconds);
  const int64_t written = 1700000000000;
  const timespec stamp[2] = {{written / 1000, (written % 1000) * 1000000}, {written / 1000, (written % 1000) * 1000000}};
  assert(futimens(second.profile.fd.get(), stamp) == 0);
  assert(hand_off::LockFileAge(second.profile.fd.get(), written + 1500) == 1500);
  assert(hand_off::LockFileAge(second.profile.fd.get(), written) == 0);
  assert(!hand_off::LockFileAge(second.profile.fd.get(), written - 1));
  assert(!hand_off::LockFileAge(-1, written));
  ScriptedPacer freed;
  freed.on_sleep = [&] {
    if (freed.sleeps == 2) held.reset();
  };
  hand_off::AwaitStartingHolder(second.profile, none, aged(200), freed);
  assert(freed.sleeps == 2);
  hand_off::EngineLock first;
  assert(hand_off::ClaimProfile(profile, &first.profile).verdict == hand_off::Verdict::kContinue && first.profile.ours);
  ScriptedPacer owning;
  hand_off::AwaitStartingHolder(first.profile, none, aged(200), owning);
  assert(owning.events.empty());
  const std::string beside_chrome = Made(directory + "/beside-chrome");
  hand_off::Descriptor chrome_holds(HoldExclusive(beside_chrome + "/ardia-profile.lock", std::to_string(holder) + "\n"));
  assert(symlink(("box-" + std::to_string(holder)).c_str(), (beside_chrome + "/SingletonLock").c_str()) == 0);
  hand_off::ProfileProbe probe;
  probe.host = "box";
  probe.self = getpid();
  probe.own_executable = "/opt/raw/chrome";
  bool chrome_alive = true;
  std::string running = "/opt/raw/chrome";
  probe.executable_of = [&](pid_t pid) -> std::optional<std::string> {
    if (pid != holder || !chrome_alive) return std::nullopt;
    return running;
  };
  assert(!hand_off::SeenMisjudgedOwner(beside_chrome, probe));
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt) == holder);
  hand_off::EngineLock next_to_chrome;
  assert(hand_off::ClaimProfile(beside_chrome, &next_to_chrome.profile).verdict == hand_off::Verdict::kContinue);
  const int next_fd = next_to_chrome.profile.fd.get();
  ScriptedPacer healthy_chrome;
  hand_off::AwaitStartingHolder(
      next_to_chrome.profile,
      [&] { return hand_off::LiveSingletonOwner(beside_chrome, probe, hand_off::ProfileLockHolder(next_fd)); }, aged(200),
      healthy_chrome);
  assert(healthy_chrome.events.empty());
  running = "/usr/bin/bash";
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt));
  ScriptedPacer reused_pid;
  hand_off::AwaitStartingHolder(
      next_to_chrome.profile, [&] { return hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt); },
      aged(200), reused_pid);
  assert(reused_pid.now == kStart + hand_off::kGraceMilliseconds);
  running = "/opt/ardia/lib/ardia/ardia (deleted)";
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt) == holder);
  probe.command_line_of = [](pid_t) -> std::optional<std::string> {
    return std::string("/opt/ardia/lib/ardia/ardia") + '\0' + "--type=renderer";
  };
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt));
  probe.command_line_of = [](pid_t) -> std::optional<std::string> {
    return std::string("/opt/ardia/lib/ardia/ardia") + '\0' + "https://a/";
  };
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt) == holder);
  probe.command_line_of = nullptr;
  running = "/opt/raw/chrome";
  chrome_alive = false;
  const std::optional<hand_off::LockHolder> claim = hand_off::ProfileLockHolder(next_fd);
  assert(claim && claim->pid == holder);
  assert(!hand_off::ProfileLockHolder(-1));
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt));
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, claim) == holder);
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, hand_off::LockHolder{holder + 1, claim->claimed_milliseconds}));
  probe.self = holder;
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt));
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, claim) == holder);
  const timespec link_written[2] = {{claim->claimed_milliseconds / 1000 - 60, 0}, {claim->claimed_milliseconds / 1000 - 60, 0}};
  assert(utimensat(AT_FDCWD, (beside_chrome + "/SingletonLock").c_str(), link_written, AT_SYMLINK_NOFOLLOW) == 0);
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, claim));
  chrome_alive = true;
  probe.self = getpid();
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, claim));
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, std::nullopt) == holder);
  chrome_alive = false;
  probe.self = holder;
  ScriptedPacer stale_link;
  hand_off::AwaitStartingHolder(
      next_to_chrome.profile,
      [&] { return hand_off::LiveSingletonOwner(beside_chrome, probe, hand_off::ProfileLockHolder(next_fd)); }, aged(200),
      stale_link);
  assert(stale_link.now == kStart + hand_off::kGraceMilliseconds);
  const timespec link_rewritten[2] = {{0, UTIME_NOW}, {0, UTIME_NOW}};
  assert(utimensat(AT_FDCWD, (beside_chrome + "/SingletonLock").c_str(), link_rewritten, AT_SYMLINK_NOFOLLOW) == 0);
  assert(hand_off::LiveSingletonOwner(beside_chrome, probe, claim) == holder);
  ScriptedPacer other_namespace;
  hand_off::AwaitStartingHolder(
      next_to_chrome.profile,
      [&] { return hand_off::LiveSingletonOwner(beside_chrome, probe, hand_off::ProfileLockHolder(next_fd)); }, aged(200),
      other_namespace);
  assert(other_namespace.events.empty());
  probe.host = "elsewhere";
  chrome_alive = true;
  assert(!hand_off::LiveSingletonOwner(beside_chrome, probe, claim));
  probe.host = "box";
  probe.self = getpid();
  unlink((beside_chrome + "/SingletonLock").c_str());
  chrome_alive = false;
  ScriptedPacer unlinked;
  hand_off::AwaitStartingHolder(
      next_to_chrome.profile,
      [&] { return hand_off::LiveSingletonOwner(beside_chrome, probe, hand_off::ProfileLockHolder(next_fd)); }, aged(200),
      unlinked);
  assert(unlinked.now == kStart + hand_off::kGraceMilliseconds);
  hand_off::ProfileLock unlocked;
  unlocked.dir = profile;
  ScriptedPacer without_flock;
  hand_off::AwaitStartingHolder(unlocked, none, aged(200), without_flock);
  assert(without_flock.events.empty());
}

void SettledClaimRestampsLink(const std::string& directory) {
  for (const bool own_link : {true, false}) {
    const std::string profile = Made(directory + (own_link ? "/settled-own" : "/settled-other"));
    std::optional<hand_off::Descriptor> earlier(HoldExclusive(profile + "/ardia-profile.lock", std::to_string(getpid() + 1) + "\n"));
    hand_off::EngineLock headless;
    assert(hand_off::ClaimLocks(profile, "", &headless).verdict == hand_off::Verdict::kContinue);
    assert(headless.profile.fd.valid() && !headless.profile.ours);
    const pid_t linked_pid = own_link ? getpid() : getpid() + 2;
    const std::string link = profile + "/SingletonLock";
    assert(symlink(("box-" + std::to_string(linked_pid)).c_str(), link.c_str()) == 0);
    timespec now = {};
    assert(clock_gettime(CLOCK_REALTIME, &now) == 0);
    const timespec long_ago[2] = {{now.tv_sec - 60, 0}, {now.tv_sec - 60, 0}};
    assert(utimensat(AT_FDCWD, link.c_str(), long_ago, AT_SYMLINK_NOFOLLOW) == 0);
    earlier.reset();
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &headless, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kContinue && releases == 0 && headless.profile.ours);
    const std::optional<hand_off::LockHolder> claim = hand_off::ProfileLockHolder(headless.profile.fd.get());
    assert(claim && claim->pid == getpid());
    struct stat linked = {};
    assert(lstat(link.c_str(), &linked) == 0);
    assert((linked.st_mtim.tv_sec >= now.tv_sec - 1) == own_link);
    hand_off::ProfileProbe other_namespace;
    other_namespace.host = "box";
    other_namespace.self = getpid() + 7;
    other_namespace.executable_of = [](pid_t) { return std::optional<std::string>(); };
    const std::optional<hand_off::LockHolder> named = own_link ? claim : hand_off::LockHolder{linked_pid, claim->claimed_milliseconds};
    assert(hand_off::LiveSingletonOwner(profile, other_namespace, named) == (own_link ? std::optional<pid_t>(getpid()) : std::nullopt));
  }
}

void ClockStepBehindClaimRestampsLink(const std::string& directory) {
  const std::string profile = Made(directory + "/clock-step");
  hand_off::EngineLock holder;
  assert(hand_off::ClaimLocks(profile, "", &holder).verdict == hand_off::Verdict::kContinue);
  assert(holder.profile.ours);
  timespec now = {};
  assert(clock_gettime(CLOCK_REALTIME, &now) == 0);
  const timespec ahead[2] = {{now.tv_sec + 3600, 0}, {now.tv_sec + 3600, 0}};
  assert(futimens(holder.profile.fd.get(), ahead) == 0);
  const std::string link = profile + "/SingletonLock";
  assert(symlink(("box-" + std::to_string(getpid())).c_str(), link.c_str()) == 0);
  hand_off::ProfileProbe other_namespace;
  other_namespace.host = "box";
  other_namespace.self = getpid() + 7;
  other_namespace.executable_of = [](pid_t) { return std::optional<std::string>(); };
  assert(hand_off::LiveSingletonOwner(profile, other_namespace, hand_off::ProfileLockHolder(holder.profile.fd.get())) ==
         std::nullopt);
  ScriptedPacer pacer;
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &holder, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kContinue && releases == 0);
  assert(hand_off::LiveSingletonOwner(profile, other_namespace, hand_off::ProfileLockHolder(holder.profile.fd.get())) ==
         std::optional<pid_t>(getpid()));
}

void OwnerAge() {
  const std::string stat = "4242 (a) b) S 1 4242 4242 0 -1 4194560 100 0 0 0 5 6 0 0 20 0 9 0 123456 999 88 18446744073709551615\n";
  assert(hand_off::StartTicks(stat) == std::optional<uint64_t>(123456));
  assert(hand_off::StartTicks("4242 (ardia) S 1 2 3\n") == std::nullopt);
  assert(hand_off::StartTicks("4242 (ardia) S 1 2 3\n\n\n") == std::nullopt);
  assert(hand_off::StartTicks("no name here") == std::nullopt);
  assert(hand_off::StartTicks("1 (x) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 12x 0") == std::nullopt);
  assert(hand_off::MillisecondsSinceStart(500, 100, 10000) == std::optional<int64_t>(5000));
  assert(hand_off::MillisecondsSinceStart(501, 100, 10000) == std::optional<int64_t>(4990));
  assert(hand_off::MillisecondsSinceStart(1001, 100, 10000) == std::nullopt);
  assert(hand_off::MillisecondsSinceStart(1000, 100, 10000) == std::optional<int64_t>(0));
  assert(hand_off::MillisecondsSinceStart(1, 0, 10000) == std::nullopt);
  assert(hand_off::MillisecondsSinceStart(1, 100, -1) == std::nullopt);
  assert(hand_off::MillisecondsSinceStart(std::numeric_limits<uint64_t>::max(), 1, 10000) == std::nullopt);
}

void PrintableText(const std::string& directory) {
  assert(hand_off::Printable("plain /path") == "plain /path");
  assert(hand_off::Printable("a\nb\tc\rd") == "a\\nb\\tc\\rd");
  assert(hand_off::Printable("\x1b[0m\x7f") == "\\x1b[0m\\x7f");
  assert(hand_off::Printable(std::string("a\0b", 3)) == "a\\x00b");
  assert(hand_off::Printable("caf\xc3\xa9 \xf0\x9f\x98\x80") == "caf\xc3\xa9 \xf0\x9f\x98\x80");
  assert(hand_off::Printable("\xc2\x85") == "\\u0085");
  assert(hand_off::Printable("\xff") == "\xef\xbf\xbd");
  assert(hand_off::Printable("\xed\xa0\x80") == "\xef\xbf\xbd\xef\xbf\xbd\xef\xbf\xbd");
  assert(hand_off::Printable("\xc0\xaf") == "\xef\xbf\xbd\xef\xbf\xbd");
  assert(hand_off::Printable("x\xe2\x82") == "x\xef\xbf\xbd\xef\xbf\xbd");
  Running running(directory, Mine());
  running.server.answer = [](const std::string&, size_t) {
    return std::string("{\"id\":null,\"error\":{\"code\":\"refused\",\"message\":\"a\\ud800b\\udc00c\\u001b\"}}\n");
  };
  const hand_off::Outcome outcome = running.HandOff({"https://a/"});
  assert(outcome.err == Refusal(directory, "it refused: a\xef\xbf\xbd" "b\xef\xbf\xbd" "c\\x1b"));
  const std::string odd = Made(directory + "/odd\nfolder");
  Running quoted(odd, Mine());
  const hand_off::Outcome bare = quoted.HandOff({});
  assert(bare.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + directory +
                         "/odd\\nfolder, so it opened a new window.");
}

void LockOwner(const std::string& directory) {
  const std::string path = directory + "/ardia-engine.lock";
  const hand_off::LockFile foreign = hand_off::OpenLockFileOwnedBy(path, true, geteuid() + 1);
  assert(!foreign.fd.valid());
  assert(foreign.problem == path + " belongs to another user, so it can't be the lock");
  const hand_off::LockFile mine = hand_off::OpenLockFileOwnedBy(path, true, geteuid());
  assert(mine.fd.valid() && mine.problem.empty());
}

std::string ProfileInUse(const std::string& folder, const std::string& pid) {
  return "Ardia hand-off: Another Ardia (pid " + pid + ") is using the profile in " + folder +
         ", so this launch won't open that profile beside it. Quit it first, or give this launch a profile folder of "
         "its own.";
}

void ProfileLock(const std::string& directory) {
  const std::string profile = directory + "/fresh/Chromium";
  hand_off::ProfileLock lock;
  const hand_off::Outcome claimed = hand_off::ClaimProfile(profile, &lock);
  assert(claimed.verdict == hand_off::Verdict::kContinue && claimed.err.empty());
  assert(lock.fd.valid() && lock.ours && lock.dir == profile);
  const std::string path = profile + "/ardia-profile.lock";
  struct stat status = {};
  assert(lstat(path.c_str(), &status) == 0);
  assert(S_ISREG(status.st_mode) && (status.st_mode & 0777) == 0600 && status.st_nlink == 1);
  assert(stat(profile.c_str(), &status) == 0 && (status.st_mode & 0777) == 0700);
  assert(Read(path) == Mine());
  assert((fcntl(lock.fd.get(), F_GETFD) & FD_CLOEXEC) != 0);
  assert(Locked(path));
  hand_off::ProfileLock second;
  assert(hand_off::ClaimProfile(profile, &second).verdict == hand_off::Verdict::kContinue);
  assert(second.fd.valid() && !second.ours);
  lock.fd = hand_off::Descriptor();
  assert(!Locked(path));
  hand_off::ProfileLock none;
  assert(hand_off::ClaimProfile("", &none).verdict == hand_off::Verdict::kContinue && !none.fd.valid());
  const std::string stale = Made(directory + "/stale");
  Write(stale + "/ardia-profile.lock", std::string(20, '9') + "\n");
  assert(chmod((stale + "/ardia-profile.lock").c_str(), 0600) == 0);
  hand_off::ProfileLock rewritten;
  assert(hand_off::ClaimProfile(stale, &rewritten).verdict == hand_off::Verdict::kContinue && rewritten.ours);
  assert(Read(stale + "/ardia-profile.lock") == Mine());
  const std::string odd = Made(directory + "/odd");
  const std::string odd_path = odd + "/ardia-profile.lock";
  const auto refused = [&](const std::string& why) {
    hand_off::ProfileLock refusal;
    const hand_off::Outcome outcome = hand_off::ClaimProfile(odd, &refusal);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == "Ardia hand-off: Ardia didn't start because " + odd_path + why + ", so it can't be the lock.");
    assert(!refusal.fd.valid() && !refusal.ours);
  };
  Write(odd + "/target", "");
  assert(symlink((odd + "/target").c_str(), odd_path.c_str()) == 0);
  refused(" is a link");
  assert(unlink(odd_path.c_str()) == 0);
  assert(mkfifo(odd_path.c_str(), 0600) == 0);
  refused(" isn't a regular file");
  assert(unlink(odd_path.c_str()) == 0);
  assert(link((odd + "/target").c_str(), odd_path.c_str()) == 0);
  refused(" has other names");
  const hand_off::LockFile foreign = hand_off::OpenLockFileOwnedBy(directory + "/foreign.lock", true, geteuid() + 1);
  assert(!foreign.fd.valid() && foreign.problem == directory + "/foreign.lock belongs to another user, so it can't be the lock");
}

void ProfileHeld(const std::string& directory) {
  const std::string data = Made(directory + "/running");
  const std::string profile = Made(data + "/Chromium");
  const std::string holder = std::to_string(getpid() + 1);
  hand_off::Descriptor engine_held = HoldExclusive(data + "/ardia-engine.lock", Mine());
  hand_off::Descriptor profile_held = HoldExclusive(profile + "/ardia-profile.lock", holder + "\n");
  {
    hand_off::EngineLock headless;
    assert(hand_off::ClaimLocks(profile, "", &headless).verdict == hand_off::Verdict::kContinue);
    assert(!headless.fd.valid() && headless.profile.fd.valid() && !headless.profile.ours);
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &headless, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, holder));
    assert(releases == 1);
    assert(pacer.now == kStart + hand_off::kGraceMilliseconds && pacer.polls == 0);
  }
  {
    hand_off::EngineLock seen;
    assert(hand_off::ClaimProfile(profile, &seen.profile).verdict == hand_off::Verdict::kContinue);
    seen.profile_owner_seen = true;
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &seen, [&] { ++releases; });
    assert(outcome.err == ProfileInUse(profile, holder));
    assert(releases == 1 && pacer.events.empty());
  }
  for (const int64_t owner_age : {int64_t{200}, int64_t{60000}}) {
    hand_off::EngineLock named;
    assert(hand_off::ClaimProfile(profile, &named.profile).verdict == hand_off::Verdict::kContinue);
    named.profile_owner_seen = true;
    named.seen_owner = hand_off::SeenOwner{getpid() + 1, "box-" + holder, 1};
    hand_off::OwnerCheck aged;
    aged.still_misjudged = [](pid_t) { return true; };
    aged.age_of = [owner_age](pid_t) { return std::optional<int64_t>(owner_age); };
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &named, [&] { ++releases; }, aged);
    assert(outcome.verdict == hand_off::Verdict::kFailed && releases == 1);
    if (owner_age < hand_off::kSettledOwnerMilliseconds) {
      assert(pacer.events.empty());
    } else {
      assert(pacer.now == kStart + hand_off::kGraceMilliseconds);
    }
  }
  for (const bool app : {false, true}) {
    const std::string exiting_data = Made(directory + (app ? "/exiting-app" : "/exiting"));
    const std::string exiting_profile = Made(exiting_data + "/Chromium");
    std::optional<hand_off::Descriptor> settled_lock(
        HoldExclusive(exiting_profile + "/ardia-profile.lock", holder + "\n"));
    hand_off::EngineLock beside_exit;
    assert(hand_off::ClaimLocks(exiting_profile, app ? exiting_data : "", &beside_exit).verdict ==
           hand_off::Verdict::kContinue);
    beside_exit.profile_owner_seen = true;
    beside_exit.seen_owner = hand_off::SeenOwner{getpid() + 1, "box-" + holder, 1};
    bool owner_alive = true;
    hand_off::OwnerCheck exits;
    exits.still_misjudged = [&owner_alive](pid_t) { return owner_alive; };
    exits.current = [] { return std::optional<hand_off::SeenOwner>(); };
    exits.age_of = [](pid_t) { return std::optional<int64_t>(60000); };
    ScriptedPacer pacer;
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 2) {
        settled_lock.reset();
        owner_alive = false;
      }
    };
    int releases = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor(app ? exiting_data : "", {}), pacer,
                                                                      &beside_exit, [&] { ++releases; }, exits);
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
    assert(releases == 0 && beside_exit.profile.ours && pacer.sleeps == 2);
  }
  {
    const std::string dying_profile = Made(Made(directory + "/dying") + "/Chromium");
    std::optional<hand_off::Descriptor> killed(HoldExclusive(dying_profile + "/ardia-profile.lock", holder + "\n"));
    hand_off::EngineLock after_kill;
    assert(hand_off::ClaimProfile(dying_profile, &after_kill.profile).verdict == hand_off::Verdict::kContinue);
    after_kill.profile_owner_seen = true;
    after_kill.seen_owner = hand_off::SeenOwner{getpid() + 1, "box-" + holder, 1};
    hand_off::OwnerCheck dead;
    dead.still_misjudged = [](pid_t) { return false; };
    dead.age_of = [](pid_t) { return std::optional<int64_t>(200); };
    ScriptedPacer pacer;
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 2) killed.reset();
    };
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &after_kill, [&] { ++releases; }, dead);
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
    assert(releases == 0 && after_kill.profile.ours && pacer.sleeps == 2);
  }
  {
    const std::string other = Made(directory + "/other");
    hand_off::EngineLock elsewhere;
    assert(hand_off::ClaimLocks(profile, other, &elsewhere).verdict == hand_off::Verdict::kContinue);
    assert(elsewhere.fd.valid() && !elsewhere.ours && !elsewhere.profile.ours);
    assert(!Locked(other + "/ardia-engine.lock"));
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(other, {"https://a/"}), pacer, &elsewhere, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, holder));
    assert(releases == 1);
  }
  {
    Server server(data + "/ArdiaControl.sock", 8);
    server.answer = Opens;
    hand_off::EngineLock beside;
    assert(hand_off::ClaimLocks(profile, data, &beside).verdict == hand_off::Verdict::kContinue && !beside.ours);
    ScriptedPacer pacer;
    pacer.on_poll = [&] { server.Pump(); };
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/"}), pacer, &beside, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kHandedOff);
    assert(releases == 1);
    assert(server.lines.size() == 1);
    assert(pacer.sleeps == 0);
  }
  assert(Locked(profile + "/ardia-profile.lock") && Locked(data + "/ardia-engine.lock"));
}

std::string LinkTarget(const std::string& path) {
  char target[256] = {};
  const ssize_t length = readlink(path.c_str(), target, sizeof(target) - 1);
  return length > 0 ? std::string(target, static_cast<size_t>(length)) : std::string();
}

void LegacyOwner(const std::string& directory) {
  const std::string data = Made(directory + "/legacy");
  const std::string profile = Made(data + "/Chromium");
  const std::string singleton = profile + "/SingletonLock";
  const std::string prior = "box-42";
  const std::string ours = "box-" + std::to_string(getpid());
  bool alive = true;
  hand_off::ProfileProbe probe;
  probe.host = "box";
  probe.self = getpid();
  probe.own_executable = "/usr/lib/ardia/ardia";
  bool passing_alive = false;
  probe.executable_of = [&](pid_t pid) -> std::optional<std::string> {
    if (pid == 43 && passing_alive) return std::string("/usr/lib/ardia/ardia");
    if (pid != 42 || !alive) return std::nullopt;
    return std::string("/usr/lib/ardia/chrome (deleted)");
  };
  probe.start_ticks_of = [&](pid_t pid) -> std::optional<uint64_t> {
    if (pid == 43 && passing_alive) return 900;
    if (pid != 42 || !alive) return std::nullopt;
    return 777;
  };
  const std::string remembered = profile + "/ardia-profile-owner";
  const std::string record = prior + ":777";
  const auto point = [&](const std::string& target) {
    unlink(singleton.c_str());
    assert(symlink(target.c_str(), singleton.c_str()) == 0);
  };
  const auto write_record = [&](const std::string& target) {
    unlink(remembered.c_str());
    assert(symlink(target.c_str(), remembered.c_str()) == 0);
  };
  point(prior);
  const std::optional<hand_off::SeenOwner> evidence = hand_off::SeenMisjudgedOwner(profile, probe);
  assert(evidence && evidence->pid == 42 && evidence->target == prior && evidence->start_ticks == 777u);
  hand_off::OwnerCheck check;
  check.still_misjudged = [&](pid_t pid) { return hand_off::MisjudgedProcess(pid, probe); };
  check.current = [&] { return hand_off::SeenMisjudgedOwner(profile, probe); };
  check.remember = [&](const hand_off::SeenOwner& owner) { return hand_off::RememberOwner(profile, owner); };
  int releases = 0;
  std::string recorded_when_released;
  const auto release = [&] {
    ++releases;
    recorded_when_released = LinkTarget(remembered);
    unlink(singleton.c_str());
  };
  const auto seen = [&](hand_off::EngineLock* lock) {
    lock->profile_owner_seen = true;
    lock->seen_owner = evidence;
  };
  {
    point(ours);
    hand_off::EngineLock headless;
    assert(hand_off::ClaimEngine("", &headless).verdict == hand_off::Verdict::kContinue);
    assert(hand_off::ClaimProfile(profile, &headless.profile).verdict == hand_off::Verdict::kContinue);
    assert(headless.profile.ours);
    seen(&headless);
    ScriptedPacer pacer;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &headless, release, check);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, "42"));
    assert(releases == 1 && pacer.events.empty());
    assert(recorded_when_released == record);
    assert(LinkTarget(singleton).empty() && LinkTarget(remembered) == record);
  }
  {
    point(ours);
    hand_off::EngineLock unseen;
    assert(hand_off::ClaimProfile(profile, &unseen.profile).verdict == hand_off::Verdict::kContinue);
    assert(unseen.profile.ours && !unseen.seen_owner && !unseen.profile_owner_seen);
    ScriptedPacer pacer;
    releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &unseen, release, check);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, "42"));
    assert(releases == 1 && pacer.events.empty() && LinkTarget(remembered) == record);
  }
  {
    assert(LinkTarget(singleton).empty());
    const std::optional<hand_off::SeenOwner> again = hand_off::SeenMisjudgedOwner(profile, probe);
    assert(again && again->pid == 42 && again->target == prior && again->start_ticks == 777u);
    point(ours);
    hand_off::EngineLock webui;
    assert(hand_off::ClaimProfile(profile, &webui.profile).verdict == hand_off::Verdict::kContinue);
    webui.profile_owner_seen = true;
    webui.seen_owner = again;
    ScriptedPacer pacer;
    releases = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &webui, release, check);
    assert(outcome.err == ProfileInUse(profile, "42"));
    assert(releases == 1 && LinkTarget(singleton).empty() && LinkTarget(remembered) == record);
  }
  {
    point(ours);
    const std::string other = Made(directory + "/other");
    hand_off::EngineLock elsewhere;
    assert(hand_off::ClaimEngine(other, &elsewhere).verdict == hand_off::Verdict::kContinue && elsewhere.ours);
    assert(hand_off::ClaimProfile(profile, &elsewhere.profile).verdict == hand_off::Verdict::kContinue);
    seen(&elsewhere);
    ScriptedPacer pacer;
    releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(other, {"https://a/"}), pacer, &elsewhere, release, check);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, "42"));
    assert(releases == 1 && LinkTarget(singleton).empty() && LinkTarget(remembered) == record);
  }
  {
    point(ours);
    hand_off::Descriptor earlier = HoldExclusive(data + "/ardia.lock", Mine());
    Server server(data + "/ArdiaControl.sock", 8);
    server.answer = Opens;
    hand_off::EngineLock same;
    assert(hand_off::ClaimEngine(data, &same).verdict == hand_off::Verdict::kContinue && same.ours);
    assert(hand_off::ClaimProfile(profile, &same.profile).verdict == hand_off::Verdict::kContinue);
    seen(&same);
    ScriptedPacer pacer;
    pacer.on_poll = [&] { server.Pump(); };
    releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/"}), pacer, &same, release, check);
    assert(outcome.verdict == hand_off::Verdict::kHandedOff);
    assert(releases == 1 && server.lines.size() == 1);
    assert(LinkTarget(singleton).empty() && LinkTarget(remembered) == record);
    unlink((data + "/ArdiaControl.sock").c_str());
  }
  {
    point(ours);
    hand_off::EngineLock taken;
    assert(hand_off::ClaimProfile(profile, &taken.profile).verdict == hand_off::Verdict::kContinue);
    seen(&taken);
    ScriptedPacer pacer;
    releases = 0;
    const auto raced = [&] {
      ++releases;
      unlink(singleton.c_str());
      assert(symlink("box-77", singleton.c_str()) == 0);
    };
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &taken, raced, check);
    assert(outcome.err == ProfileInUse(profile, "42"));
    assert(releases == 1 && LinkTarget(singleton) == "box-77" && LinkTarget(remembered) == record);
  }
  {
    point(ours);
    alive = false;
    hand_off::EngineLock gone;
    assert(hand_off::ClaimProfile(profile, &gone.profile).verdict == hand_off::Verdict::kContinue);
    seen(&gone);
    ScriptedPacer pacer;
    releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &gone, release, check);
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
    assert(releases == 0 && LinkTarget(singleton) == ours);
    assert(gone.profile.ours);
  }
  alive = true;
  unlink(singleton.c_str());
  write_record("box-42:778");
  assert(!hand_off::SeenMisjudgedOwner(profile, probe));
  write_record(prior);
  assert(!hand_off::SeenMisjudgedOwner(profile, probe));
  write_record("box-42:");
  assert(!hand_off::SeenMisjudgedOwner(profile, probe));
  write_record("elsewhere-42:777");
  assert(!hand_off::SeenMisjudgedOwner(profile, probe));
  write_record("box-43:1");
  point(prior);
  const std::optional<hand_off::SeenOwner> lock_first = hand_off::SeenMisjudgedOwner(profile, probe);
  assert(lock_first && lock_first->pid == 42 && lock_first->target == prior);
  unlink(remembered.c_str());
  assert(!hand_off::RememberOwner(profile, hand_off::SeenOwner{42, prior, std::nullopt}));
  assert(LinkTarget(remembered).empty());
  assert(mkdir(remembered.c_str(), 0700) == 0 && mkdir((remembered + "/in-the-way").c_str(), 0700) == 0);
  assert(!hand_off::RememberOwner(profile, *evidence));
  assert(rmdir((remembered + "/in-the-way").c_str()) == 0 && rmdir(remembered.c_str()) == 0);
  assert(hand_off::RememberOwner(profile, *evidence) && LinkTarget(remembered) == record);
  unlink(remembered.c_str());
  for (const bool lock_taken_meanwhile : {false, true}) {
    point(ours);
    hand_off::EngineLock unrecordable;
    assert(hand_off::ClaimProfile(profile, &unrecordable.profile).verdict == hand_off::Verdict::kContinue);
    assert(unrecordable.profile.ours);
    seen(&unrecordable);
    hand_off::OwnerCheck failing = check;
    int asked_to_remember = 0;
    failing.remember = [&](const hand_off::SeenOwner&) {
      ++asked_to_remember;
      return false;
    };
    ScriptedPacer pacer;
    int released = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor("", {"https://a/"}), pacer, &unrecordable,
        [&] {
          ++released;
          unlink(singleton.c_str());
          if (lock_taken_meanwhile) assert(symlink("box-77", singleton.c_str()) == 0);
        },
        failing);
    assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.err == ProfileInUse(profile, "42"));
    assert(released == 1 && asked_to_remember == 1 && LinkTarget(remembered).empty());
    assert(LinkTarget(singleton) == (lock_taken_meanwhile ? "box-77" : prior));
    if (!lock_taken_meanwhile) {
      const std::optional<hand_off::SeenOwner> still = hand_off::SeenMisjudgedOwner(profile, probe);
      assert(still && still->pid == 42 && !still->remembered);
    }
  }
  unlink(singleton.c_str());
  const std::string held_profile = Made(directory + "/held-profile");
  passing_alive = true;
  const hand_off::SeenOwner passing{43, "box-43", 900};
  for (const std::string holder : {"42\n", "43\n"}) {
    const std::string folder = Made(held_profile + "/" + holder.substr(0, 2));
    const std::string folder_record = folder + "/ardia-profile-owner";
    if (holder == "43\n") assert(symlink(record.c_str(), folder_record.c_str()) == 0);
    hand_off::Descriptor owner_lock = HoldExclusive(folder + "/ardia-profile.lock", holder);
    hand_off::EngineLock beside;
    assert(hand_off::ClaimProfile(folder, &beside.profile).verdict == hand_off::Verdict::kContinue);
    assert(!beside.profile.ours);
    beside.profile_owner_seen = true;
    beside.seen_owner = holder == "42\n" ? evidence : std::optional<hand_off::SeenOwner>(passing);
    hand_off::OwnerCheck remembering;
    remembering.still_misjudged = check.still_misjudged;
    remembering.current = [&] { return hand_off::SeenMisjudgedOwner(folder, probe); };
    remembering.remember = [&](const hand_off::SeenOwner& owner) { return hand_off::RememberOwner(folder, owner); };
    ScriptedPacer pacer;
    int released = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor("", {"https://a/"}), pacer, &beside, [&] { ++released; }, remembering);
    assert(outcome.verdict == hand_off::Verdict::kFailed && released == 1 && pacer.events.empty());
    assert(LinkTarget(folder + "/SingletonLock").empty());
    assert(LinkTarget(folder_record) == (holder == "42\n" ? std::string() : record));
  }
  passing_alive = false;
  const std::string unlockable = Made(directory + "/unlockable");
  const std::string unlockable_lock = unlockable + "/SingletonLock";
  const std::string unlockable_record = unlockable + "/ardia-profile-owner";
  assert(symlink(prior.c_str(), unlockable_lock.c_str()) == 0);
  const hand_off::LockCall no_flock = +[](int, int) { return errno = ENOLCK, -1; };
  hand_off::OwnerCheck unlocked;
  unlocked.still_misjudged = check.still_misjudged;
  unlocked.current = [&] { return hand_off::SeenMisjudgedOwner(unlockable, probe); };
  unlocked.remember = [&](const hand_off::SeenOwner& owner) { return hand_off::RememberOwner(unlockable, owner); };
  const auto settled_owner = [](pid_t) { return std::optional<int64_t>(3600 * 1000); };
  const auto guarded = [&](hand_off::EngineLock* headless, ScriptedPacer& pacer) {
    assert(hand_off::ClaimLocks(unlockable, "", headless, no_flock).verdict == hand_off::Verdict::kContinue);
    assert(!headless->profile.fd.valid() && headless->profile.dir == unlockable);
    const hand_off::Owner owner = [&]() -> std::optional<pid_t> {
      headless->seen_owner = hand_off::SeenMisjudgedOwner(unlockable, probe);
      if (!headless->seen_owner) return std::nullopt;
      return headless->seen_owner->pid;
    };
    return hand_off::GuardProfile(unlockable, owner, settled_owner, pacer, &headless->profile_owner_seen);
  };
  for (int launch = 0; launch < 3; ++launch) {
    hand_off::EngineLock headless;
    ScriptedPacer pacer;
    const hand_off::OwnerSocket socket = guarded(&headless, pacer);
    assert(socket == hand_off::OwnerSocket::kSilent && headless.profile_owner_seen && pacer.events.empty());
    const hand_off::Outcome outcome = hand_off::RefuseBesideSilentOwner(headless, socket);
    assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.err == ProfileInUse(unlockable, "42"));
    assert(LinkTarget(unlockable_lock) == prior && LinkTarget(unlockable_record).empty());
  }
  {
    hand_off::EngineLock headless;
    ScriptedPacer pacer;
    hand_off::OwnerSocket socket;
    {
      Server answering(unlockable + "/SingletonSocket", 8);
      socket = guarded(&headless, pacer);
    }
    assert(socket == hand_off::OwnerSocket::kAnswered);
    assert(hand_off::RefuseBesideSilentOwner(headless, socket).verdict == hand_off::Verdict::kContinue);
    unlink((unlockable + "/SingletonSocket").c_str());
    int released = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor("", {"https://a/"}), pacer, &headless,
        [&] {
          ++released;
          unlink(unlockable_lock.c_str());
        },
        unlocked);
    assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.err == ProfileInUse(unlockable, "42"));
    assert(released == 1 && LinkTarget(unlockable_lock).empty() && LinkTarget(unlockable_record) == record);
  }
  passing_alive = true;
  for (const bool overlapping : {true, false}) {
    if (overlapping) assert(symlink("box-43", unlockable_lock.c_str()) == 0);
    hand_off::EngineLock headless;
    ScriptedPacer pacer;
    const hand_off::OwnerSocket socket = guarded(&headless, pacer);
    assert(socket == hand_off::OwnerSocket::kSilent);
    assert(headless.seen_owner && headless.seen_owner->pid == (overlapping ? 43 : 42));
    const hand_off::Outcome outcome = hand_off::RefuseBesideSilentOwner(headless, socket);
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(unlockable, overlapping ? "43" : "42"));
    assert(LinkTarget(unlockable_record) == record);
    unlink(unlockable_lock.c_str());
  }
  {
    const std::string deep = Made(directory + "/" + std::string(120, 'u'));
    const std::string deep_lock = deep + "/SingletonLock";
    const std::string deep_record = deep + "/ardia-profile-owner";
    assert(symlink(prior.c_str(), deep_lock.c_str()) == 0);
    for (const std::string& owner_named : {prior, std::string("box-43")}) {
      unlink(deep_lock.c_str());
      assert(symlink(owner_named.c_str(), deep_lock.c_str()) == 0);
      hand_off::EngineLock headless;
      assert(hand_off::ClaimLocks(deep, "", &headless, no_flock).verdict == hand_off::Verdict::kContinue);
      assert(!headless.profile.fd.valid());
      const hand_off::Owner owner = [&]() -> std::optional<pid_t> {
        headless.seen_owner = hand_off::SeenMisjudgedOwner(deep, probe);
        if (!headless.seen_owner) return std::nullopt;
        return headless.seen_owner->pid;
      };
      ScriptedPacer pacer;
      const hand_off::OwnerSocket socket =
          hand_off::GuardProfile(deep, owner, settled_owner, pacer, &headless.profile_owner_seen);
      assert(socket == hand_off::OwnerSocket::kSilent && pacer.events.empty());
      const hand_off::Outcome outcome = hand_off::RefuseBesideSilentOwner(headless, socket);
      assert(outcome.verdict == hand_off::Verdict::kFailed);
      assert(outcome.err == ProfileInUse(deep, owner_named == prior ? "42" : "43"));
      assert(LinkTarget(deep_lock) == owner_named && LinkTarget(deep_record).empty());
    }
  }
  passing_alive = false;
  {
    hand_off::EngineLock beside;
    beside.profile.dir = unlockable;
    beside.seen_owner = evidence;
    assert(hand_off::RefuseBesideSilentOwner(beside, hand_off::OwnerSocket::kSilent).verdict ==
           hand_off::Verdict::kFailed);
    assert(hand_off::RefuseBesideSilentOwner(beside, hand_off::OwnerSocket::kAnswered).verdict ==
           hand_off::Verdict::kContinue);
    assert(hand_off::RefuseBesideSilentOwner(beside, hand_off::OwnerSocket::kUnknown).verdict ==
           hand_off::Verdict::kContinue);
    hand_off::EngineLock locked;
    assert(hand_off::ClaimProfile(unlockable, &locked.profile).verdict == hand_off::Verdict::kContinue);
    locked.seen_owner = evidence;
    assert(locked.profile.fd.valid());
    assert(hand_off::RefuseBesideSilentOwner(locked, hand_off::OwnerSocket::kSilent).verdict ==
           hand_off::Verdict::kContinue);
    beside.seen_owner.reset();
    assert(hand_off::RefuseBesideSilentOwner(beside, hand_off::OwnerSocket::kSilent).verdict ==
           hand_off::Verdict::kContinue);
    hand_off::EngineLock no_profile;
    no_profile.seen_owner = evidence;
    assert(hand_off::RefuseBesideSilentOwner(no_profile, hand_off::OwnerSocket::kSilent).verdict ==
           hand_off::Verdict::kContinue);
  }
  struct Restart {
    std::string name;
    bool named_by_lock;
    bool lock_released_first;
    bool owner_exits;
  };
  for (const Restart& restart : {Restart{"recorded", false, false, true}, Restart{"named", true, false, true},
                                 Restart{"recorded-unlocked", false, true, true},
                                 Restart{"recorded-staying", false, true, false},
                                 Restart{"named-unlocked", true, true, true}}) {
    alive = true;
    const std::string restart_data = Made(directory + "/restart-" + restart.name);
    const std::string restart_profile = Made(restart_data + "/Chromium");
    const std::string restart_record = restart_profile + "/ardia-profile-owner";
    assert(symlink((restart.named_by_lock ? prior : record).c_str(),
                   (restart.named_by_lock ? restart_profile + "/SingletonLock" : restart_record).c_str()) == 0);
    std::optional<hand_off::Descriptor> exiting;
    if (!restart.lock_released_first) exiting.emplace(HoldExclusive(restart_data + "/ardia.lock", "42\n"));
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimLocks(restart_profile, restart_data, &relaunch).verdict == hand_off::Verdict::kContinue);
    assert(relaunch.profile.ours && relaunch.ours);
    relaunch.seen_owner = hand_off::SeenMisjudgedOwner(restart_profile, probe);
    relaunch.profile_owner_seen = true;
    assert(relaunch.seen_owner && relaunch.seen_owner->pid == 42);
    assert(relaunch.seen_owner->remembered == !restart.named_by_lock);
    hand_off::OwnerCheck restarting;
    restarting.still_misjudged = check.still_misjudged;
    restarting.current = [&] { return hand_off::SeenMisjudgedOwner(restart_profile, probe); };
    restarting.remember = [&](const hand_off::SeenOwner& owner) { return hand_off::RememberOwner(restart_profile, owner); };
    restarting.forget = [&] { hand_off::ForgetOwner(restart_profile); };
    ScriptedPacer pacer;
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 4 && restart.owner_exits) {
        exiting.reset();
        alive = false;
      }
    };
    int released = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor(restart_data, {}), pacer, &relaunch, [&] { ++released; }, restarting);
    if (restart.named_by_lock) {
      assert(outcome.verdict == hand_off::Verdict::kFailed && released == 1);
      if (restart.lock_released_first) assert(pacer.sleeps == 0);
    } else if (!restart.owner_exits) {
      assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.err == ProfileInUse(restart_profile, "42"));
      assert(released == 1 && pacer.now == kStart + hand_off::kGraceMilliseconds);
      assert(LinkTarget(restart_record) == record);
    } else {
      assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
      assert(released == 0 && pacer.sleeps == 4);
    }
  }
  {
    alive = true;
    const std::string stale_data = Made(directory + "/stale-record");
    const std::string stale_profile = Made(stale_data + "/Chromium");
    const std::string stale_record = stale_profile + "/ardia-profile-owner";
    assert(symlink("box-42:1", stale_record.c_str()) == 0);
    hand_off::EngineLock fresh;
    assert(hand_off::ClaimLocks(stale_profile, stale_data, &fresh).verdict == hand_off::Verdict::kContinue);
    assert(fresh.profile.ours && !hand_off::SeenMisjudgedOwner(stale_profile, probe));
    hand_off::OwnerCheck forgetting;
    forgetting.still_misjudged = check.still_misjudged;
    forgetting.current = [&] { return hand_off::SeenMisjudgedOwner(stale_profile, probe); };
    forgetting.forget = [&] { hand_off::ForgetOwner(stale_profile); };
    ScriptedPacer pacer;
    int released = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(
        LaunchFor(stale_data, {}), pacer, &fresh, [&] { ++released; }, forgetting);
    assert(outcome.verdict == hand_off::Verdict::kContinue && released == 0);
    assert(LinkTarget(stale_record).empty());
    assert(symlink(record.c_str(), stale_record.c_str()) == 0);
    hand_off::EngineLock beside_live;
    assert(hand_off::ClaimLocks(stale_profile, "", &beside_live).verdict == hand_off::Verdict::kContinue);
    const hand_off::Outcome refused = hand_off::HandOffAfterSingleton(
        LaunchFor("", {}), pacer, &beside_live, [&] { ++released; }, forgetting);
    assert(refused.verdict == hand_off::Verdict::kFailed && LinkTarget(stale_record) == record);
  }
}

void ProfileRestart(const std::string& directory) {
  const std::string data = Made(directory + "/restarting");
  const std::string profile = Made(data + "/Chromium");
  {
    std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", "1\n"));
    std::optional<hand_off::Descriptor> profile_held(HoldExclusive(profile + "/ardia-profile.lock", "1\n"));
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue);
    assert(hand_off::ClaimProfile(profile, &relaunch.profile).verdict == hand_off::Verdict::kContinue);
    ScriptedPacer pacer;
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 3) engine.reset();
      if (pacer.sleeps == 6) profile_held.reset();
    };
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/"}), pacer, &relaunch, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
    assert(releases == 0);
    assert(relaunch.ours && relaunch.profile.ours);
    assert(pacer.sleeps == 6);
    assert(Read(data + "/ardia-engine.lock") == Mine() && Read(profile + "/ardia-profile.lock") == Mine());
  }
  {
    std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", "1\n"));
    hand_off::Descriptor profile_held = HoldExclusive(profile + "/ardia-profile.lock", "7\n");
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue);
    assert(hand_off::ClaimProfile(profile, &relaunch.profile).verdict == hand_off::Verdict::kContinue);
    ScriptedPacer pacer;
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 2) engine.reset();
    };
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/"}), pacer, &relaunch, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kFailed);
    assert(outcome.err == ProfileInUse(profile, "7"));
    assert(releases == 1 && !relaunch.ours && !relaunch.profile.ours);
    assert(!Locked(data + "/ardia-engine.lock"));
    assert(pacer.now == kStart + hand_off::kGraceMilliseconds);
  }
  {
    hand_off::EngineLock fresh;
    assert(hand_off::ClaimProfile(profile, &fresh.profile).verdict == hand_off::Verdict::kContinue);
    assert(fresh.profile.ours);
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor("", {}), pacer, &fresh, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kContinue && releases == 0 && pacer.events.empty());
  }
}

void GraceWithoutLinks(const std::string& directory) {
  const std::string data = Made(directory + "/exiting");
  std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", "1\n"));
  Server backlog(data + "/ArdiaControl.sock", 8);
  backlog.accepting = false;
  hand_off::EngineLock relaunch;
  assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue && !relaunch.ours);
  ScriptedPacer pacer;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == 7) engine.reset();
  };
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(data, {}), pacer, &relaunch, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.out.empty() && outcome.err.empty());
  assert(releases == 0 && relaunch.ours);
  assert(pacer.sleeps == 7);
  assert(Read(data + "/ardia-engine.lock") == Mine());
}

void GraceNeedsAReply(const std::string& directory) {
  {
    const std::string data = Made(directory + "/exiting");
    std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", Mine()));
    std::optional<Server> backlog(std::in_place, data + "/ArdiaControl.sock", 8);
    backlog->accepting = false;
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue && !relaunch.ours);
    ScriptedPacer pacer;
    pacer.on_poll = [&] { backlog.reset(); };
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 4) engine.reset();
    };
    int releases = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/", "https://b/"}),
                                                                      pacer, &relaunch, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.out.empty() && outcome.err.empty());
    assert(releases == 0 && relaunch.ours);
    assert(pacer.polls >= 1 && pacer.sleeps == 4);
    assert(Read(data + "/ardia-engine.lock") == Mine());
  }
  {
    const std::string data = Made(directory + "/hanging-up");
    std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", Mine()));
    Server server(data + "/ArdiaControl.sock", 8);
    server.hang_up = true;
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue);
    ScriptedPacer pacer;
    pacer.on_poll = [&] { server.Pump(); };
    pacer.on_sleep = [&] {
      if (pacer.sleeps == 2) engine.reset();
    };
    int releases = 0;
    const hand_off::Outcome outcome =
        hand_off::HandOffAfterSingleton(LaunchFor(data, {"https://a/"}), pacer, &relaunch, [&] { ++releases; });
    assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.out.empty() && outcome.err.empty());
    assert(releases == 0 && relaunch.ours && pacer.sleeps == 2);
    assert(server.lines.size() == 1);
  }
  {
    const std::string data = Made(directory + "/live");
    hand_off::Descriptor engine = HoldExclusive(data + "/ardia-engine.lock", Mine());
    Server server(data + "/ArdiaControl.sock", 8);
    server.answer = Opens;
    hand_off::EngineLock beside;
    assert(hand_off::ClaimEngine(data, &beside).verdict == hand_off::Verdict::kContinue);
    ScriptedPacer pacer;
    pacer.on_poll = [&] { server.Pump(); };
    int releases = 0;
    size_t asked_before_release = 0;
    const Strings links = {"https://a/", "https://b/", "https://c/"};
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor(data, links), pacer, &beside, [&] {
      ++releases;
      asked_before_release = server.lines.size();
    });
    assert(outcome.verdict == hand_off::Verdict::kHandedOff);
    assert(outcome.out == "Ardia hand-off: Another Ardia (pid " + std::to_string(getpid()) + ") is running with " + data +
                              ", so it opened the 3 links.");
    assert(releases == 1 && asked_before_release == 1 && pacer.sleeps == 0);
    assert((server.lines == Strings{hand_off::OpenUrlsRequest(1, links)}));
  }
}

void GoneAfterGrace(const std::string& directory) {
  {
    const std::string data = Made(directory + "/quitting");
    std::optional<hand_off::Descriptor> engine(HoldExclusive(data + "/ardia-engine.lock", Mine()));
    Server backlog(data + "/ArdiaControl.sock", 8);
    backlog.accepting = false;
    hand_off::EngineLock relaunch;
    assert(hand_off::ClaimEngine(data, &relaunch).verdict == hand_off::Verdict::kContinue);
    ScriptedPacer pacer;
    int releases = 0;
    const hand_off::Outcome outcome = hand_off::HandOffAfterSingleton(LaunchFor(data, {}), pacer, &relaunch, [&] {
      ++releases;
      engine.reset();
    });
    assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.out.empty());
    assert(outcome.err == "Ardia hand-off: The Ardia that was using " + data +
                              " quit before it took this launch. Open Ardia again.");
    assert(releases == 1 && pacer.sleeps == kGraceSleeps);
  }
  {
    const std::string data = Made(directory + "/earlier");
    std::optional<hand_off::Descriptor> earlier(HoldExclusive(data + "/ardia.lock", Mine()));
    Server backlog(data + "/ArdiaControl.sock", 8);
    backlog.accepting = false;
    ScriptedPacer pacer;
    const hand_off::Outcome outcome =
        hand_off::HandOffToEarlier(LaunchFor(data, {}), pacer, [&] { earlier.reset(); }, false);
    assert(outcome.verdict == hand_off::Verdict::kFailed && outcome.out.empty());
    assert(outcome.err == "Ardia hand-off: An earlier Ardia was using " + data +
                              " but quit before it took this launch. Open Ardia again.");
  }
}

void ProfileLockUnsupported(const std::string& directory) {
  const std::vector<std::pair<int, hand_off::LockCall>> unsupported = {
      {ENOLCK, +[](int, int) { return errno = ENOLCK, -1; }},
      {EOPNOTSUPP, +[](int, int) { return errno = EOPNOTSUPP, -1; }},
      {ENOSYS, +[](int, int) { return errno = ENOSYS, -1; }},
      {EIO, +[](int, int) { return errno = EIO, -1; }},
  };
  for (const auto& [error, call] : unsupported) {
    const std::string data = Made(directory + "/" + std::to_string(error));
    const std::string profile = data + "/Chromium";
    const std::string refusal = "Ardia hand-off: Ardia didn't start because it couldn't lock " + profile +
                                "/ardia-profile.lock (" + strerror(error) + ").";
    hand_off::EngineLock headless;
    const hand_off::Outcome claimed = hand_off::ClaimLocks(profile, "", &headless, call);
    if (error == EIO) {
      assert(claimed.verdict == hand_off::Verdict::kFailed && claimed.err == refusal);
    } else {
      assert(claimed.verdict == hand_off::Verdict::kContinue && claimed.err.empty());
      assert(!headless.profile.fd.valid() && !headless.profile.ours && headless.profile.dir == profile);
      ScriptedPacer pacer;
      int releases = 0;
      const hand_off::Outcome after =
          hand_off::HandOffAfterSingleton(LaunchFor("", {"https://a/"}), pacer, &headless, [&] { ++releases; });
      assert(after.verdict == hand_off::Verdict::kContinue && releases == 0 && pacer.events.empty());
    }
    hand_off::EngineLock app;
    const hand_off::Outcome refused = hand_off::ClaimLocks(profile, data, &app, call);
    assert(refused.verdict == hand_off::Verdict::kFailed && refused.err == refusal);
    assert(!app.fd.valid() && !app.profile.fd.valid());
  }
}

void LockOrder(const std::string& directory) {
  const std::string data = Made(directory + "/data");
  const std::string profile = Made(data + "/Chromium");
  const std::string engine_path = data + "/ardia-engine.lock";
  hand_off::EngineLock first;
  assert(hand_off::ClaimProfile(profile, &first.profile).verdict == hand_off::Verdict::kContinue && first.profile.ours);
  hand_off::EngineLock second;
  assert(hand_off::ClaimLocks(profile, data, &second).verdict == hand_off::Verdict::kContinue);
  assert(second.profile.fd.valid() && !second.profile.ours && second.fd.valid() && !second.ours);
  assert(!Locked(engine_path));
  ScriptedPacer pacer;
  pacer.on_sleep = [&] {
    if (pacer.sleeps == 2) {
      assert(hand_off::ClaimEngine(data, &first).verdict == hand_off::Verdict::kContinue && first.ours);
    }
    if (pacer.sleeps == 6) first = hand_off::EngineLock();
  };
  int releases = 0;
  const hand_off::Outcome outcome =
      hand_off::HandOffAfterSingleton(LaunchFor(data, {}), pacer, &second, [&] { ++releases; });
  assert(outcome.verdict == hand_off::Verdict::kContinue && outcome.err.empty());
  assert(releases == 0 && second.ours && second.profile.ours && pacer.sleeps == 6);
  assert(Read(engine_path) == Mine() && Read(profile + "/ardia-profile.lock") == Mine());
  hand_off::EngineLock third;
  assert(hand_off::ClaimLocks(profile, data, &third).verdict == hand_off::Verdict::kContinue);
  assert(!third.ours && !third.profile.ours && Read(engine_path) == Mine());
}

void Sentinel() {
  assert(std::string_view(hand_off::kHandOffSentinel) == hand_off::kMarker);
  assert(StartsWith(hand_off::Failed("x").err, std::string(hand_off::kHandOffSentinel)));
}

void Folders() {
  assert(hand_off::FolderFile("/a/b", "x") == "/a/b/x");
  assert(hand_off::FolderFile("/a/b/", "x") == "/a/b/x");
  ScriptedPacer pacer;
  assert(hand_off::ReachSocket("/" + std::string(200, 'a'), pacer, kStart, Held, Me()).problem ==
         "the control socket's path is too long");
  assert(pacer.events.empty());
}

void Args() {
  assert(hand_off::LaunchArgs({"/custom/path", "https://a/"}, {"ardia", "--data-dir", "/custom/path", "https://a/"}) ==
         (Strings{"https://a/"}));
  assert(hand_off::LaunchArgs({"https://a/"}, {"ardia", "--data-dir=/custom/path", "https://a/"}) == (Strings{"https://a/"}));
  assert(hand_off::LaunchArgs({"--data-dir", "/x"}, {"ardia", "--", "--data-dir", "/x"}) == (Strings{"--data-dir", "/x"}));
  assert(hand_off::LaunchArgs({"https://a/"}, {"ardia", "--data-dir", "--background", "https://a/"}) ==
         (Strings{"https://a/"}));
  assert(hand_off::LaunchArgs({"page.html", "page.html"}, {"ardia", "--data-dir", "page.html", "page.html"}) ==
         (Strings{"page.html"}));
  assert(hand_off::LaunchArgs({"https://a/"}, {"ardia", "--data-dir", "-x", "https://a/"}) == (Strings{"https://a/"}));
  assert(hand_off::LaunchArgs({"https://a/"}, {}) == (Strings{"https://a/"}));
  const hand_off::Takeable takeable = hand_off::TakeableUrls(
      {"https://example.com/", "file:///home/me/page%20one.html", "", "chrome://settings/", "about:blank",
       "mailto:someone@example.com", "http://example.com/a?b=c#d"});
  assert(takeable.asked == 7);
  assert((takeable.urls == Strings{"https://example.com/", "file:///home/me/page%20one.html", "http://example.com/a?b=c#d"}));
  Strings many(70, "https://example.com/");
  const hand_off::Takeable capped = hand_off::TakeableUrls(many);
  assert(capped.asked == 70);
  assert(capped.urls.size() == ardia::linux_open_urls::kLaunchUrls);
  assert(hand_off::TakeableUrls({}).asked == 0);
}

}

int main(int argc, char** argv) {
  assert(argc >= 2);
  const std::string scenario = argv[1];
  const std::string directory = argc >= 3 ? argv[2] : "";
  if (scenario == "engine-lock") {
    EngineLock(directory);
  } else if (scenario == "engine-lock-refused") {
    EngineLockRefused(directory);
  } else if (scenario == "earlier") {
    Earlier(directory);
  } else if (scenario == "earlier-releases-first") {
    EarlierReleasesFirst(directory);
  } else if (scenario == "earlier-quits") {
    EarlierQuits(directory);
  } else if (scenario == "requests") {
    Requests();
  } else if (scenario == "plans") {
    Plans();
  } else if (scenario == "batch") {
    Batch(directory);
  } else if (scenario == "window") {
    Window(directory);
  } else if (scenario == "deliver") {
    Deliver(directory);
  } else if (scenario == "refused-link") {
    RefusedLink(directory);
  } else if (scenario == "closed") {
    Closed(directory);
  } else if (scenario == "invalid") {
    Invalid(directory);
  } else if (scenario == "hung-up") {
    HungUp(directory);
  } else if (scenario == "saturated") {
    Saturated(directory);
  } else if (scenario == "never-answers") {
    NeverAnswers(directory);
  } else if (scenario == "slow-fragments") {
    Fragments(directory, 9000, false);
  } else if (scenario == "fragments") {
    Fragments(directory, 3000, true);
  } else if (scenario == "late") {
    Late(directory);
  } else if (scenario == "never-bound") {
    NeverBound(directory);
  } else if (scenario == "released") {
    Released(directory);
  } else if (scenario == "restart") {
    Restart(directory);
  } else if (scenario == "profile-owner") {
    ProfileOwner(directory);
  } else if (scenario == "profile-guard") {
    ProfileGuard(directory);
  } else if (scenario == "starting-holder") {
    StartingHolder(directory);
    SettledClaimRestampsLink(directory);
    ClockStepBehindClaimRestampsLink(directory);
  } else if (scenario == "owner-age") {
    OwnerAge();
  } else if (scenario == "printable") {
    PrintableText(directory);
  } else if (scenario == "lock-owner") {
    LockOwner(directory);
  } else if (scenario == "peer") {
    Peer(directory);
  } else if (scenario == "switches") {
    Switches(directory);
  } else if (scenario == "free-at-retry") {
    FreeAtRetry(directory);
  } else if (scenario == "held-continues") {
    HeldContinues(directory);
  } else if (scenario == "grace-without-links") {
    GraceWithoutLinks(directory);
  } else if (scenario == "profile-lock") {
    ProfileLock(directory);
  } else if (scenario == "profile-held") {
    ProfileHeld(directory);
  } else if (scenario == "legacy-owner") {
    LegacyOwner(directory);
  } else if (scenario == "profile-restart") {
    ProfileRestart(directory);
  } else if (scenario == "grace-needs-a-reply") {
    GraceNeedsAReply(directory);
  } else if (scenario == "gone-after-grace") {
    GoneAfterGrace(directory);
  } else if (scenario == "profile-lock-unsupported") {
    ProfileLockUnsupported(directory);
  } else if (scenario == "lock-order") {
    LockOrder(directory);
  } else if (scenario == "sentinel") {
    Sentinel();
  } else if (scenario == "folders") {
    Folders();
  } else if (scenario == "args") {
    Args();
  } else {
    return 2;
  }
  std::printf("ok\n");
  return 0;
}
