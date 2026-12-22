#include "fake_chromium.h"

AC_ARGS_CALL(ac_tracing_begin);
AC_ARGS_CALL(ac_tracing_end);

namespace {

using ardia::Answers;

int failures = 0;
constexpr char kFile[] = "/Ardia Trace 2026-03-04 at 05.06.07.089.json";

void Expect(bool ok, const char* what) {
  if (!ok) {
    std::printf("FAIL %s\n", what);
    ++failures;
  }
}

content::TracingController& Controller() {
  return *content::TracingController::GetInstance();
}

void Advance(int ms) {
  base::SequencedTaskRunner::GetCurrentDefault()->Advance(ms);
}

void Fresh() {
  Controller() = content::TracingController();
  *base::SequencedTaskRunner::GetCurrentDefault() = {};
  fake::files.clear();
  fake::folders.clear();
  fake::downloads = "/downloads";
  fake::temp = "/temp";
  base::Time::now.local = {2026, 3, 3, 4, 5, 6, 7, 89};
}

void Begin(Answers& answers) {
  ardia::ArgsCall call(&answers, false);
  ac_tracing_begin(call);
}

void End(Answers& answers, bool keep) {
  ardia::ArgsCall call(&answers, keep);
  ac_tracing_end(call);
}

void EndAndFinish(Answers& answers, bool keep) {
  End(answers, keep);
  base::ThreadPool::RunAll();
  Controller().Finish();
  base::ThreadPool::RunAll();
}

const Answers kStarted{"started=true"};
const Answers kNotStarted{"started=false"};
const Answers kNoPath{"path=null"};

void BeginAnswersOnceTheEngineConfirms() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Advance(9900);
  Expect(begin.empty(), "begin waits for the engine");
  Controller().Confirm();
  Expect(begin == kStarted, "a confirmed start answers true");
  Advance(20000);
  Expect(begin == kStarted && Controller().stops == 0, "a confirmed trace keeps running");
  EndAndFinish(end, false);
}

void ASecondBeginIsRefused() {
  Fresh();
  Answers first, second, third, end;
  Begin(first);
  Begin(second);
  Expect(second == kNotStarted && first.empty(), "a begin during a pending start is refused and leaves it alone");
  Controller().Confirm();
  Begin(third);
  Expect(third == kNotStarted && first == kStarted, "a begin while tracing is refused");
  EndAndFinish(end, true);
  Expect(end == Answers{std::string("path=/downloads") + kFile}, "the refused begins leave the first trace whole");
}

void AStartTheEngineRefusesAnswersFalse() {
  Fresh();
  Answers refused, again, end;
  Controller().refuses_start = true;
  Begin(refused);
  Expect(refused == kNotStarted, "a refused start answers false at once");
  Controller().refuses_start = false;
  Begin(again);
  Controller().Confirm();
  Expect(again == kStarted, "a refused start leaves room for the next one");
  EndAndFinish(end, false);
}

void AStartThatDiesAnswersFalse() {
  Fresh();
  Answers begin;
  Begin(begin);
  Controller().tracing = false;
  Advance(100);
  Expect(begin == kNotStarted && Controller().stops == 0, "a trace that ended before it started answers false");
}

void AStartThatNeverConfirmsIsStopped() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Advance(9999);
  Expect(begin.empty() && Controller().stops == 0, "the engine gets the full 10 seconds");
  Advance(1);
  Expect(begin == kNotStarted, "after 10 seconds begin answers false");
  Expect(Controller().stops == 1, "after 10 seconds the engine is told to stop");
  End(end, true);
  Expect(end == kNoPath, "a trace that was given up can't be ended");
  Controller().Confirm();
  Expect(Controller().stops == 2 && begin.size() == 1, "a late confirmation stops the engine again");
  Controller().Finish();
  Answers next;
  Begin(next);
  Controller().Confirm();
  Expect(next == kStarted, "a new trace starts after one was given up");
  EndAndFinish(end, false);
}

void EndWithoutATraceAnswersNull() {
  Fresh();
  Answers end;
  End(end, true);
  Expect(end == kNoPath, "end without a trace answers null at once");
  base::ThreadPool::RunAll();
  Expect(Controller().stops + Controller().stops_into_file == 0 && fake::folders.empty(),
         "end without a trace touches nothing");
}

void EndDuringAPendingStartAnswersIt() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  End(end, true);
  Expect(begin == kNotStarted, "end answers the pending start with false");
  Controller().Confirm();
  Expect(Controller().stops == 0, "a confirmation after end doesn't throw the trace away");
  base::ThreadPool::RunAll();
  Controller().Finish();
  Expect(end == Answers{std::string("path=/downloads") + kFile} && begin.size() == 1,
         "the trace is still written");
  Advance(20000);
  Expect(Controller().stops == 0, "the ended start isn't watched any longer");
}

void KeepWritesToDownloads() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  End(end, true);
  base::ThreadPool::RunAll();
  Expect(end.empty() && Controller().stops_into_file == 1, "end waits for the file");
  Controller().Finish();
  const std::string path = std::string("/downloads") + kFile;
  Expect(end == Answers{"path=" + path}, "a kept trace answers its path");
  base::ThreadPool::RunAll();
  Expect(fake::files == std::set<std::string>{path}, "a kept trace stays in Downloads");
  Expect(fake::folders.contains("/downloads"), "a missing Downloads folder is created");
}

void DiscardDeletesTheFile() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  End(end, false);
  base::ThreadPool::RunAll();
  Controller().Finish();
  Expect(fake::files == std::set<std::string>{std::string("/temp") + kFile}, "a discarded trace goes to the temporary folder");
  Expect(end.empty(), "end waits for the deletion");
  base::ThreadPool::RunAll();
  Expect(end == kNoPath && fake::files.empty(), "a discarded trace is deleted and answers null");
}

void AStopTheEngineRefusesAnswersNull() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  Controller().refuses_stop = true;
  End(end, true);
  base::ThreadPool::RunAll();
  Expect(end == kNoPath, "a refused stop answers null");
}

void AFileThatNeverArrivesAnswersNull() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  End(end, true);
  base::ThreadPool::RunAll();
  Advance(59999);
  Expect(end.empty(), "the engine gets the full 60 seconds to write the file");
  Advance(1);
  Expect(end == kNoPath, "after 60 seconds end answers null");
  Controller() = content::TracingController();
  Answers next, next_end;
  Begin(next);
  Controller().Confirm();
  EndAndFinish(next_end, true);
  Expect(next_end == Answers{std::string("path=/downloads") + kFile}, "a new trace is saved after one that never ended");
}

void AFileThatArrivesLateIsDeleted() {
  for (const bool keep : {true, false}) {
    Fresh();
    Answers begin, end;
    Begin(begin);
    Controller().Confirm();
    End(end, keep);
    base::ThreadPool::RunAll();
    Advance(60000);
    Controller().Finish();
    Expect(fake::files.size() == 1, "the engine wrote its file after the limit");
    base::ThreadPool::RunAll();
    Expect(fake::files.empty(), "a file that arrives after the limit is deleted");
    Expect(end == kNoPath, "a late file doesn't answer end again");
  }
}

void ASlowFolderCountsTowardsTheLimit() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  End(end, true);
  Advance(60000);
  Expect(end == kNoPath, "a folder that can't be opened in time answers null");
  base::ThreadPool::RunAll();
  Expect(Controller().stops_into_file == 1, "the trace is still stopped once the folder opens");
  Controller().Finish();
  base::ThreadPool::RunAll();
  Expect(fake::files.empty() && end.size() == 1, "its late file is deleted without a second answer");
}

void AnEndedTraceIsAnsweredOnce() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  EndAndFinish(end, true);
  Advance(60000);
  base::ThreadPool::RunAll();
  Expect(end.size() == 1 && fake::files.size() == 1, "the limit leaves a saved trace alone");
}

void NoDownloadsFolderStillStops() {
  Fresh();
  Answers begin, end;
  Begin(begin);
  Controller().Confirm();
  fake::downloads.reset();
  End(end, true);
  base::ThreadPool::RunAll();
  Expect(end == kNoPath && Controller().stops == 1, "without a Downloads folder the trace stops and answers null");
}

}

int main() {
  BeginAnswersOnceTheEngineConfirms();
  ASecondBeginIsRefused();
  AStartTheEngineRefusesAnswersFalse();
  AStartThatDiesAnswersFalse();
  AStartThatNeverConfirmsIsStopped();
  EndWithoutATraceAnswersNull();
  EndDuringAPendingStartAnswersIt();
  KeepWritesToDownloads();
  DiscardDeletesTheFile();
  AStopTheEngineRefusesAnswersNull();
  AFileThatNeverArrivesAnswersNull();
  AFileThatArrivesLateIsDeleted();
  ASlowFolderCountsTowardsTheLimit();
  AnEndedTraceIsAnsweredOnce();
  NoDownloadsFolderStillStops();
  if (failures) {
    return 1;
  }
  std::printf("tracing scenarios passed\n");
  return 0;
}
