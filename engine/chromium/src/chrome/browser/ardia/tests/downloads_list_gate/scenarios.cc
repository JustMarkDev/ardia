#include <cstdio>
#include <utility>
#include <vector>

#include "chrome/browser/ardia/ac_downloads_list_gate.h"

namespace {

int failures = 0;

void Expect(bool ok, const char* what) {
  if (!ok) {
    std::printf("FAIL %s\n", what);
    ++failures;
  }
}

struct Manager {
  bool loaded = false;
  size_t history = 0;
  size_t rows = 0;
  void Load() {
    rows += history;
    loaded = true;
  }
};

struct Answers {
  std::vector<size_t> lists;
};

class Reply {
 public:
  explicit Reply(Answers* to) : to_(to) {}
  Reply(Reply&& other) : to_(std::exchange(other.to_, nullptr)) {}
  Reply& operator=(Reply&& other) {
    to_ = std::exchange(other.to_, nullptr);
    return *this;
  }
  ~Reply() {
    if (to_) {
      Expect(false, "a reply was dropped unanswered");
    }
  }
  void Send(size_t rows) { std::exchange(to_, nullptr)->lists.push_back(rows); }
  void Error() { to_ = nullptr; }

 private:
  Answers* to_;
};

class State {
 public:
  explicit State(Manager* regular) : regular_(regular) {
    if (!regular->loaded) {
      gate_.Await(regular);
    }
  }
  void List(Reply reply) { Answer(gate_.Ask(std::move(reply))); }
  void Loaded() {
    regular_->Load();
    Answer(gate_.Loaded(regular_));
  }
  void GoingDown() { Answer(gate_.Loaded(regular_)); }
  void Release() {
    for (Reply& reply : gate_.Close()) {
      reply.Error();
    }
  }
  size_t private_rows = 0;

 private:
  void Answer(std::vector<Reply> replies) {
    for (Reply& reply : replies) {
      reply.Send(regular_->rows + private_rows);
    }
  }
  Manager* regular_;
  ardia::DownloadsListGate<Manager*, Reply> gate_;
};

void ListsWaitForHistory(size_t sessions) {
  Manager manager{.history = 4 * sessions};
  State state(&manager);
  Answers answers;
  state.List(Reply(&answers));
  state.List(Reply(&answers));
  Expect(answers.lists.empty(), "lists asked before history loads wait");
  state.Loaded();
  Expect(answers.lists == std::vector<size_t>{4 * sessions, 4 * sessions},
         "loading answers every early list with every row of every session");
  state.List(Reply(&answers));
  Expect(answers.lists.size() == 3, "a list after the load answers at once");
}

void LiveAndPrivateRowsJoinTheHistory() {
  Manager manager{.history = 4, .rows = 1};
  State state(&manager);
  state.private_rows = 2;
  Answers answers;
  state.List(Reply(&answers));
  Expect(answers.lists.empty(), "a live or private download doesn't open the gate");
  state.Loaded();
  Expect(answers.lists == std::vector<size_t>{7},
         "the answer holds the live, private and history rows once");
}

void GoingDownAndReleaseNeverStrandAList() {
  Manager down{.history = 4};
  State going(&down);
  Answers answers;
  going.List(Reply(&answers));
  going.GoingDown();
  Expect(answers.lists.size() == 1, "a manager going down answers with what it has");
  Manager held{.history = 4};
  State released(&held);
  released.List(Reply(&answers));
  released.Release();
  released.List(Reply(&answers));
  Expect(answers.lists.size() == 2, "after a release a list answers at once");
}

void GateEdges() {
  ardia::DownloadsListGate<int, int> gate;
  gate.Await(1);
  gate.Await(1);
  gate.Await(2);
  Expect(gate.Ask(7).empty() && gate.Loaded(1).empty() && gate.Loaded(1).empty(),
         "one of two managers loading answers nothing");
  Expect(gate.Loaded(3).empty(), "a manager never awaited changes nothing");
  Expect(gate.Loaded(2) == std::vector<int>{7}, "the last load answers the held list");
  Expect(gate.Ask(8) == std::vector<int>{8} && gate.waiting() == 0, "an open gate answers at once");
}

}

int main() {
  ListsWaitForHistory(1);
  ListsWaitForHistory(3);
  LiveAndPrivateRowsJoinTheHistory();
  GoingDownAndReleaseNeverStrandAList();
  GateEdges();
  if (failures) {
    std::printf("%d downloads list gate scenarios failed\n", failures);
    return 1;
  }
  std::printf("downloads list gate scenarios passed\n");
  return 0;
}
