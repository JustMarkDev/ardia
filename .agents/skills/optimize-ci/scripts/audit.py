#!/usr/bin/env python3
"""Measure Ardia's GitHub Actions usage, Blacksmith spend, step timings, and cache budget.

Usage:
  audit.py [--days 7] [--sample-pr 40] [--sample-main 15] [--exclude-branch-prefix PREFIX] [--json]
  audit.py --steps <workflow.yml> [--sha SHA | --run-id ID] [--event pull_request|push] [--limit 3]
  audit.py --caches
"""

import argparse
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
import json
import math
import subprocess
import sys

REPO = "ardia-browser/ardia"
REPO_CACHE_LIMIT_GB = 30.0
CACHE_PRUNE_TARGET_GB = 7.5
PAID_WORKFLOWS = (
    "gpui.yml",
    "linux.yml",
    "windows.yml",
    "mobile-core.yml",
    "release.yml",
    "engine-ci.yml",
    "engine-seed.yml",
    "ios-release.yml",
    "android-release.yml",
)
RATES = {
    "blacksmith-12vcpu-macos-27": 0.160,
    "blacksmith-6vcpu-macos-27": 0.080,
    "blacksmith-6vcpu-macos-26": 0.080,
    "blacksmith-32vcpu-ubuntu-2404": 0.064,
    "blacksmith-16vcpu-ubuntu-2404": 0.032,
    "blacksmith-8vcpu-ubuntu-2404": 0.016,
    "blacksmith-4vcpu-ubuntu-2404": 0.008,
    "blacksmith-2vcpu-ubuntu-2404": 0.004,
    "blacksmith-32vcpu-ubuntu-2404-arm": 0.040,
    "blacksmith-16vcpu-ubuntu-2404-arm": 0.020,
    "blacksmith-8vcpu-ubuntu-2404-arm": 0.010,
    "blacksmith-16vcpu-windows-2025": 0.064,
    "blacksmith-8vcpu-windows-2025": 0.032,
}


def gh_api(path):
    return json.loads(subprocess.check_output(["gh", "api", path], text=True))


def parse_ts(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")) if text else None


def runner_label(job):
    for label in job.get("labels") or ():
        if label.startswith("blacksmith-"):
            return label
    name = job.get("runner_name") or ""
    if name.startswith("blacksmith-"):
        parts = name.split("-")
        if len(parts) >= 5 and parts[4] == "arm":
            return "-".join(parts[:5])
        return "-".join(parts[:4])
    return ""


def normalize_job_name(name):
    if name.startswith("GPUI Windows (x64) shard "):
        return "GPUI Windows (x64) shard (sum)"
    return name


def fetch_all_run_jobs(run_id):
    jobs = []
    page = 1
    while True:
        data = gh_api(f"repos/{REPO}/actions/runs/{run_id}/jobs?per_page=100&filter=all&page={page}")
        batch = data.get("jobs") or []
        jobs.extend(batch)
        if len(jobs) >= data.get("total_count", len(jobs)) or len(batch) < 100:
            break
        page += 1
    return jobs


def daily_run_counts(days):
    now = datetime.now(timezone.utc)
    dates = [(now - timedelta(days=i)).strftime("%Y-%m-%d") for i in range(1, days + 1)]
    queries = (
        ("total", ""),
        ("pull_request", "&event=pull_request"),
        ("main", "&event=push&branch=main"),
    )

    def count_one(arg):
        wf, day, kind, suffix = arg
        data = gh_api(f"repos/{REPO}/actions/workflows/{wf}/runs?per_page=1&created={day}{suffix}")
        return wf, day, kind, data["total_count"]

    tasks = [(wf, d, kind, suffix) for wf in PAID_WORKFLOWS for d in dates for kind, suffix in queries]
    with ThreadPoolExecutor(max_workers=20) as pool:
        rows = list(pool.map(count_one, tasks))

    counts = defaultdict(lambda: defaultdict(dict))
    for wf, day, kind, total in rows:
        counts[wf][day][kind] = total
    for wf in PAID_WORKFLOWS:
        for day in dates:
            day_counts = counts[wf][day]
            day_counts["other"] = max(0, day_counts.get("total", 0) - day_counts.get("pull_request", 0) - day_counts.get("main", 0))
    return dates, counts


def run_kind(run):
    if run["event"] == "pull_request":
        return "pull_request"
    if run["event"] == "push" and run.get("head_branch") == "main":
        return "main"
    return "other"


def fetch_kind_runs(wf, query_suffix, kind, limit, exclude_prefix=""):
    all_completed = []
    eligible = []
    for page in range(1, 4):
        runs = gh_api(f"repos/{REPO}/actions/workflows/{wf}/runs?per_page=100&page={page}{query_suffix}").get("workflow_runs") or []
        if not runs:
            break
        completed = [r for r in runs if r["status"] == "completed" and run_kind(r) == kind]
        all_completed.extend(completed)
        if exclude_prefix:
            eligible.extend(r for r in completed if not (r.get("head_branch") or "").startswith(exclude_prefix))
        else:
            eligible.extend(completed)
        if len(eligible) >= limit or len(runs) < 100:
            break
    fraction = (len(eligible) / len(all_completed)) if all_completed else 1.0
    return eligible[:limit], fraction, bool(all_completed)


def sample_workflow(wf, sample_pr, sample_main, exclude_prefix="", need_kinds=None):
    want = set(("pull_request", "main", "other") if need_kinds is None else need_kinds)
    kind_specs = (
        ("pull_request", "&event=pull_request", sample_pr),
        ("main", "&event=push&branch=main", sample_main),
        ("other", "", 15),
    )
    selected_by_kind = {}
    eligible_fractions = {}
    had_completed = {}
    for kind, suffix, limit in kind_specs:
        if kind not in want or limit <= 0:
            selected_by_kind[kind] = []
            eligible_fractions[kind] = 1.0
            had_completed[kind] = False
            continue
        subset, fraction, saw_any = fetch_kind_runs(wf, suffix, kind, limit, exclude_prefix)
        selected_by_kind[kind] = subset
        eligible_fractions[kind] = fraction
        had_completed[kind] = saw_any

    selected = []
    seen_ids = set()
    for kind in ("pull_request", "main", "other"):
        for run in selected_by_kind[kind]:
            if run["id"] not in seen_ids:
                seen_ids.add(run["id"])
                selected.append(run)

    if not selected:
        return {
            "insufficient_sample": True,
            "eligible_fraction": 0.0,
            "eligible_fractions": eligible_fractions,
            "shares": {"pull_request": 0.0, "main": 0.0, "other": 0.0},
            "by_kind": {
                kind: {"n": 0, "cost_per_run": 0.0, "cancelled_cost_per_run": 0.0, "jobs": {}}
                for kind in ("pull_request", "main", "other")
            },
        }

    def fetch(run):
        return run, fetch_all_run_jobs(run["id"])

    with ThreadPoolExecutor(max_workers=16) as pool:
        fetched = list(pool.map(fetch, selected))

    by_kind = {}
    for kind in ("pull_request", "main", "other"):
        subset = selected_by_kind[kind]
        if not subset:
            by_kind[kind] = {"n": 0, "cost_per_run": 0.0, "cancelled_cost_per_run": 0.0, "jobs": {}}
            continue
        ids = {r["id"] for r in subset}
        n = len(subset)
        jobs_agg = defaultdict(lambda: {"count": 0, "mins": [], "secs": [], "cancelled": 0})
        for run, jobs in fetched:
            if run["id"] not in ids:
                continue
            run_cancelled = run.get("conclusion") == "cancelled"
            for job in jobs:
                if job["conclusion"] == "skipped":
                    continue
                label = runner_label(job)
                if not label:
                    continue
                started, finished = parse_ts(job.get("started_at")), parse_ts(job.get("completed_at"))
                if not started or not finished or finished <= started:
                    continue
                secs = (finished - started).total_seconds()
                mins = math.ceil(secs / 60.0)
                bucket = jobs_agg[(normalize_job_name(job["name"]), label)]
                bucket["count"] += 1
                bucket["mins"].append(mins)
                bucket["secs"].append(secs)
                if run_cancelled or job["conclusion"] == "cancelled":
                    bucket["cancelled"] += mins
        total_cost = 0.0
        canc_cost = 0.0
        job_summary = {}
        for (jname, label), d in jobs_agg.items():
            rate = RATES.get(label, 0.032)
            cpr = sum(d["mins"]) * rate / n
            ccpr = d["cancelled"] * rate / n
            total_cost += cpr
            canc_cost += ccpr
            med = sorted(d["secs"])[len(d["secs"]) // 2]
            job_summary[(jname, label)] = {
                "cost_per_run": cpr,
                "cancelled_cost_per_run": ccpr,
                "fire_rate": d["count"] / n,
                "median_secs": med,
                "secs": list(d["secs"]),
                "avg_mins": sum(d["mins"]) / len(d["mins"]),
            }
        by_kind[kind] = {
            "n": n,
            "cost_per_run": total_cost,
            "cancelled_cost_per_run": canc_cost,
            "jobs": job_summary,
        }
    total_selected = sum(len(selected_by_kind[k]) for k in ("pull_request", "main", "other"))
    shares = {k: len(selected_by_kind[k]) / max(total_selected, 1) for k in ("pull_request", "main", "other")}
    avg_eligible = sum(eligible_fractions[k] for k in want) / max(len(want), 1)
    return {
        "insufficient_sample": False,
        "eligible_fraction": avg_eligible,
        "eligible_fractions": eligible_fractions,
        "shares": shares,
        "by_kind": by_kind,
    }


def fetch_caches():
    usage = gh_api(f"repos/{REPO}/actions/cache/usage")
    entries = gh_api(f"repos/{REPO}/actions/caches?per_page=100&sort=size_in_bytes&direction=desc").get("actions_caches", [])
    return usage, entries


def resolve_full_sha(sha):
    cleaned = sha.strip().lower()
    if len(cleaned) == 40 and all(ch in "0123456789abcdef" for ch in cleaned):
        return cleaned
    try:
        resolved = subprocess.check_output(
            ["git", "rev-parse", "--verify", f"{cleaned}^{{commit}}"],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip().lower()
        if len(resolved) == 40:
            return resolved
    except Exception:
        pass
    return None


def run_steps(workflow, event, limit, sha=None, run_id=None):
    if run_id is not None:
        runs = [gh_api(f"repos/{REPO}/actions/runs/{run_id}")]
    else:
        full_sha = resolve_full_sha(sha) if sha else None
        per_page = 100 if (sha and not full_sha) else 30
        query = f"repos/{REPO}/actions/workflows/{workflow}/runs?per_page={per_page}"
        if not sha:
            query += "&status=completed"
        if event:
            query += f"&event={event}"
        if full_sha:
            query += f"&head_sha={full_sha}"
        found = gh_api(query).get("workflow_runs") or []
        if sha:
            if not full_sha:
                prefix = sha.strip().lower()
                found = [r for r in found if (r.get("head_sha") or "").lower().startswith(prefix)]
            runs = found[:limit]
            if not runs:
                sys.exit(f"audit: no {workflow} runs found for commit {sha}")
        else:
            runs = [r for r in found if r["status"] == "completed" and r["conclusion"] == "success"][:limit]
            if not runs:
                sys.exit(f"audit: no completed successful {workflow} runs found")
    for run in runs:
        jobs = fetch_all_run_jobs(run["id"])
        print(f"\n=== {workflow or run.get('name')} [{run['event']}] run {run['id']} ({run['head_branch']}, {run['head_sha'][:8]}, {run['status']}/{run.get('conclusion')}) ===")
        for job in jobs:
            if job["conclusion"] == "skipped":
                continue
            started, finished = parse_ts(job.get("started_at")), parse_ts(job.get("completed_at"))
            total = (finished - started).total_seconds() if started and finished else 0
            label = runner_label(job) or ",".join(job.get("labels") or ())
            print(f"  {job['name']} ({label}) total={total:.0f}s")
            for step in job.get("steps") or ():
                ss, se = parse_ts(step.get("started_at")), parse_ts(step.get("completed_at"))
                if ss and se:
                    dur = (se - ss).total_seconds()
                    if dur >= 4:
                        print(f"    {dur:5.0f}s  {step['name']}")


def run_caches():
    usage, entries = fetch_caches()
    gb = usage.get("active_caches_size_in_bytes", 0) / 1e9
    print(
        f"GitHub Actions cache: {gb:.2f} GB / {REPO_CACHE_LIMIT_GB:.1f} GB repo limit "
        f"(prune ceiling {CACHE_PRUNE_TARGET_GB:.1f} GB, {usage.get('active_caches_count', 0)} entries)"
    )
    for item in entries[:20]:
        mb = item["size_in_bytes"] / 1e6
        print(f"  {mb:7.1f} MB | {item['ref']:24s} | {item['key']}")


def run_audit(days, sample_pr, sample_main, exclude_prefix, as_json):
    dates, counts = daily_run_counts(days)
    need_by_wf = {}
    for wf in PAID_WORKFLOWS:
        need_by_wf[wf] = {
            kind for kind in ("pull_request", "main", "other")
            if sum(counts[wf][d].get(kind, 0) for d in dates) > 0
        }
    with ThreadPoolExecutor(max_workers=len(PAID_WORKFLOWS)) as pool:
        sampled = dict(zip(
            PAID_WORKFLOWS,
            pool.map(lambda wf: sample_workflow(wf, sample_pr, sample_main, exclude_prefix, need_by_wf[wf]), PAID_WORKFLOWS),
        ))
    usage, _ = fetch_caches()

    wf_monthly = {}
    job_monthly = defaultdict(lambda: {
        "cost": 0.0, "pr": 0.0, "main": 0.0, "canc": 0.0,
        "secs": [], "pr_med": None, "main_med": None, "runs_day": 0.0,
    })
    runner_monthly = defaultdict(float)
    insufficient = []

    for wf in PAID_WORKFLOWS:
        raw_avg_day = sum(counts[wf][d].get("total", 0) for d in dates) / max(len(dates), 1)
        info_wf = sampled[wf]
        by_kind = info_wf["by_kind"]
        eligible_fractions = info_wf.get("eligible_fractions") or {k: info_wf["eligible_fraction"] for k in ("pull_request", "main", "other")}
        if info_wf["insufficient_sample"] and raw_avg_day > 0:
            insufficient.append(wf)
            wf_monthly[wf] = {
                "avg_runs_day": round(raw_avg_day, 1),
                "monthly_usd": None,
                "pr_monthly_usd": None,
                "main_monthly_usd": None,
                "cancelled_monthly_usd": None,
                "insufficient_sample": True,
            }
            continue
        if raw_avg_day == 0:
            wf_monthly[wf] = {
                "avg_runs_day": 0.0,
                "monthly_usd": 0.0,
                "pr_monthly_usd": 0.0,
                "main_monthly_usd": 0.0,
                "cancelled_monthly_usd": 0.0,
                "insufficient_sample": False,
            }
            continue
        wf_cost = 0.0
        wf_canc = 0.0
        wf_pr = 0.0
        wf_main = 0.0
        avg_day = 0.0
        for kind in ("pull_request", "main", "other"):
            kind_raw_day = sum(counts[wf][d].get(kind, 0) for d in dates) / max(len(dates), 1)
            runs_day = kind_raw_day * eligible_fractions[kind]
            avg_day += runs_day
            info = by_kind[kind]
            k_cost = runs_day * info["cost_per_run"] * 30.0
            k_canc = runs_day * info["cancelled_cost_per_run"] * 30.0
            wf_cost += k_cost
            wf_canc += k_canc
            if kind == "pull_request":
                wf_pr += k_cost
            elif kind == "main":
                wf_main += k_cost
            for (jname, label), jinfo in info["jobs"].items():
                jc = runs_day * jinfo["cost_per_run"] * 30.0
                jcc = runs_day * jinfo["cancelled_cost_per_run"] * 30.0
                row = job_monthly[(wf, jname, label)]
                row["cost"] += jc
                row["canc"] += jcc
                row["runs_day"] += runs_day * jinfo["fire_rate"]
                row["secs"].extend(jinfo["secs"])
                if kind == "pull_request":
                    row["pr"] += jc
                    row["pr_med"] = round(jinfo["median_secs"])
                elif kind == "main":
                    row["main"] += jc
                    row["main_med"] = round(jinfo["median_secs"])
                runner_monthly[label] += jc
        wf_monthly[wf] = {
            "avg_runs_day": round(avg_day, 1),
            "monthly_usd": round(wf_cost, 2),
            "pr_monthly_usd": round(wf_pr, 2),
            "main_monthly_usd": round(wf_main, 2),
            "cancelled_monthly_usd": round(wf_canc, 2),
            "insufficient_sample": False,
        }

    known_total_mo = sum(v["monthly_usd"] or 0.0 for v in wf_monthly.values())
    known_total_canc = sum(v["cancelled_monthly_usd"] or 0.0 for v in wf_monthly.values())
    total_mo = None if insufficient else known_total_mo
    total_canc = None if insufficient else known_total_canc
    cache_gb = usage.get("active_caches_size_in_bytes", 0) / 1e9

    def combined_median(secs):
        if not secs:
            return 0
        ordered = sorted(secs)
        return round(ordered[len(ordered) // 2])

    if as_json:
        payload = {
            "window_days": days,
            "dates": list(reversed(dates)),
            "exclude_branch_prefix": exclude_prefix or None,
            "insufficient_sample_workflows": insufficient,
            "total_monthly_usd": None if total_mo is None else round(total_mo, 2),
            "net_monthly_usd": None if total_mo is None else round(max(0.0, total_mo - 12.0), 2),
            "cancelled_monthly_usd": None if total_canc is None else round(total_canc, 2),
            "known_total_monthly_usd": round(known_total_mo, 2),
            "known_cancelled_monthly_usd": round(known_total_canc, 2),
            "github_cache_gb": round(cache_gb, 2),
            "github_cache_limit_gb": REPO_CACHE_LIMIT_GB,
            "github_cache_prune_target_gb": CACHE_PRUNE_TARGET_GB,
            "workflows": wf_monthly,
            "runners": {k: round(v, 2) for k, v in sorted(runner_monthly.items(), key=lambda x: -x[1])},
            "jobs": [
                {
                    "workflow": wf,
                    "job": jname,
                    "runner": label,
                    "runs_per_day": round(d["runs_day"], 1),
                    "median_secs": combined_median(d["secs"]),
                    "pr_median_secs": d["pr_med"],
                    "main_median_secs": d["main_med"],
                    "monthly_usd": round(d["cost"], 2),
                    "pr_monthly_usd": round(d["pr"], 2),
                    "main_monthly_usd": round(d["main"], 2),
                    "cancelled_monthly_usd": round(d["canc"], 2),
                }
                for (wf, jname, label), d in sorted(job_monthly.items(), key=lambda x: -x[1]["cost"])
            ],
        }
        print(json.dumps(payload, indent=2))
        return

    print(f"=== ARDIA CI AUDIT ({days}-day exact UTC run counts) ===")
    if total_mo is None:
        print(
            f"  Known-workflow subtotal: ${known_total_mo:,.2f}/mo (${known_total_mo / 30:,.2f}/day) "
            f"(incomplete; insufficient sample for: {', '.join(insufficient)})"
        )
        print(f"  Known cancelled waste:   ${known_total_canc:,.2f}/mo")
    else:
        print(f"  Estimated gross spend: ${total_mo:,.2f}/mo (${total_mo / 30:,.2f}/day) | net after $12 tier: ${max(0.0, total_mo - 12):,.2f}/mo")
        print(f"  Cancelled-run waste:   ${total_canc:,.2f}/mo ({100 * total_canc / max(total_mo, 0.01):.1f}%)")
    print(
        f"  GitHub repo cache:     {cache_gb:.2f} GB / {REPO_CACHE_LIMIT_GB:.1f} GB "
        f"(prune ceiling {CACHE_PRUNE_TARGET_GB:.1f} GB, {usage.get('active_caches_count', 0)} entries)"
    )
    print("\n=== BY WORKFLOW ===")
    for wf, v in sorted(wf_monthly.items(), key=lambda x: -(x[1]["monthly_usd"] or 0.0)):
        if v["insufficient_sample"]:
            print(f"  {wf:20s} insufficient sample | {v['avg_runs_day']:5.1f} runs/d")
            continue
        print(
            f"  {wf:20s} ${v['monthly_usd']:8.2f}/mo | {v['avg_runs_day']:5.1f} runs/d | "
            f"PR=${v['pr_monthly_usd']:7.2f} main=${v['main_monthly_usd']:7.2f} canc=${v['cancelled_monthly_usd']:6.2f}"
        )
    print("\n=== BY RUNNER ===")
    for label, cost in sorted(runner_monthly.items(), key=lambda x: -x[1]):
        print(f"  {label:34s} ${cost:8.2f}/mo | rate=${RATES.get(label, 0.032):.3f}/min")
    print("\n=== TOP 20 JOBS ===")
    for (wf, jname, label), d in sorted(job_monthly.items(), key=lambda x: -x[1]["cost"])[:20]:
        med = combined_median(d["secs"])
        print(
            f"  ${d['cost']:7.2f}/mo | {wf:15s} | {label:32s} | {d['runs_day']:5.1f}/d | "
            f"med={med:4.0f}s | canc=${d['canc']:6.2f} | {jname}"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--days", type=int, default=7)
    parser.add_argument("--sample-pr", type=int, default=40)
    parser.add_argument("--sample-main", type=int, default=15)
    parser.add_argument("--exclude-branch-prefix", default="")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--steps", metavar="WORKFLOW")
    parser.add_argument("--sha")
    parser.add_argument("--run-id", type=int)
    parser.add_argument("--event", choices=("pull_request", "push", "workflow_dispatch"))
    parser.add_argument("--limit", type=int, default=3)
    parser.add_argument("--caches", action="store_true")
    args = parser.parse_args()
    if args.caches:
        run_caches()
    elif args.steps or args.run_id is not None:
        run_steps(args.steps, args.event, args.limit, sha=args.sha, run_id=args.run_id)
    else:
        run_audit(args.days, args.sample_pr, args.sample_main, args.exclude_branch_prefix, args.json)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"audit: command failed ({error.returncode}): {error.cmd}")
