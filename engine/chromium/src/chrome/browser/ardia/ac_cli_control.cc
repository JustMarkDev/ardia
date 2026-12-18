// Copyright 2026 Ardia. Apache-2.0.

#include <algorithm>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "ardia/core/ac_content_hooks.h"
#include "ardia/core/ac_launch_switches.h"
#include "base/base64url.h"
#include "base/command_line.h"
#include "base/containers/span.h"
#include "base/files/file_path.h"
#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/json/json_writer.h"
#include "base/no_destructor.h"
#include "base/process/process_handle.h"
#include "base/rand_util.h"
#include "base/task/sequenced_task_runner.h"
#include "base/task/single_thread_task_runner.h"
#include "base/task/thread_pool.h"
#include "base/time/time.h"
#include "base/timer/timer.h"
#include "ardia/core/ac_windowless_page.h"
#include "chrome/browser/ardia/ac_cli_console_ring.h"
#include "chrome/browser/ardia/ac_cli_control_file.h"
#include "chrome/browser/ardia/ac_cli_devtools_sessions.h"
#include "chrome/browser/ardia/ac_cli_network_ring.h"
#include "chrome/browser/ardia/ac_cli_ops.h"
#include "chrome/browser/ardia/ac_cli_page_signals.h"
#include "chrome/browser/ardia/ac_cli_token_grants.h"
#include "chrome/browser/ardia/ac_cli_token_policy.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "chrome/browser/browser_process.h"
#include "chrome/browser/lifetime/termination_notification.h"
#include "chrome/common/pref_names.h"
#include "components/prefs/pref_change_registrar.h"
#include "components/prefs/pref_service.h"
#include "content/public/browser/browser_thread.h"
#include "content/public/browser/devtools_agent_host.h"
#include "content/public/browser/devtools_socket_factory.h"
#include "content/public/browser/web_contents.h"
#include "content/public/common/content_switches.h"
#include "crypto/secure_util.h"

namespace ardia {
namespace {

constexpr char kTopic[] = "cliControl";
constexpr base::TimeDelta kStartDeadline = base::Seconds(5);
constexpr char kPolicyError[] =
    "Remote debugging is turned off by your administrator.";

bool ServerStartedBySwitch() {
  return base::CommandLine::ForCurrentProcess()->HasSwitch(
      ::switches::kRemoteDebuggingPort);
}

class ControlServer {
 public:
  enum class State { kStopped, kStarting, kPublishing, kRunning, kStopping };

  static ControlServer& Get() {
    static base::NoDestructor<ControlServer> server;
    return *server;
  }

  ControlServer() {
    g_ardia_devtools_token_factory = &IsOurFactory;
    g_ardia_devtools_token_accepts = &Accepts;
    g_ardia_devtools_token_server = &ServerChanged;
    g_ardia_devtools_active_target = &ActiveTarget;
    g_ardia_devtools_token_client = &TokenClientFor;
    g_ardia_devtools_may_attach = &TokenClientMayAttach;
    terminating_ = browser_shutdown::AddAppTerminatingCallback(
        base::BindOnce(&ControlServer::Quit, base::Unretained(this)));
    if (PrefService* local_state = LocalState()) {
      policy_.Init(local_state);
      policy_.Add(prefs::kDevToolsRemoteDebuggingAllowed,
                  base::BindRepeating(&ControlServer::PolicyChanged,
                                      base::Unretained(this)));
    }
    if (!ServerStartedBySwitch()) {
      FileRunner()->PostTask(
          FROM_HERE, base::BindOnce(&DeleteStaleControlFile, file_path_));
    }
  }

  void Enable(Reply reply) {
    if (ServerStartedBySwitch() || quitting_) {
      return reply.Send(Status());
    }
    if (!Allowed()) {
      error_ = kPolicyError;
      return reply.Send(Status());
    }
    if (state_ == State::kRunning) {
      return reply.Send(Status());
    }
    pending_.push_back(std::move(reply));
    if (Active()) {
      return;
    }
    if (PrefService* local_state = LocalState()) {
      local_state->ClearPref(prefs::kDevToolsRemoteDebuggingEnabled);
    }
    ++generation_;
    SetLiveGeneration(generation_);
    error_.clear();
    std::vector<uint8_t> secret = base::RandBytesAsVector(32);
    token_.clear();
    base::Base64UrlEncode(secret, base::Base64UrlEncodePolicy::OMIT_PADDING,
                          &token_);
    auto factory = MakeLoopbackSocketFactory();
    factory_ = factory.get();
    state_ = State::kStarting;
    deadline_.Start(FROM_HERE, kStartDeadline,
                    base::BindOnce(&ControlServer::StartTimedOut,
                                   base::Unretained(this), generation_));
    content::DevToolsAgentHost::StartRemoteDebuggingServer(
        std::move(factory), base::FilePath(), base::FilePath(),
        content::DevToolsAgentHost::RemoteDebuggingServerMode::kDefault);
    Announce();
  }

  void Disable() {
    if (ServerStartedBySwitch()) {
      return;
    }
    if (state_ != State::kStopped) {
      error_.clear();
    }
    Stop();
  }

  base::DictValue Status() const {
    base::DictValue status;
    status.Set("dragsEnded",
               base::DictValue()
                   .Set("ownerGone", g_ardia_drags_ended[kArdiaDragEndOwnerGone])
                   .Set("debuggerUnowned",
                        g_ardia_drags_ended[kArdiaDragEndDebuggerUnowned])
                   .Set("nativeRefused",
                        g_ardia_drags_ended[kArdiaDragEndNativeRefused])
                   .Set("sourceGone",
                        g_ardia_drags_ended[kArdiaDragEndSourceGone]));
    const ardiacore::WindowlessPageTotals windowless =
        ardiacore::WindowlessPagesSoFar();
    status.Set("windowlessPages", base::DictValue()
                                      .Set("given", windowless.given)
                                      .Set("missed", windowless.missed));
    status.Set("tokenCommands", TokenCommandTotals());
    status.Set("pageSignals", PageSignalTotals());
    status.Set("consoleRing", ConsoleRingTotals());
    status.Set("networkRing", NetworkRingTotals());
    status.Set("engineCli", EngineCliTotals());
    if (ardiacore::TestFlag("nativeDragRefused")) {
      status.Set("nativeDragsRefused", true);
    }
    if (ServerStartedBySwitch()) {
      status.Set("state", "external");
      return status;
    }
    switch (state_) {
      case State::kStopped:
      case State::kStopping:
        status.Set("state", "off");
        break;
      case State::kStarting:
      case State::kPublishing:
        status.Set("state", "starting");
        break;
      case State::kRunning:
        status.Set("state", "on");
        status.Set("port", port_);
        break;
    }
    status.Set("connections", static_cast<int>(connections_));
    status.Set("generation", static_cast<int>(generation_));
    status.Set("file", PathToUTF8(file_path_));
    if (!error_.empty()) {
      status.Set("reason", error_);
    }
    return status;
  }

 private:
  static PrefService* LocalState() {
    return g_browser_process ? g_browser_process->local_state() : nullptr;
  }

  static bool Allowed() {
    PrefService* local_state = LocalState();
    return local_state &&
           local_state->GetBoolean(prefs::kDevToolsRemoteDebuggingAllowed);
  }

  bool Active() const {
    return state_ == State::kStarting || state_ == State::kPublishing ||
           state_ == State::kRunning;
  }

  static bool IsOurFactory(const content::DevToolsSocketFactory* factory) {
    ControlServer& self = Get();
    return factory && factory == self.factory_ &&
           self.state_ == State::kStarting;
  }

  static std::unique_ptr<ArdiaDevToolsTokenClient> TokenClientFor(
      const content::DevToolsSocketFactory* factory,
      std::string_view token,
      content::DevToolsAgentHostClient* client,
      content::DevToolsAgentHost* host,
      base::RepeatingClosure close) {
    ControlServer& self = Get();
    std::optional<TokenGrants::Match> match = self.MatchFor(factory, token);
    if (!match) {
      return nullptr;
    }
    base::RepeatingCallback<bool()> still_live;
    if (!match->grant.empty()) {
      still_live = base::BindRepeating(&ControlServer::GrantInstanceLive,
                                       base::Unretained(&self), match->grant,
                                       match->generation);
    }
    return CreateTokenClient(client, host, std::move(match->grant),
                             std::move(still_live), std::move(close));
  }

  static bool Accepts(const content::DevToolsSocketFactory* factory,
                      std::string_view token) {
    return Get().MatchFor(factory, token).has_value();
  }

  bool GrantInstanceLive(const std::string& grant, uint64_t generation) const {
    return state_ == State::kRunning &&
           grants_.LiveInstance(grant, generation, Now());
  }

  std::optional<TokenGrants::Match> MatchFor(
      const content::DevToolsSocketFactory* factory,
      std::string_view token) const {
    if (!factory || factory != factory_ || state_ != State::kRunning ||
        token.empty()) {
      return std::nullopt;
    }
    if (!token_.empty() && token.size() == token_.size() &&
        crypto::SecureMemEqual(base::as_byte_span(token),
                               base::as_byte_span(token_))) {
      return TokenGrants::Match{std::string(), 0};
    }
    return grants_.MatchFor(token, Now());
  }

  static double Now() {
    return base::Time::Now().InSecondsFSinceUnixEpoch();
  }

  static std::string FreshToken() {
    std::vector<uint8_t> secret = base::RandBytesAsVector(32);
    std::string token;
    base::Base64UrlEncode(secret, base::Base64UrlEncodePolicy::OMIT_PADDING,
                          &token);
    return token;
  }

  void ArmGrantExpiry() {
    grant_expiry_.Stop();
    std::optional<double> next = grants_.NextDeadline();
    if (!next) {
      return;
    }
    const base::TimeDelta wait =
        std::max(base::Seconds(*next - Now()), base::TimeDelta());
    grant_expiry_.Start(FROM_HERE, wait + base::Milliseconds(1),
                        base::BindOnce(&ControlServer::ExpireGrants,
                                       base::Unretained(this)));
  }

  void ExpireGrants() {
    for (const std::string& grant : grants_.TakeExpired(Now())) {
      CloseTokenClientsOf(grant);
    }
    ArmGrantExpiry();
  }

  void DropGrants() {
    grant_expiry_.Stop();
    grants_.Clear();
  }

 public:
  void Endpoint(const base::DictValue& args, Reply reply) {
    if (ServerStartedBySwitch() || state_ != State::kRunning || !port_) {
      return reply.Send(base::DictValue().Set("state", "off"));
    }
    std::string token = token_;
    std::string issued_grant;
    const base::Value* grant_value = args.Find("grant");
    const base::Value* until_value = args.Find("until");
    const base::Value* update_only_value = args.Find("updateOnly");
    if (!grant_value && (until_value || update_only_value)) {
      return reply.Error("until needs grant");
    }
    if (update_only_value && !update_only_value->is_bool()) {
      return reply.Error("bad updateOnly");
    }
    const bool update_only =
        update_only_value && update_only_value->GetBool();
    if (grant_value) {
      const std::string* grant = grant_value->GetIfString();
      std::optional<double> until;
      if (until_value && !until_value->is_none()) {
        if (!until_value->is_double() && !until_value->is_int()) {
          return reply.Error("bad until");
        }
        until = until_value->GetDouble();
      }
      if (!grant || !TokenGrants::ValidGrantId(*grant)) {
        return reply.Error("bad grant");
      }
      if (update_only) {
        const bool updated = grants_.UpdateDeadline(*grant, until, Now());
        ArmGrantExpiry();
        return reply.SendSecret(base::DictValue().Set("updated", updated));
      }
      std::optional<TokenGrants::Issued> issued =
          grants_.IssueInstance(*grant, until, Now(), FreshToken());
      if (!issued) {
        return reply.Error("no grant");
      }
      if (issued->replaced_expired) {
        CloseTokenClientsOf(*grant);
      }
      token = std::move(issued->token);
      issued_grant = *grant;
      ArmGrantExpiry();
    }
    if (token.empty()) {
      return reply.Send(base::DictValue().Set("state", "off"));
    }
    base::DictValue answer;
    answer.Set("state", "on");
    answer.Set("port", port_);
    answer.Set("generation", static_cast<int>(generation_));
    answer.Set("token", std::move(token));
    if (!issued_grant.empty()) {
      answer.Set("grant", std::move(issued_grant));
    }
    reply.SendSecret(std::move(answer));
  }

  base::DictValue RevokeGrant(std::string_view grant) {
    const bool revoked = grants_.Revoke(grant);
    ArmGrantExpiry();
    const int closed = CloseTokenClientsOf(grant);
    return base::DictValue().Set("revoked", revoked).Set("closed", closed);
  }

 private:

 public:
  void SetActiveTab(std::optional<int> tab_id) {
    active_.reset();
    if (!tab_id) {
      return;
    }
    if (content::WebContents* contents = TabWithId(*tab_id)) {
      active_ = contents->GetWeakPtr();
    }
  }

  static bool ActiveTarget(const content::DevToolsSocketFactory* factory,
                           std::string_view token,
                           std::string* target_id) {
    if (!Accepts(factory, token)) {
      return false;
    }
    target_id->clear();
    content::WebContents* contents = Get().active_.get();
    if (contents && !TokenContentsRefused(contents)) {
      *target_id =
          content::DevToolsAgentHost::GetOrCreateFor(contents)->GetId();
    }
    return true;
  }

 private:
  static void ServerChanged(const content::DevToolsSocketFactory* factory,
                            std::string_view browser_path,
                            int port,
                            size_t connections) {
    Get().OnServerChanged(factory, browser_path, port, connections);
  }

  void OnServerChanged(const content::DevToolsSocketFactory* factory,
                       std::string_view browser_path,
                       int port,
                       size_t connections) {
    if (!factory || factory != factory_ || !Active()) {
      return;
    }
    if (port <= 0) {
      const bool failed_to_start = state_ == State::kStarting;
      error_ = failed_to_start ? "Couldn't listen on 127.0.0.1."
                               : "The control server stopped.";
      Reset();
      if (failed_to_start) {
        base::SingleThreadTaskRunner::GetCurrentDefault()->PostTask(
            FROM_HERE, base::BindOnce(&ControlServer::ClearFailedServer,
                                      base::Unretained(this), generation_));
      }
      Settle();
      return;
    }
    if (state_ == State::kStarting) {
      state_ = State::kPublishing;
      port_ = port;
      connections_ = 0;
      base::DictValue file;
      file.Set("port", port);
      file.Set("browser", std::string(browser_path));
      file.Set("token", token_);
      file.Set("pid", static_cast<int>(base::GetCurrentProcId()));
      file.Set("generation", static_cast<int>(generation_));
      FileRunner()->PostTaskAndReplyWithResult(
          FROM_HERE,
          base::BindOnce(&WriteControlFile, file_path_,
                         base::WriteJson(file).value_or("{}"), generation_),
          base::BindOnce(&ControlServer::Published, base::Unretained(this),
                         generation_));
      return;
    }
    if (state_ == State::kRunning && connections_ != connections) {
      connections_ = connections;
      Announce();
    }
  }

  void Published(uint64_t generation, const std::string& error) {
    if (generation != generation_ || state_ != State::kPublishing) {
      return;
    }
    if (!error.empty()) {
      error_ = error;
      Stop();
      return;
    }
    deadline_.Stop();
    state_ = State::kRunning;
    Settle();
  }

  void Stop() {
    DropGrants();
    if (Active()) {
      state_ = State::kStopping;
      token_.clear();
      factory_ = nullptr;
      SetLiveGeneration(0);
      content::DevToolsAgentHost::StopRemoteDebuggingServer();
    }
    Reset();
    Settle();
  }

  void Reset() {
    deadline_.Stop();
    DropGrants();
    state_ = State::kStopped;
    token_.clear();
    factory_ = nullptr;
    SetLiveGeneration(0);
    port_ = 0;
    connections_ = 0;
    FileRunner()->PostTask(FROM_HERE,
                           base::BindOnce(&DeleteControlFile, file_path_));
  }

  void Announce() {
    if (!quitting_) {
      Emit(kTopic, nullptr, Status());
    }
  }

  void Settle() {
    base::DictValue status = Status();
    std::vector<Reply> pending = std::move(pending_);
    pending_.clear();
    for (Reply& reply : pending) {
      reply.Send(status.Clone());
    }
    Announce();
  }

  void StartTimedOut(uint64_t generation) {
    if (generation != generation_ ||
        (state_ != State::kStarting && state_ != State::kPublishing)) {
      return;
    }
    error_ = "The control server didn't start.";
    Stop();
  }

  void ClearFailedServer(uint64_t generation) {
    if (generation == generation_ && state_ == State::kStopped) {
      content::DevToolsAgentHost::StopRemoteDebuggingServer();
    }
  }

  void PolicyChanged() {
    if (!Allowed()) {
      CancelAllCliOps();
    }
    if (!Allowed() && Active()) {
      error_ = kPolicyError;
      Stop();
    }
  }

  void Quit() {
    quitting_ = true;
    policy_.RemoveAll();
    if (!ServerStartedBySwitch()) {
      Stop();
    }
  }

  scoped_refptr<base::SequencedTaskRunner> FileRunner() {
    if (!file_runner_) {
      file_runner_ = base::ThreadPool::CreateSequencedTaskRunner(
          {base::MayBlock(), base::TaskPriority::USER_BLOCKING,
           base::TaskShutdownBehavior::BLOCK_SHUTDOWN});
    }
    return file_runner_;
  }

  State state_ = State::kStopped;
  uint64_t generation_ = 0;
  std::string token_;
  raw_ptr<const content::DevToolsSocketFactory> factory_ = nullptr;
  int port_ = 0;
  size_t connections_ = 0;
  std::string error_;
  bool quitting_ = false;
  const base::FilePath file_path_ = ControlFilePath();
  std::vector<Reply> pending_;
  base::OneShotTimer deadline_;
  TokenGrants grants_;
  base::OneShotTimer grant_expiry_;
  base::WeakPtr<content::WebContents> active_;
  PrefChangeRegistrar policy_;
  base::CallbackListSubscription terminating_;
  scoped_refptr<base::SequencedTaskRunner> file_runner_;
};

}
}

AC_ARGS_CALL(ac_cli_control) {
  ardia::Reply out = call.TakeReply();
  const base::DictValue& args = call.args();
  ardia::ControlServer& server = ardia::ControlServer::Get();
  if (const base::Value* active = args.Find("active")) {
    server.SetActiveTab(active->is_int() && active->GetInt() >= 0
                            ? std::optional<int>(active->GetInt())
                            : std::nullopt);
  }
  std::optional<bool> on = args.FindBool("on");
  if (on.value_or(false)) {
    return server.Enable(std::move(out));
  }
  if (on.has_value()) {
    server.Disable();
    ardia::CancelAllCliOps();
  }
  out.Send(server.Status());
}

AC_ARGS_CALL(ac_cli_devtools_endpoint) {
  ardia::ControlServer::Get().Endpoint(call.args(), call.TakeReply());
}

AC_ARGS_CALL(ac_cli_token_revoke) {
  ardia::Reply out = call.TakeReply();
  const std::string grant = call.String("grant");
  if (!ardia::TokenGrants::ValidGrantId(grant)) {
    return out.Error("bad grant");
  }
  out.Send(ardia::ControlServer::Get().RevokeGrant(grant));
}
