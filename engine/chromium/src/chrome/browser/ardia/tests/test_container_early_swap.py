import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest


ROOT = pathlib.Path(__file__).resolve().parent.parent
PATCH = ROOT.parents[4] / "patches/chromium-ardia-container-partitions.patch"
TARGET = "content/browser/renderer_host/render_frame_host_impl.cc"

CHROMIUM_159 = r"""
namespace content {

void RenderFrameHostImpl::SetOriginDependentStateOfNewFrame(
    RenderFrameHostImpl* creator_frame) {
  if (creator_frame) {
    RuntimeFeatureStateDocumentData* rfs_document_data_from_creator =
        RuntimeFeatureStateDocumentData::GetForCurrentDocument(creator_frame);
    CHECK(rfs_document_data_from_creator);
    RuntimeFeatureStateDocumentData::CreateForCurrentDocument(
        this,
        rfs_document_data_from_creator->runtime_feature_state_read_context());
  } else {
    RuntimeFeatureStateDocumentData::CreateForCurrentDocument(
        this, blink::RuntimeFeatureStateContext());
  }
}

void RenderFrameHostImpl::TakeNewDocumentPropertiesFromNavigation(
    const blink::RuntimeFeatureStateContext& navigation_context) {
  if (RuntimeFeatureStateDocumentData::GetForCurrentDocument(this)) {
    RuntimeFeatureStateDocumentData::DeleteForCurrentDocument(this);
  }
  RuntimeFeatureStateDocumentData::CreateForCurrentDocument(
      this, navigation_context);
}

void RenderFrameHostImpl::SetPolicyContainerForEarlyCommitAfterCrash(
    scoped_refptr<PolicyContainerHost> policy_container_host) {
  DCHECK_EQ(lifecycle_state(), LifecycleStateImpl::kSpeculative);
  DCHECK(!policy_container_host_);
  SetPolicyContainerHost(std::move(policy_container_host),
                         current_initiator_state_token_,
                         /*bypass_lifecycle_checks=*/true);
}

void RenderFrameHostImpl::OnDidRunInsecureContent(
    int) {}

}
"""

HARNESS = r"""
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <utility>

#define CHECK(condition)                                      \
  do {                                                        \
    if (!(condition)) {                                       \
      std::fprintf(stderr, "Check failed: %s\n", #condition); \
      std::abort();                                           \
    }                                                         \
  } while (0)
#define DCHECK(condition) CHECK(condition)
#define DCHECK_EQ(a, b) CHECK((a) == (b))

template <typename T>
using scoped_refptr = std::shared_ptr<T>;

namespace blink {
struct RuntimeFeatureStateReadContext {
  int document = 0;
};
struct RuntimeFeatureStateContext : RuntimeFeatureStateReadContext {};
}

namespace content {

class RenderFrameHostImpl;

class RuntimeFeatureStateDocumentData {
 public:
  static RuntimeFeatureStateDocumentData* GetForCurrentDocument(
      RenderFrameHostImpl* rfh);
  static void CreateForCurrentDocument(
      RenderFrameHostImpl* rfh,
      const blink::RuntimeFeatureStateReadContext& context);
  static void DeleteForCurrentDocument(RenderFrameHostImpl* rfh);
  const blink::RuntimeFeatureStateReadContext&
  runtime_feature_state_read_context() const {
    return context_;
  }

 private:
  explicit RuntimeFeatureStateDocumentData(
      const blink::RuntimeFeatureStateReadContext& context)
      : context_(context) {}
  blink::RuntimeFeatureStateReadContext context_;
};

struct PolicyContainerHost {
  scoped_refptr<PolicyContainerHost> Clone() const {
    return std::make_shared<PolicyContainerHost>();
  }
};

struct InitiatorStateToken {};

class RenderFrameHostImpl {
 public:
  enum class LifecycleStateImpl { kSpeculative, kActive };

  explicit RenderFrameHostImpl(LifecycleStateImpl state)
      : lifecycle_state_(state) {}

  LifecycleStateImpl lifecycle_state() const { return lifecycle_state_; }

  void OnCommittedSpeculativeBeforeNavigationCommit() {
    committed_speculative_rfh_before_navigation_commit_ = true;
  }

  void SetPolicyContainerHost(scoped_refptr<PolicyContainerHost> host,
                              const InitiatorStateToken&,
                              bool) {
    policy_container_host_ = std::move(host);
  }

  void SetPolicyContainerForEarlyCommitAfterCrash(
      scoped_refptr<PolicyContainerHost> policy_container_host);
  void SetOriginDependentStateOfNewFrame(RenderFrameHostImpl* creator_frame);
  void TakeNewDocumentPropertiesFromNavigation(
      const blink::RuntimeFeatureStateContext& navigation_context);
  void OnDidRunInsecureContent(int);

  LifecycleStateImpl lifecycle_state_;
  bool committed_speculative_rfh_before_navigation_commit_ = false;
  scoped_refptr<PolicyContainerHost> policy_container_host_;
  InitiatorStateToken current_initiator_state_token_;
  std::unique_ptr<RuntimeFeatureStateDocumentData> feature_state_;
};

RuntimeFeatureStateDocumentData*
RuntimeFeatureStateDocumentData::GetForCurrentDocument(
    RenderFrameHostImpl* rfh) {
  return rfh->feature_state_.get();
}

void RuntimeFeatureStateDocumentData::CreateForCurrentDocument(
    RenderFrameHostImpl* rfh,
    const blink::RuntimeFeatureStateReadContext& context) {
  if (!rfh->feature_state_) {
    rfh->feature_state_.reset(new RuntimeFeatureStateDocumentData(context));
  }
}

void RuntimeFeatureStateDocumentData::DeleteForCurrentDocument(
    RenderFrameHostImpl* rfh) {
  rfh->feature_state_.reset();
}

}

#include "content/browser/renderer_host/render_frame_host_impl.cc"

namespace content {

void PerformEarlyRenderFrameHostSwap(RenderFrameHostImpl& current,
                                     RenderFrameHostImpl& speculative) {
  speculative.OnCommittedSpeculativeBeforeNavigationCommit();
  speculative.SetPolicyContainerForEarlyCommitAfterCrash(
      current.policy_container_host_->Clone());
  speculative.lifecycle_state_ = RenderFrameHostImpl::LifecycleStateImpl::kActive;
}

int DocumentOf(RenderFrameHostImpl& rfh) {
  RuntimeFeatureStateDocumentData* data =
      RuntimeFeatureStateDocumentData::GetForCurrentDocument(&rfh);
  CHECK(data);
  return data->runtime_feature_state_read_context().document;
}

}

int main() {
  using content::RenderFrameHostImpl;
  using State = RenderFrameHostImpl::LifecycleStateImpl;

  {
    RenderFrameHostImpl committed_blank_tab(State::kActive);
    committed_blank_tab.SetOriginDependentStateOfNewFrame(nullptr);
    RenderFrameHostImpl iframe(State::kActive);
    iframe.SetOriginDependentStateOfNewFrame(&committed_blank_tab);
    CHECK(content::DocumentOf(iframe) == 0);
  }

  {
    RenderFrameHostImpl never_loaded_tab(State::kActive);
    never_loaded_tab.policy_container_host_ =
        std::make_shared<content::PolicyContainerHost>();
    RenderFrameHostImpl first_navigation(State::kSpeculative);
    content::PerformEarlyRenderFrameHostSwap(never_loaded_tab,
                                             first_navigation);

    RenderFrameHostImpl iframe_added_by_script(State::kActive);
    iframe_added_by_script.SetOriginDependentStateOfNewFrame(
        &first_navigation);
    RenderFrameHostImpl window_opened_by_script(State::kActive);
    window_opened_by_script.SetOriginDependentStateOfNewFrame(
        &first_navigation);

    blink::RuntimeFeatureStateContext navigation_context;
    navigation_context.document = 7;
    first_navigation.TakeNewDocumentPropertiesFromNavigation(
        navigation_context);
    CHECK(content::DocumentOf(first_navigation) == 7);
    CHECK(content::DocumentOf(iframe_added_by_script) == 0);
    CHECK(content::DocumentOf(window_opened_by_script) == 0);
  }

  {
    RenderFrameHostImpl crashed_tab(State::kActive);
    crashed_tab.policy_container_host_ =
        std::make_shared<content::PolicyContainerHost>();
    RenderFrameHostImpl replacement(State::kSpeculative);
    blink::RuntimeFeatureStateContext existing;
    existing.document = 5;
    content::RuntimeFeatureStateDocumentData::CreateForCurrentDocument(
        &replacement, existing);
    content::PerformEarlyRenderFrameHostSwap(crashed_tab, replacement);
    CHECK(content::DocumentOf(replacement) == 5);
  }

  std::printf("early swap feature state scenarios passed\n");
  return 0;
}
"""


def file_section(patch_text, path):
    sections = []
    for line in patch_text.splitlines(keepends=True):
        if line.startswith("--- a/"):
            sections.append([])
        if sections:
            sections[-1].append(line)
    for section in sections:
        if section[0].strip() == f"--- a/{path}":
            return "".join(section)
    return None


class ContainerEarlySwapTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("clang++"), "clang++ is required")
    def test_a_frame_swapped_in_before_its_first_commit_can_create_frames_and_windows(self):
        with tempfile.TemporaryDirectory(prefix="ardia-container-early-swap-") as directory:
            root = pathlib.Path(directory)
            source = root / "content/browser/renderer_host/render_frame_host_impl.cc"
            source.parent.mkdir(parents=True)
            source.write_text(CHROMIUM_159)
            section = file_section(PATCH.read_text(), TARGET)
            if section is not None:
                hunk = root / "feature-state.patch"
                hunk.write_text(section)
                applied = subprocess.run(
                    ["git", "-c", "apply.ignoreWhitespace=no", "apply", "--whitespace=nowarn", str(hunk)],
                    cwd=root,
                    env=dict(os.environ, GIT_CEILING_DIRECTORIES=str(root.parent), GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1"),
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(applied.returncode, 0, applied.stderr)
            harness = root / "harness.cc"
            harness.write_text(HARNESS)
            executable = root / "harness"
            compiled = subprocess.run(
                ["clang++", "-std=c++20", "-Wall", "-Wextra", "-Werror", "-g", "-I", str(root), str(harness), "-o", str(executable)],
                capture_output=True,
                text=True,
                timeout=180,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stderr)
            result = subprocess.run([str(executable)], capture_output=True, text=True, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("early swap feature state scenarios passed", result.stdout)


if __name__ == "__main__":
    unittest.main()
