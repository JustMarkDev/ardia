// Copyright 2026 Ardia. Apache-2.0.

#include <memory>
#include <utility>

#include "base/files/file_path.h"
#include "base/files/file_util.h"
#include "base/functional/bind.h"
#include "base/location.h"
#include "base/no_destructor.h"
#include "base/path_service.h"
#include "base/strings/stringprintf.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/trace_event/trace_config.h"
#include "base/values.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/common/chrome_paths.h"
#include "content/public/browser/tracing_controller.h"

namespace {

constexpr int kStartChecks = 100;
constexpr base::TimeDelta kStartCheckStep = base::Milliseconds(100);
constexpr base::TimeDelta kEndLimit = base::Seconds(60);

struct Trace {
  explicit Trace(ardia::Reply reply) : begin_reply(std::move(reply)) {}

  ardia::Reply begin_reply;
  bool answered = false;
  bool abandoned = false;
};

struct Ending {
  explicit Ending(ardia::Reply reply) : end_reply(std::move(reply)) {}

  ardia::Reply end_reply;
  bool answered = false;
};

std::shared_ptr<Trace>& CurrentTrace() {
  static base::NoDestructor<std::shared_ptr<Trace>> trace;
  return *trace;
}

content::TracingController& Controller() {
  return *content::TracingController::GetInstance();
}

void SendStarted(ardia::Reply reply, bool started) {
  reply.Send(base::DictValue().Set("started", started));
}

void SendPath(ardia::Reply reply, base::FilePath path) {
  reply.Send(base::DictValue().Set(
      "path",
      path.empty() ? base::Value() : base::Value(ardia::PathToUTF8(path))));
}

void AnswerBegin(Trace& trace, bool started) {
  if (trace.answered) {
    return;
  }
  trace.answered = true;
  if (!started) {
    CurrentTrace() = nullptr;
  }
  SendStarted(std::move(trace.begin_reply), started);
}

void OnStarted(std::shared_ptr<Trace> trace) {
  if (trace->abandoned) {
    Controller().StopTracing(nullptr);
    return;
  }
  AnswerBegin(*trace, true);
}

void WatchStart(std::shared_ptr<Trace> trace, int checks_left) {
  if (trace->answered) {
    return;
  }
  if (!Controller().IsTracing()) {
    AnswerBegin(*trace, false);
    return;
  }
  if (checks_left == 0) {
    trace->abandoned = true;
    AnswerBegin(*trace, false);
    Controller().StopTracing(nullptr);
    return;
  }
  base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&WatchStart, std::move(trace), checks_left - 1),
      kStartCheckStep);
}

base::FilePath NewTraceFile(bool keep, base::Time now) {
  base::FilePath folder;
  if (!(keep ? base::PathService::Get(chrome::DIR_DEFAULT_DOWNLOADS, &folder)
             : base::GetTempDir(&folder))) {
    return base::FilePath();
  }
  base::CreateDirectory(folder);
  base::Time::Exploded at;
  now.LocalExplode(&at);
  return folder.AppendASCII(base::StringPrintf(
      "Ardia Trace %04d-%02d-%02d at %02d.%02d.%02d.%03d.json", at.year,
      at.month, at.day_of_month, at.hour, at.minute, at.second,
      at.millisecond));
}

void AnswerEnd(std::shared_ptr<Ending> ending, base::FilePath path) {
  if (ending->answered) {
    return;
  }
  ending->answered = true;
  SendPath(std::move(ending->end_reply), path);
}

void FinishFile(std::shared_ptr<Ending> ending,
                bool keep,
                base::FilePath path) {
  if (keep && !ending->answered) {
    AnswerEnd(std::move(ending), path);
    return;
  }
  base::ThreadPool::PostTaskAndReply(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(base::IgnoreResult(&base::DeleteFile), path),
      base::BindOnce(&AnswerEnd, std::move(ending), base::FilePath()));
}

void StopIntoFile(std::shared_ptr<Ending> ending,
                  bool keep,
                  base::FilePath path) {
  if (path.empty()) {
    Controller().StopTracing(nullptr);
    AnswerEnd(std::move(ending), path);
    return;
  }
  if (!Controller().StopTracing(content::TracingController::CreateFileEndpoint(
          path, base::BindOnce(&FinishFile, ending, keep, path)))) {
    AnswerEnd(std::move(ending), base::FilePath());
  }
}

}

AC_ARGS_CALL(ac_tracing_begin) {
  if (CurrentTrace()) {
    SendStarted(call.TakeReply(), false);
    return;
  }
  auto trace = std::make_shared<Trace>(call.TakeReply());
  CurrentTrace() = trace;
  if (!Controller().StartTracing(base::trace_event::TraceConfig(),
                                 base::BindOnce(&OnStarted, trace))) {
    AnswerBegin(*trace, false);
    return;
  }
  WatchStart(std::move(trace), kStartChecks);
}

AC_ARGS_CALL(ac_tracing_end) {
  std::shared_ptr<Trace> trace = std::exchange(CurrentTrace(), nullptr);
  if (!trace) {
    SendPath(call.TakeReply(), base::FilePath());
    return;
  }
  AnswerBegin(*trace, false);
  const bool keep = call.Bool("keep");
  auto ending = std::make_shared<Ending>(call.TakeReply());
  base::SequencedTaskRunner::GetCurrentDefault()->PostDelayedTask(
      FROM_HERE, base::BindOnce(&AnswerEnd, ending, base::FilePath()),
      kEndLimit);
  base::ThreadPool::PostTaskAndReplyWithResult(
      FROM_HERE, {base::MayBlock(), base::TaskPriority::USER_VISIBLE},
      base::BindOnce(&NewTraceFile, keep, base::Time::Now()),
      base::BindOnce(&StopIntoFile, std::move(ending), keep));
}
