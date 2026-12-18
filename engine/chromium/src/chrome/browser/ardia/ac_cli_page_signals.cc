// Copyright 2026 Ardia. Apache-2.0.

#include "chrome/browser/ardia/ac_cli_page_signals.h"

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <initializer_list>
#include <limits>
#include <memory>
#include <optional>
#include <string>
#include <utility>

#include "base/functional/bind.h"
#include "base/location.h"
#include "base/strings/strcat.h"
#include "base/strings/string_number_conversions.h"
#include "base/strings/string_util.h"
#include "base/task/sequenced_task_runner.h"
#include "base/unguessable_token.h"
#include "chrome/browser/ardia/ac_cli_console_ring.h"
#include "chrome/browser/ardia/ac_cli_hit_probe.h"
#include "chrome/browser/ardia/ac_cli_network_ring.h"
#include "chrome/browser/ardia/ac_cli_page_delta.h"
#include "chrome/browser/ardia/ac_cli_page_script_id.h"
#include "chrome/browser/ardia/ac_cli_tab_ops.h"
#include "chrome/browser/devtools/devtools_availability_checker.h"
#include "chrome/browser/profiles/profile.h"
#include "content/public/browser/document_user_data.h"
#include "content/public/browser/page.h"
#include "content/public/browser/render_frame_host.h"
#include "content/public/browser/web_contents.h"
#include "content/public/browser/web_contents_observer.h"
#include "content/public/browser/web_contents_user_data.h"
#include "services/network/public/cpp/is_potentially_trustworthy.h"
#include "url/gurl.h"
#include "url/origin.h"

namespace ardia {
namespace {

using Outcome = base::expected<base::DictValue, std::string>;

constexpr std::string_view kConsoleDelta = "Ardia.consoleDelta";
constexpr std::string_view kNetworkDelta = "Ardia.networkDelta";
constexpr std::string_view kPageDelta = "Ardia.pageDelta";
constexpr std::string_view kFocusedFrameOrigin = "Ardia.focusedFrameOrigin";
constexpr std::string_view kHitTest = "Ardia.hitTest";
constexpr std::string_view kPageScriptId = "Ardia.pageScriptId";
constexpr std::string_view kSetLeanMode = "Ardia.setLeanMode";
constexpr double kMaxSeq = 9007199254740991.0;
constexpr size_t kMaxOriginParam = 2048;

struct SignalCounts {
  uint64_t console_reads = 0;
  uint64_t network_reads = 0;
  uint64_t page_delta_reads = 0;
  uint64_t focused_origins = 0;
  uint64_t origin_mismatches = 0;
};

SignalCounts& Counts() {
  static SignalCounts counts;
  return counts;
}

int Clamped(uint64_t count) {
  return count > static_cast<uint64_t>(std::numeric_limits<int>::max())
             ? std::numeric_limits<int>::max()
             : static_cast<int>(count);
}

uint64_t NextDocumentNavSeq() {
  static uint64_t next = 0;
  return ++next;
}

class TabNavSeqTracker
    : public content::WebContentsUserData<TabNavSeqTracker>,
      public content::WebContentsObserver {
 public:
  ~TabNavSeqTracker() override = default;

  static TabNavSeqTracker* GetOrCreate(content::WebContents* contents) {
    CreateForWebContents(contents);
    return FromWebContents(contents);
  }

  uint64_t seq() const { return seq_; }

  void PrimaryPageChanged(content::Page& page) override {
    seq_ = NextDocumentNavSeq();
  }

 private:
  friend class content::WebContentsUserData<TabNavSeqTracker>;
  explicit TabNavSeqTracker(content::WebContents* contents)
      : content::WebContentsUserData<TabNavSeqTracker>(*contents),
        content::WebContentsObserver(contents),
        seq_(NextDocumentNavSeq()) {}

  uint64_t seq_;
  WEB_CONTENTS_USER_DATA_KEY_DECL();
};

WEB_CONTENTS_USER_DATA_KEY_IMPL(TabNavSeqTracker);

class DocumentIdentity : public content::DocumentUserData<DocumentIdentity> {
 public:
  ~DocumentIdentity() override = default;

  const base::UnguessableToken& token() const { return token_; }
  uint64_t nav_seq() const { return nav_seq_; }
  std::optional<int32_t> page_script_id() const { return page_script_id_; }
  void set_page_script_id(int32_t script_id) { page_script_id_ = script_id; }
  void clear_page_script_id() { page_script_id_.reset(); }

 private:
  explicit DocumentIdentity(content::RenderFrameHost* frame)
      : content::DocumentUserData<DocumentIdentity>(frame),
        token_(base::UnguessableToken::Create()),
        nav_seq_(NextDocumentNavSeq()) {}
  friend class content::DocumentUserData<DocumentIdentity>;

  const base::UnguessableToken token_;
  const uint64_t nav_seq_;
  std::optional<int32_t> page_script_id_;
  DOCUMENT_USER_DATA_KEY_DECL();
};

DOCUMENT_USER_DATA_KEY_IMPL(DocumentIdentity);

bool FrameInspectable(content::RenderFrameHost* frame) {
  Profile* profile = Profile::FromBrowserContext(frame->GetBrowserContext());
  return !profile || IsInspectionAllowed(profile, frame);
}

void Answer(PageSignalReply reply, Outcome outcome) {
  base::SequencedTaskRunner::GetCurrentDefault()->PostTask(
      FROM_HERE, base::BindOnce(std::move(reply), std::move(outcome)));
}

std::optional<std::string> UnknownParam(
    const base::DictValue& params,
    std::initializer_list<std::string_view> known) {
  for (auto [key, value] : params) {
    if (std::find(known.begin(), known.end(), key) == known.end()) {
      std::string shown;
      base::TruncateUTF8ToByteSize(key, 64, &shown);
      return base::StrCat({"ardia: unknown parameter ", shown});
    }
  }
  return std::nullopt;
}

std::optional<double> WholeNumber(const base::Value* value, double max) {
  if (!value || !(value->is_int() || value->is_double())) {
    return std::nullopt;
  }
  const double number = value->GetDouble();
  if (!std::isfinite(number) || number < 0 || number > max ||
      number != std::floor(number)) {
    return std::nullopt;
  }
  return number;
}

std::optional<double> Coordinate(const base::Value* value) {
  if (!value || !(value->is_int() || value->is_double())) {
    return std::nullopt;
  }
  const double number = value->GetDouble();
  if (!std::isfinite(number) || std::abs(number) > kMaxHitCoordinate) {
    return std::nullopt;
  }
  return number;
}

Outcome ReadConsole(const base::DictValue& params,
                    content::WebContents* contents,
                    bool allow_file_pages) {
  if (std::optional<std::string> unknown =
          UnknownParam(params, {"after", "generation", "limit"})) {
    return base::unexpected(*unknown);
  }
  uint64_t after = 0;
  if (const base::Value* value = params.Find("after")) {
    std::optional<double> number = WholeNumber(value, kMaxSeq);
    if (!number) {
      return base::unexpected(
          "ardia: after must be a whole number from a previous next");
    }
    after = static_cast<uint64_t>(*number);
  }
  std::optional<double> generation;
  if (const base::Value* value = params.Find("generation")) {
    generation = WholeNumber(value, kMaxSeq);
    if (!generation) {
      return base::unexpected(
          "ardia: generation must be the generation of a previous reply");
    }
  }
  size_t limit = kConsoleDeltaMax;
  if (const base::Value* value = params.Find("limit")) {
    std::optional<double> number =
        WholeNumber(value, static_cast<double>(kConsoleDeltaMax));
    if (!number || *number < 1) {
      return base::unexpected(
          base::StrCat({"ardia: limit must be a whole number from 1 to ",
                        base::NumberToString(kConsoleDeltaMax)}));
    }
    limit = static_cast<size_t>(*number);
  }
  ++Counts().console_reads;
  return ConsoleDelta(contents, after, generation, limit, allow_file_pages);
}

Outcome ReadNetwork(const base::DictValue& params,
                    content::WebContents* contents,
                    bool allow_file_pages) {
  if (std::optional<std::string> unknown =
          UnknownParam(params, {"after", "generation", "limit"})) {
    return base::unexpected(*unknown);
  }
  uint64_t after = 0;
  if (const base::Value* value = params.Find("after")) {
    std::optional<double> number = WholeNumber(value, kMaxSeq);
    if (!number) {
      return base::unexpected(
          "ardia: after must be a whole number from a previous next");
    }
    after = static_cast<uint64_t>(*number);
  }
  std::optional<double> generation;
  if (const base::Value* value = params.Find("generation")) {
    generation = WholeNumber(value, kMaxSeq);
    if (!generation) {
      return base::unexpected(
          "ardia: generation must be the generation of a previous reply");
    }
  }
  size_t limit = kNetworkDeltaMax;
  if (const base::Value* value = params.Find("limit")) {
    std::optional<double> number =
        WholeNumber(value, static_cast<double>(kNetworkDeltaMax));
    if (!number || *number < 1) {
      return base::unexpected(
          base::StrCat({"ardia: limit must be a whole number from 1 to ",
                        base::NumberToString(kNetworkDeltaMax)}));
    }
    limit = static_cast<size_t>(*number);
  }
  ++Counts().network_reads;
  return NetworkDelta(contents, after, generation, limit, allow_file_pages);
}

constexpr size_t kMaxConcurrentPageDeltas = 4;

size_t& InFlightPageDeltas() {
  static size_t count = 0;
  return count;
}

struct PageDeltaSlot {
  bool held = true;
  ~PageDeltaSlot() { Release(); }
  void Release() {
    if (held) {
      held = false;
      if (InFlightPageDeltas() > 0) {
        --InFlightPageDeltas();
      }
    }
  }
};

base::ScopedClosureRunner StartPageDeltaSignal(const base::DictValue& params,
                                               content::WebContents* contents,
                                               bool allow_file_pages,
                                               PageSignalReply reply) {
  if (InFlightPageDeltas() >= kMaxConcurrentPageDeltas) {
    Answer(std::move(reply),
           base::unexpected("ardia: too many pageDelta reads running at once"));
    return base::ScopedClosureRunner();
  }
  if (std::optional<std::string> unknown = UnknownParam(
          params, {"sinceGen", "maxRefs", "maxTextBytes", "interactiveOnly",
                   "wholePage", "occlusion", "maxDeltaBytes"})) {
    Answer(std::move(reply), base::unexpected(*unknown));
    return base::ScopedClosureRunner();
  }
  TabOpArgs args;
  args.kind = TabOpKind::kPageDelta;
  args.allow_file_pages = allow_file_pages;
  if (const base::Value* value = params.Find("sinceGen")) {
    std::optional<double> number = WholeNumber(value, kMaxSeq);
    if (!number) {
      Answer(std::move(reply),
             base::unexpected(
                 "ardia: sinceGen must be a non-negative whole number"));
      return base::ScopedClosureRunner();
    }
    args.since_gen = static_cast<uint64_t>(*number);
  }
  if (const base::Value* value = params.Find("maxRefs")) {
    std::optional<double> number = WholeNumber(value, 2000.0);
    if (!number || *number < 1) {
      Answer(std::move(reply),
             base::unexpected("ardia: maxRefs must be 1 to 2000"));
      return base::ScopedClosureRunner();
    }
    args.max_refs = static_cast<size_t>(*number);
  }
  if (const base::Value* value = params.Find("maxTextBytes")) {
    std::optional<double> number = WholeNumber(value, 524288.0);
    if (!number || *number < 1024) {
      Answer(std::move(reply),
             base::unexpected("ardia: maxTextBytes must be 1024 to 524288"));
      return base::ScopedClosureRunner();
    }
    args.max_text = static_cast<size_t>(*number);
  }
  if (const base::Value* value = params.Find("maxDeltaBytes")) {
    std::optional<double> number =
        WholeNumber(value, static_cast<double>(kMaxPageDeltaBytes));
    if (!number || *number < 4096) {
      Answer(std::move(reply),
             base::unexpected("ardia: maxDeltaBytes must be 4096 to 262144"));
      return base::ScopedClosureRunner();
    }
    args.max_delta_bytes = static_cast<size_t>(*number);
  }
  if (const base::Value* value = params.Find("interactiveOnly")) {
    if (!value->is_bool()) {
      Answer(std::move(reply),
             base::unexpected("ardia: interactiveOnly must be true or false"));
      return base::ScopedClosureRunner();
    }
    args.interactive_only = value->GetBool();
  }
  if (const base::Value* value = params.Find("wholePage")) {
    if (!value->is_bool()) {
      Answer(std::move(reply),
             base::unexpected("ardia: wholePage must be true or false"));
      return base::ScopedClosureRunner();
    }
    args.whole_page = value->GetBool();
  }
  if (const base::Value* value = params.Find("occlusion")) {
    if (!value->is_bool()) {
      Answer(std::move(reply),
             base::unexpected("ardia: occlusion must be true or false"));
      return base::ScopedClosureRunner();
    }
    args.occlusion = value->GetBool();
  }
  ++Counts().page_delta_reads;
  ++InFlightPageDeltas();
  auto slot = std::make_shared<PageDeltaSlot>();
  base::ScopedClosureRunner cancel_op = StartTabOpCallback(
      contents, std::move(args),
      base::BindOnce(
          [](std::shared_ptr<PageDeltaSlot> slot, PageSignalReply reply,
             Outcome outcome) {
            slot->Release();
            Answer(std::move(reply), std::move(outcome));
          },
          slot, std::move(reply)));
  return base::ScopedClosureRunner(base::BindOnce(
      [](std::shared_ptr<PageDeltaSlot> slot,
         base::ScopedClosureRunner cancel_op) {
        cancel_op.RunAndReset();
        slot->Release();
      },
      slot, std::move(cancel_op)));
}

Outcome ReadFocusedFrameOrigin(const base::DictValue& params,
                               content::WebContents* contents) {
  if (std::optional<std::string> unknown =
          UnknownParam(params, {"expectedOrigin"})) {
    return base::unexpected(*unknown);
  }
  std::optional<url::Origin> expected;
  if (const base::Value* value = params.Find("expectedOrigin")) {
    constexpr char kBadOrigin[] =
        "ardia: expectedOrigin must be an http or https origin such as "
        "https://example.com";
    if (!value->is_string() || value->GetString().empty() ||
        value->GetString().size() > kMaxOriginParam) {
      return base::unexpected(kBadOrigin);
    }
    const GURL url(value->GetString());
    const url::Origin origin = url::Origin::Create(url);
    if (!url.is_valid() || !url.SchemeIsHTTPOrHTTPS() || origin.opaque() ||
        origin.Serialize() != value->GetString()) {
      return base::unexpected(kBadOrigin);
    }
    expected = origin;
  }
  ++Counts().focused_origins;
  base::DictValue out;
  content::RenderFrameHost* frame = contents->GetFocusedFrame();
  if (!frame || !frame->IsRenderFrameLive()) {
    out.Set("focused", false);
    if (expected) {
      ++Counts().origin_mismatches;
      out.Set("matches", false);
    }
    return out;
  }
  if (!FrameInspectable(frame)) {
    return base::unexpected("ardia: DevTools can't inspect the focused frame");
  }
  const url::Origin& origin = frame->GetLastCommittedOrigin();
  out.Set("focused", true);
  out.Set("documentId", DocumentIdentity::GetOrCreateForCurrentDocument(frame)
                            ->token()
                            .ToString());
  out.Set("origin", origin.Serialize());
  out.Set("opaque", origin.opaque());
  out.Set("secure", network::IsOriginPotentiallyTrustworthy(origin));
  out.Set("frameId", frame->GetDevToolsFrameToken().ToString());
  out.Set("mainFrame", frame->IsInPrimaryMainFrame());
  if (origin.opaque()) {
    out.Set("precursorOrigin",
            origin.GetTupleOrPrecursorTupleIfOpaque().Serialize());
  }
  if (expected) {
    const bool matches = !origin.opaque() && origin.IsSameOriginWith(*expected);
    if (!matches) {
      ++Counts().origin_mismatches;
    }
    out.Set("matches", matches);
  }
  return out;
}

Outcome ReadPageScriptId(const base::DictValue& params,
                         content::WebContents* contents) {
  if (std::optional<std::string> unknown =
          UnknownParam(params, {"documentId"})) {
    return base::unexpected(*unknown);
  }
  const base::Value* raw_expected = params.Find("documentId");
  if (raw_expected && !raw_expected->is_string()) {
    return base::unexpected("ardia: documentId must be a string");
  }
  const std::string* expected = params.FindString("documentId");
  content::RenderFrameHost* frame = contents->GetPrimaryMainFrame();
  if (!frame || !frame->IsRenderFrameLive()) {
    return PageScriptIdReply(std::nullopt, std::nullopt, expected);
  }
  if (!FrameInspectable(frame)) {
    return base::unexpected("ardia: DevTools can't inspect the main frame");
  }
  DocumentIdentity* doc = DocumentIdentity::GetOrCreateForCurrentDocument(frame);
  return PageScriptIdReply(doc->token().ToString(), doc->page_script_id(),
                           expected);
}

}

void SetDocumentPageScriptId(content::RenderFrameHost* frame,
                             int32_t script_id) {
  if (!frame) {
    return;
  }
  if (script_id <= 0) {
    if (DocumentIdentity* doc = DocumentIdentity::GetForCurrentDocument(frame)) {
      doc->clear_page_script_id();
    }
    return;
  }
  DocumentIdentity::GetOrCreateForCurrentDocument(frame)->set_page_script_id(
      script_id);
}

std::optional<int32_t> GetDocumentPageScriptId(content::RenderFrameHost* frame) {
  if (!frame) {
    return std::nullopt;
  }
  DocumentIdentity* doc = DocumentIdentity::GetForCurrentDocument(frame);
  return doc ? doc->page_script_id() : std::nullopt;
}

uint64_t GetDocumentNavSeq(content::RenderFrameHost* frame) {
  if (!frame) {
    return 0;
  }
  if (frame->IsInPrimaryMainFrame()) {
    if (content::WebContents* contents =
            content::WebContents::FromRenderFrameHost(frame)) {
      return TabNavSeqTracker::GetOrCreate(contents)->seq();
    }
  }
  return DocumentIdentity::GetOrCreateForCurrentDocument(frame)->nav_seq();
}

bool IsPageSignalMethod(std::string_view method) {
  return method == kConsoleDelta || method == kNetworkDelta ||
         method == kFocusedFrameOrigin || method == kHitTest ||
         method == kPageScriptId || method == kSetLeanMode ||
         method == kPageDelta;
}

base::ScopedClosureRunner RunPageSignal(std::string_view method,
                                        const base::DictValue& params,
                                        content::WebContents* contents,
                                        PageSignalReply reply,
                                        bool allow_file_pages) {
  if (!contents || contents->IsBeingDestroyed()) {
    Answer(std::move(reply),
           base::unexpected("ardia: that target isn't a tab"));
    return base::ScopedClosureRunner();
  }
  if (!ContentsInspectable(contents)) {
    Answer(std::move(reply),
           base::unexpected("ardia: DevTools can't inspect this tab"));
    return base::ScopedClosureRunner();
  }
  if (method == kConsoleDelta) {
    Answer(std::move(reply), ReadConsole(params, contents, allow_file_pages));
    return base::ScopedClosureRunner();
  }
  if (method == kNetworkDelta) {
    Answer(std::move(reply), ReadNetwork(params, contents, allow_file_pages));
    return base::ScopedClosureRunner();
  }
  if (method == kPageDelta) {
    return StartPageDeltaSignal(params, contents, allow_file_pages,
                                std::move(reply));
  }
  if (method == kFocusedFrameOrigin) {
    Answer(std::move(reply), ReadFocusedFrameOrigin(params, contents));
    return base::ScopedClosureRunner();
  }
  if (method == kPageScriptId) {
    Answer(std::move(reply), ReadPageScriptId(params, contents));
    return base::ScopedClosureRunner();
  }
  if (method != kHitTest) {
    Answer(std::move(reply), base::unexpected("ardia: unknown Ardia method"));
    return base::ScopedClosureRunner();
  }
  if (std::optional<std::string> unknown =
          UnknownParam(params, {"x", "y", "backendNodeId"})) {
    Answer(std::move(reply), base::unexpected(*unknown));
    return base::ScopedClosureRunner();
  }
  std::optional<double> x = Coordinate(params.Find("x"));
  std::optional<double> y = Coordinate(params.Find("y"));
  if (!x || !y) {
    Answer(std::move(reply),
           base::unexpected("ardia: x and y must be numbers in CSS pixels "
                            "from the viewport's top left"));
    return base::ScopedClosureRunner();
  }
  std::optional<int> target;
  if (const base::Value* value = params.Find("backendNodeId")) {
    if (!value->is_int() || value->GetInt() <= 0) {
      Answer(
          std::move(reply),
          base::unexpected("ardia: backendNodeId must be a positive integer"));
      return base::ScopedClosureRunner();
    }
    target = value->GetInt();
  }
  return StartHitProbe(contents, *x, *y, target, std::move(reply));
}

base::DictValue PageSignalTotals() {
  const SignalCounts& counts = Counts();
  base::DictValue totals = HitProbeTotals();
  totals.Set("consoleReads", Clamped(counts.console_reads));
  totals.Set("networkReads", Clamped(counts.network_reads));
  totals.Set("pageDeltaReads", Clamped(counts.page_delta_reads));
  totals.Set("focusedOrigins", Clamped(counts.focused_origins));
  totals.Set("originMismatches", Clamped(counts.origin_mismatches));
  return totals;
}

}
