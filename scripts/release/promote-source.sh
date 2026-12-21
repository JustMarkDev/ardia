#!/usr/bin/env bash
set -euo pipefail

usage="usage: scripts/release/promote-source.sh <values out>  (checks that FROM_RUN is a passing release.yml dry run of VERSION on GITHUB_SHA or a commit before it, and writes what it may promote)"
out="${1:?$usage}"
fail() { echo "::error::$*"; exit 1; }
: "${FROM_RUN:?$usage}" "${VERSION:?$usage}" "${GITHUB_REPOSITORY:?$usage}" "${GITHUB_SHA:?$usage}"

[ "${DRY_RUN:-}" = false ] || fail "from_run only promotes a dry run to a real release: dispatch with dry_run=false"
[[ "$FROM_RUN" =~ ^[0-9]+$ ]] || fail "from_run must be a numeric workflow run ID, got '$FROM_RUN'"

run_info=$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$FROM_RUN" \
  --jq '[.path, .event, .status, .conclusion, .head_sha, .head_repository.full_name, .display_title] | map(. // "" | tostring) | join("\u001f")' 2>&1) \
  || fail "couldn't read source run $FROM_RUN: $run_info"
IFS=$'\x1f' read -r run_path run_event run_status run_conclusion run_sha run_repo run_title <<<"$run_info"
[ "$run_path" = ".github/workflows/release.yml" ] || fail "source run $FROM_RUN is $run_path, not .github/workflows/release.yml"
[ "$run_event" = workflow_dispatch ] || fail "source run $FROM_RUN started from $run_event, not workflow_dispatch"
[ "$run_status" = completed ] && [ "$run_conclusion" = success ] || fail "source run $FROM_RUN ended $run_status/$run_conclusion, not completed/success"
[ "$run_repo" = "$GITHUB_REPOSITORY" ] || fail "source run $FROM_RUN ran in $run_repo, not $GITHUB_REPOSITORY"
[ "$run_title" = "macOS release dry run" ] || fail "source run $FROM_RUN is '$run_title', not a dry run"
[[ "$run_sha" =~ ^[0-9a-f]{40}$ ]] || fail "source run $FROM_RUN has no commit SHA: '$run_sha'"

if [ "$run_sha" != "$GITHUB_SHA" ]; then
  ancestry=$(gh api "repos/$GITHUB_REPOSITORY/compare/$run_sha...$GITHUB_SHA" --jq '.status' 2>&1) \
    || fail "couldn't compare source run $FROM_RUN's commit $run_sha with $GITHUB_SHA: $ancestry"
  [ "$ancestry" = ahead ] || fail "source run $FROM_RUN built $run_sha, which isn't this commit $GITHUB_SHA or one before it ($ancestry)"
fi
version_env=$(gh api -H "Accept: application/vnd.github.raw" "repos/$GITHUB_REPOSITORY/contents/version.env?ref=$run_sha" 2>&1) \
  || fail "couldn't read version.env at source run $FROM_RUN's commit $run_sha: $version_env"
built_version=$(sed -n 's/^ARDIA_VERSION="\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' <<<"$version_env")
[ "$built_version" = "$VERSION" ] || fail "source run $FROM_RUN's commit $run_sha has ARDIA_VERSION '$built_version' in version.env, not $VERSION"

artifacts=$(gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$FROM_RUN/artifacts?per_page=100" \
  --jq '.artifacts[] | select(.expired == false) | .name' 2>&1) \
  || fail "couldn't list artifacts of source run $FROM_RUN: $artifacts"
jobs=$(gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$FROM_RUN/jobs?per_page=100" \
  --jq '.jobs[] | "\(.name)\t\(.conclusion)"' 2>&1) \
  || fail "couldn't list jobs of source run $FROM_RUN: $jobs"
has_artifact() { grep -Fxq "$1" <<<"$artifacts"; }
job_passed() { grep -Fxq "$1"$'\t'success <<<"$jobs"; }
flag() { if has_artifact "$1"; then echo true; else echo false; fi; }
for required in release release-zip release-dmg; do
  has_artifact "$required" || fail "source run $FROM_RUN lacks an unexpired $required artifact"
done
job_passed publish || fail "source run $FROM_RUN's publish job didn't pass, so its dry-run publish never checked the candidate"
source_has_intel=false
if has_artifact intel-release; then
  job_passed intel-launch || fail "source run $FROM_RUN has an intel-release artifact, but its intel-launch job didn't pass"
  source_has_intel=true
fi

source_has_linux=false
source_has_linux_rpm=false
source_has_linux_arm64=false
source_has_linux_arm64_flatpak=false
if [ "${LINUX_REQUESTED:-false}" = true ]; then
  for required in linux linux-update; do
    has_artifact "$required" || fail "linux=true was requested, but source run $FROM_RUN lacks an unexpired $required artifact"
  done
  job_passed linux-sign || fail "linux=true was requested, but source run $FROM_RUN's linux-sign job didn't pass"
  source_has_linux=true
  source_has_linux_rpm=$(flag linux-rpm)
  source_has_linux_arm64=$(flag linux-arm64-signed)
  if [ "$source_has_linux_arm64" = true ]; then
    if job_passed linux-arm64-flatpak; then
      has_artifact linux-arm64-flatpak || fail "source run $FROM_RUN's linux-arm64-flatpak job passed, but it lacks an unexpired linux-arm64-flatpak artifact"
      source_has_linux_arm64_flatpak=true
    else
      source_has_linux_arm64_flatpak=$(flag linux-arm64-flatpak)
    fi
  fi
fi
source_has_windows=false
if [ "${WINDOWS_REQUESTED:-false}" = true ]; then
  for required in windows-release-x64 windows-release-arm64 windows-release-source windows-update; do
    has_artifact "$required" || fail "windows=true was requested, but source run $FROM_RUN lacks an unexpired $required artifact"
  done
  job_passed windows-sign || fail "windows=true was requested, but source run $FROM_RUN's windows-sign job didn't pass"
  source_has_windows=true
fi

{
  echo "promoted=true"
  echo "source_run_id=$FROM_RUN"
  echo "tag_sha=$run_sha"
  echo "source_has_symbols=$(flag release-symbols)"
  echo "source_has_intel=$source_has_intel"
  echo "source_has_intel_zip=$(flag intel-release-zip)"
  echo "source_has_intel_dmg=$(flag intel-release-dmg)"
  echo "source_has_intel_symbols=$(flag intel-release-symbols)"
  echo "source_has_linux=$source_has_linux"
  echo "source_has_linux_rpm=$source_has_linux_rpm"
  echo "source_has_linux_arm64=$source_has_linux_arm64"
  echo "source_has_linux_arm64_flatpak=$source_has_linux_arm64_flatpak"
  echo "source_has_windows=$source_has_windows"
} > "$out"
echo "Promoting dry run $FROM_RUN, built from $run_sha as $VERSION"
