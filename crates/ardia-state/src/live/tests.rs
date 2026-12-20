use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use super::documents::{map_bitbucket, map_confluence, map_drive, map_notion};
use super::github::{
    CheckTone, PrBadge, detail_nodes, details_query, latest_checks, listing_of, parse_rfc3339,
    pr_badge, pr_item, sectioned, summarize_checks, with_stacks,
};
use super::query::{PullRequestQuery, UnknownTerm};
use super::*;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/live/fixtures/");

fn fixture(name: &str) -> Value {
    let path = format!("{FIXTURES}{name}");
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("missing fixture {path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("invalid fixture json {path}: {e}"))
}

fn item(id: &str, source: LiveSourceId) -> LiveItem {
    LiveItem {
        id: id.into(),
        source,
        url: format!("https://x.test/{id}"),
        title: id.into(),
        subtitle: String::new(),
        icon: None,
        updated_at: 0,
        section: None,
        pr: None,
        doc: None,
    }
}

fn pr(id: &str, repo: &str, head: &str, base: &str, number: u64) -> LiveItem {
    LiveItem {
        pr: Some(PullRequestInfo {
            number,
            repo: repo.into(),
            author: "me".into(),
            author_avatar: None,
            draft: false,
            head_ref: head.into(),
            base_ref: base.into(),
            review: None,
            mergeable: Mergeable::Unknown,
            checks: Vec::new(),
            comments: 0,
            comments_unknown: false,
            unresolved_threads: 0,
            additions: 0,
            deletions: 0,
            changed_files: 0,
            labels: Vec::new(),
            stack: None,
        }),
        ..item(id, LiveSourceId::Github)
    }
}

#[test]
fn saved_payload_round_trips_with_defaults() {
    let saved = json!({
        "folders": {"lf-1": {"id": "lf-1", "profileId": "default", "kind": "pullRequests", "name": "PRs", "sources": ["github"], "filters": {"authored": true, "reviewRequests": false}, "createdAt": 5}},
        "folderOrder": ["lf-1", "gone"],
        "calendar": {"countdownLead": 15},
        "dismissedNow": {"old": 1, "new": 9_999_999_999_999i64},
        "version": 1
    });
    let state = LiveState::from_saved(saved, 1000);
    assert_eq!(state.folder_order, vec!["lf-1".to_owned()]);
    let folder = &state.folders["lf-1"];
    assert!(folder.show_new_repos && folder.group_stacks && folder.show_completed);
    assert!(!folder.filters.review_requests);
    assert_eq!(state.calendar.countdown_lead, 15);
    assert!(state.calendar.show_preview);
    assert_eq!(state.dismissed_now.len(), 1);
    let back = state.saved();
    assert_eq!(back["version"], 2);
    assert_eq!(back["folders"]["lf-1"]["filters"]["reviewRequests"], false);
    assert!(back.get("status").is_none());
}

#[test]
fn real_profile_canonical_payload_loads() {
    let payload = json!({"accounts": {}, "calendar": {"alertCondition": "always", "alertLead": "1", "countdownLead": 60, "hiddenCalendarIds": [], "prompted": false, "showPreview": true, "showTimeToNext": true}, "completed": {}, "config": {"bitbucketUser": "", "confluenceEmail": "", "confluenceSite": "", "githubClientId": "", "googleClientId": ""}, "dismissedAlerts": [], "dismissedNow": {}, "expandedStacks": {}, "folderOrder": [], "folders": {}, "hidden": {}, "items": {}, "known": {}, "meetingGroups": {}, "repoHidden": {}, "unread": {}, "version": 1});
    let state = LiveState::from_saved(payload, 0);
    assert_eq!(state.calendar.alert_minutes(), Some(1));
    assert!(state.folders.is_empty());
}

#[test]
fn apply_fetch_marks_unread_after_the_first_fetch_and_completes_gone_items() {
    let mut s = LiveState::default();
    let f = s.create_folder(
        "lf-1".into(),
        "default",
        LiveFolderKind::PullRequests,
        None,
        0,
    );
    let none = HashMap::new();
    let sources = HashSet::from([LiveSourceId::Github]);
    s.apply_fetch(
        &f,
        vec![item("a", LiveSourceId::Github)],
        &none,
        10,
        &HashSet::new(),
        &sources,
    );
    assert!(s.unread[&f].is_empty());
    s.apply_fetch(
        &f,
        vec![
            item("a", LiveSourceId::Github),
            item("b", LiveSourceId::Github),
        ],
        &none,
        20,
        &HashSet::new(),
        &sources,
    );
    assert_eq!(s.unread[&f], vec!["b".to_owned()]);
    let gone = HashMap::from([("a".to_owned(), CompletionState::Merged)]);
    let leaving = s.apply_fetch(
        &f,
        vec![item("b", LiveSourceId::Github)],
        &gone,
        30,
        &HashSet::new(),
        &sources,
    );
    assert_eq!(leaving, vec!["a".to_owned()]);
    assert_eq!(s.items[&f].len(), 2);
    assert_eq!(s.completed[&f][0].state, CompletionState::Merged);
    s.finish_completing(&f, &leaving);
    assert_eq!(
        s.items[&f]
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        vec!["b"]
    );
    assert_eq!(s.status[&f].last_fetch, Some(30));
}

#[test]
fn hiding_unhiding_and_repo_filters() {
    let mut s = LiveState::default();
    let f = s.create_folder("lf".into(), "p", LiveFolderKind::PullRequests, None, 0);
    let a = pr("a", "acme/one", "x", "main", 1);
    let b = pr("b", "acme/two", "y", "main", 2);
    s.items.insert(f.clone(), vec![a.clone(), b]);
    s.hide_items(&f, vec![a]);
    assert_eq!(s.items[&f].len(), 1);
    s.unhide(&f);
    assert_eq!(s.items[&f].len(), 2);
    s.set_repo_hidden(&f, "github:acme/two", true);
    assert_eq!(s.items[&f].len(), 1);
    assert_eq!(s.repo_hidden[&f].len(), 1);
    assert_eq!(
        s.folder_repos(&f),
        vec!["github:acme/one".to_owned(), "github:acme/two".to_owned()]
    );
    s.set_show_new_repos(&f, false);
    s.hide_new_repos(&f, &[pr("c", "acme/three", "z", "main", 3)]);
    assert!(
        s.folders[&f]
            .hidden_repos
            .contains(&"github:acme/three".to_owned())
    );
    s.show_all_repos(&f);
    assert!(s.folders[&f].hidden_repos.is_empty());
}

#[test]
fn rows_page_sections_and_stacks() {
    let mut s = LiveState::default();
    let f = s.create_folder("lf".into(), "p", LiveFolderKind::PullRequests, None, 0);
    let mut items: Vec<LiveItem> = (0..10)
        .map(|i| pr(&format!("p{i}"), "acme/a", &format!("h{i}"), "main", i))
        .collect();
    items.push(LiveItem {
        section: Some(PullRequestSection::Review),
        ..pr("r", "acme/a", "rh", "main", 99)
    });
    let folder = s.folders[&f].clone();
    let rows = folder_rows(&folder, &items, "w-1", &s.show_all, PAGE_SIZE);
    assert!(matches!(
        rows.get(8),
        Some(FolderRow::More { count: 2, .. })
    ));
    assert!(matches!(&rows[9], FolderRow::Header { title, .. } if title == "Review Requests"));
    s.apply_local(
        &LiveCommand::ShowAllIn {
            key: show_all_key(&f, "authored"),
            window: "w-1".into(),
        },
        0,
    );
    assert_eq!(
        folder_rows(&folder, &items, "w-1", &s.show_all, PAGE_SIZE).len(),
        12
    );
    assert_eq!(
        folder_rows(&folder, &items, "w-2", &s.show_all, PAGE_SIZE),
        rows,
        "Show all in one window leaves another window's section paged"
    );
    let stacked = with_stacks(vec![
        pr("base", "r/r", "b1", "main", 1),
        pr("top", "r/r", "b2", "b1", 2),
    ]);
    let stack = stacked[0]
        .pr
        .as_ref()
        .and_then(|p| p.stack.clone())
        .expect("stacked");
    assert_eq!((stack.position, stack.size), (1, 2));
    let rows = folder_rows(&folder, &stacked, "w-1", &BTreeMap::new(), PAGE_SIZE);
    assert!(matches!(&rows[0], FolderRow::Stack { items, .. } if items.len() == 2));

    let mut base = pr("base-r", "r/r", "b1", "main", 1);
    base.section = Some(PullRequestSection::Review);
    let mut upper = pr("top-t", "r/r", "b2", "b1", 2);
    upper.section = Some(PullRequestSection::Team);
    let cross = with_stacks(vec![base, upper]);
    let cross_rows = folder_rows(&folder, &cross, "w-1", &BTreeMap::new(), PAGE_SIZE);
    assert_eq!(cross_rows.len(), 2);
    assert!(matches!(
        &cross_rows[0],
        FolderRow::Header { key, .. } if key == "h:review"
    ));
    assert!(matches!(
        &cross_rows[1],
        FolderRow::Stack { items, .. }
            if items.len() == 2 && items[0].id == "base-r" && items[1].id == "top-t"
    ));
    let mut ungrouped = folder;
    ungrouped.group_stacks = false;
    let split_rows = folder_rows(&ungrouped, &cross, "w-1", &BTreeMap::new(), PAGE_SIZE);
    let keys: Vec<&str> = split_rows
        .iter()
        .map(|row| match row {
            FolderRow::Item { key, .. }
            | FolderRow::Stack { key, .. }
            | FolderRow::Header { key, .. }
            | FolderRow::More { key, .. } => key.as_str(),
        })
        .collect();
    assert_eq!(keys, vec!["h:review", "base-r", "h:team", "top-t"]);
}

#[test]
fn checks_and_badges() {
    let check = |state| PullRequestCheck {
        name: "ci".into(),
        state,
        url: None,
    };
    assert_eq!(
        summarize_checks(&[check(CheckState::Failure)]).map(|s| s.text),
        Some("1 check is failing".into())
    );
    assert_eq!(
        summarize_checks(&[check(CheckState::Queued)]).map(|s| s.text),
        Some("Checks are queued".into())
    );
    assert_eq!(
        summarize_checks(&[check(CheckState::Success), check(CheckState::Pending)]).map(|s| s.tone),
        Some(CheckTone::Pending)
    );
    let mut info = pr("x", "r", "h", "b", 1).pr.expect("pr");
    info.review = Some(ReviewState::Approved);
    assert_eq!(pr_badge(&info), Some(PrBadge::Approved));
    info.mergeable = Mergeable::Conflicting;
    assert_eq!(pr_badge(&info), Some(PrBadge::Conflict));
}

fn minute(at: u32) -> String {
    format!("2026-12-01T{:02}:{:02}:00Z", 10 + at / 60, at % 60)
}

fn run(
    name: &str,
    status: &str,
    conclusion: Option<&str>,
    started: Option<u32>,
    completed: Option<u32>,
) -> Value {
    json!({
        "__typename": "CheckRun",
        "name": name,
        "status": status,
        "conclusion": conclusion,
        "detailsUrl": format!("https://x.test/{name}/{}", started.map_or(-1, i64::from)),
        "startedAt": started.map(minute),
        "completedAt": completed.map(minute),
        "checkSuite": {"app": {"slug": "github-actions"}, "workflowRun": {"workflow": {"id": "W_ci", "name": "CI"}}},
    })
}

fn done(name: &str, conclusion: &str, started: u32, completed: u32) -> Value {
    run(
        name,
        "COMPLETED",
        Some(conclusion),
        Some(started),
        Some(completed),
    )
}

fn numbered(mut node: Value, database_id: u32) -> Value {
    node["databaseId"] = json!(database_id);
    node
}

fn from_app(name: &str, app: &str, conclusion: &str) -> Value {
    let mut node = done(name, conclusion, 0, 5);
    node["checkSuite"] = json!({"app": {"slug": app}, "workflowRun": null});
    node
}

fn status_context(context: &str, state: &str, created: u32) -> Value {
    json!({"__typename": "StatusContext", "context": context, "state": state, "targetUrl": null, "createdAt": minute(created)})
}

fn tone_of(nodes: &[Value]) -> Option<CheckTone> {
    summarize_checks(&latest_checks(nodes)).map(|s| s.tone)
}

#[test]
fn details_query_asks_for_what_picks_the_latest_check() {
    let query = details_query();
    for field in [
        "databaseId",
        "app { slug }",
        "startedAt",
        "completedAt",
        "createdAt",
        "workflowRun { workflow { id name } }",
    ] {
        assert!(query.contains(field), "details query lacks {field}");
    }
}

#[test]
fn superseded_check_runs_do_not_decide_the_pr() {
    let passed_after_failures = [
        done("build", "FAILURE", 0, 5),
        done("test", "CANCELLED", 0, 3),
        done("lint", "FAILURE", 0, 2),
        done("build", "SUCCESS", 10, 15),
        done("test", "SUCCESS", 10, 14),
        done("lint", "SUCCESS", 10, 12),
    ];
    let summary = summarize_checks(&latest_checks(&passed_after_failures)).expect("summary");
    assert_eq!(summary.text, "All checks have passed");
    assert_eq!(
        (summary.success, summary.failure, summary.pending),
        (3, 0, 0)
    );
    let names: Vec<String> = latest_checks(&passed_after_failures)
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["build", "test", "lint"]);
    let mut reversed = passed_after_failures.to_vec();
    reversed.reverse();
    assert_eq!(tone_of(&reversed), Some(CheckTone::Success));
    assert_eq!(
        tone_of(&[
            done("build", "SUCCESS", 0, 5),
            done("build", "FAILURE", 10, 15)
        ]),
        Some(CheckTone::Failure)
    );
    assert_eq!(
        tone_of(&[
            done("build", "FAILURE", 0, 5),
            run("build", "IN_PROGRESS", None, Some(10), None)
        ]),
        Some(CheckTone::Pending)
    );
    assert_eq!(
        tone_of(&[
            done("build", "FAILURE", 0, 5),
            run("build", "QUEUED", None, None, None)
        ]),
        Some(CheckTone::Pending)
    );
    assert_eq!(
        tone_of(&[
            done("build", "FAILURE", 0, 30),
            done("build", "SUCCESS", 10, 12)
        ]),
        Some(CheckTone::Success)
    );
    assert_eq!(
        tone_of(&[
            done("build", "FAILURE", 0, 5),
            done("test", "SUCCESS", 0, 5)
        ]),
        Some(CheckTone::Failure)
    );
    let mut other_workflow = done("build", "FAILURE", 0, 5);
    other_workflow["checkSuite"]["workflowRun"]["workflow"]["name"] = json!("Release");
    assert_eq!(
        latest_checks(&[other_workflow, done("build", "SUCCESS", 10, 15)]).len(),
        2
    );
    let mut same_name_other_file = done("build", "FAILURE", 0, 5);
    same_name_other_file["checkSuite"]["workflowRun"]["workflow"]["id"] = json!("W_nightly");
    assert_eq!(
        tone_of(&[same_name_other_file, done("build", "SUCCESS", 10, 15)]),
        Some(CheckTone::Failure)
    );
    assert_eq!(
        tone_of(&[
            status_context("ci/jenkins", "FAILURE", 0),
            status_context("ci/jenkins", "SUCCESS", 10)
        ]),
        Some(CheckTone::Success)
    );
    assert_eq!(
        tone_of(&[
            status_context("ci/jenkins", "SUCCESS", 10),
            status_context("ci/jenkins", "ERROR", 20)
        ]),
        Some(CheckTone::Failure)
    );
    assert_eq!(
        latest_checks(&[
            status_context("build", "FAILURE", 0),
            done("build", "SUCCESS", 10, 15)
        ])
        .len(),
        2
    );
    let tied = [
        done("build", "FAILURE", 10, 15),
        done("build", "SUCCESS", 10, 15),
    ];
    assert_eq!(latest_checks(&tied)[0].state, CheckState::Success);
    assert_eq!(
        tone_of(&[
            from_app("deploy", "circleci", "FAILURE"),
            from_app("deploy", "buildkite", "SUCCESS")
        ]),
        Some(CheckTone::Failure)
    );
    assert_eq!(
        tone_of(&[
            from_app("deploy", "circleci", "FAILURE"),
            numbered(from_app("deploy", "circleci", "SUCCESS"), 9)
        ]),
        Some(CheckTone::Success)
    );
    let stuck_queue = [
        numbered(run("build", "QUEUED", None, None, None), 1),
        numbered(done("build", "FAILURE", 10, 15), 2),
    ];
    assert_eq!(tone_of(&stuck_queue), Some(CheckTone::Failure));
    assert_eq!(
        tone_of(&[stuck_queue[1].clone(), stuck_queue[0].clone()]),
        Some(CheckTone::Failure)
    );
    assert_eq!(
        tone_of(&[
            numbered(done("build", "FAILURE", 30, 35), 1),
            numbered(done("build", "SUCCESS", 10, 15), 2)
        ]),
        Some(CheckTone::Success)
    );
    let undated = [
        run("build", "COMPLETED", Some("FAILURE"), None, None),
        done("build", "SUCCESS", 10, 15),
    ];
    assert_eq!(tone_of(&undated), Some(CheckTone::Success));
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for rest in permutations(n - 1) {
        for at in 0..=rest.len() {
            let mut p = rest.clone();
            p.insert(at, n - 1);
            out.push(p);
        }
    }
    out
}

#[test]
fn the_newest_run_of_every_check_decides_in_every_order() {
    let finished = ["SUCCESS", "FAILURE", "CANCELLED", "TIMED_OUT", "SKIPPED"];
    let older: Vec<(&str, Option<&str>, u32)> = finished
        .iter()
        .flat_map(|c| [1, 25].map(move |d| ("COMPLETED", Some(*c), d)))
        .chain([("IN_PROGRESS", None, 0)])
        .collect();
    let newest: Vec<(&str, Option<&str>, u32)> =
        older.iter().copied().chain([("QUEUED", None, 0)]).collect();
    let mut walked = 0;
    for (numbered_runs, runs) in [false, true]
        .into_iter()
        .flat_map(|n| (1..=3u32).map(move |r| (n, r)))
    {
        let node = |generation: u32, (status, conclusion, duration): (&str, Option<&str>, u32)| {
            let queued = status == "QUEUED";
            let started = (!queued).then_some(generation * 10);
            let completed = conclusion.map(|_| generation * 10 + duration);
            let node = run("build", status, conclusion, started, completed);
            if numbered_runs {
                numbered(node, 100 + generation)
            } else {
                node
            }
        };
        let mut histories: Vec<Vec<(&str, Option<&str>, u32)>> = vec![Vec::new()];
        for generation in 0..runs {
            let choices = if numbered_runs || generation + 1 == runs {
                &newest
            } else {
                &older
            };
            histories = histories
                .into_iter()
                .flat_map(|h| {
                    choices.iter().map(move |c| {
                        let mut h = h.clone();
                        h.push(*c);
                        h
                    })
                })
                .collect();
        }
        for history in histories {
            let nodes: Vec<Value> = history
                .iter()
                .enumerate()
                .map(|(generation, r)| node(generation as u32, *r))
                .collect();
            let expected = vec![latest_checks(&nodes[nodes.len() - 1..])[0].clone()];
            let sibling = done("lint", "SUCCESS", 0, 1);
            for order in permutations(nodes.len()) {
                let mut shuffled: Vec<Value> = order.iter().map(|i| nodes[*i].clone()).collect();
                assert_eq!(
                    latest_checks(&shuffled),
                    expected,
                    "{history:?} in {order:?}"
                );
                shuffled.push(sibling.clone());
                let both = latest_checks(&shuffled);
                assert_eq!(both.len(), 2);
                assert_eq!(both[0], expected[0]);
                assert_eq!(
                    summarize_checks(&both).map(|s| s.tone == CheckTone::Failure),
                    Some(expected[0].state == CheckState::Failure)
                );
                walked += 1;
            }
        }
    }
    assert!(walked > 19_000, "walked only {walked} histories");
}

#[test]
fn github_fixture_maps_like_the_old_app() {
    let github = fixture("github.json");
    let authored = json!({"data": {"search": {"nodes": github["data"]["authored"]["nodes"]}}});
    let review = json!({"data": {"search": {"nodes": github["data"]["review"]["nodes"]}}});
    let direct = json!({"data": {"search": {"nodes": github["data"]["direct"]["nodes"]}}});
    let listing = listing_of(&authored, &review, &direct);
    let sections = sectioned(&listing, true, true);
    assert!(!sections.is_empty());
    let raw = &github["data"]["authored"]["nodes"][0];
    let mapped = pr_item(raw, Some(PullRequestSection::Authored)).expect("a pr");
    assert_eq!(mapped.id, "github:PR_101");
    assert_eq!(mapped.subtitle, "acme/browser #101");
    let checks = &mapped.pr.as_ref().expect("pr info").checks;
    assert_eq!(checks.len(), 3);
    assert_eq!(
        summarize_checks(checks).map(|s| s.text),
        Some("All checks have passed".into())
    );
    assert!(mapped.updated_at > 0);
    let ids = vec!["PR_101".to_owned()];
    assert_eq!(
        detail_nodes(&ids, &json!({"data": {"nodes": [raw]}})).map(|n| n.len()),
        Ok(1)
    );
    assert!(detail_nodes(&ids, &json!({"data": {"nodes": [null]}})).is_err());
}

#[test]
fn document_fixtures_map() {
    let notion = fixture("notion-search.json");
    let users = fixture("notion-users.json");
    let items = map_notion(&notion, Some(&users), Some("Acme"));
    assert_eq!(items[0].title, "Q4 Roadmap");
    assert_eq!(items[0].icon.as_deref(), Some("🗺️"));
    assert_eq!(items[0].subtitle, "Acme");
    let drive = fixture("drive-files.json");
    let items = map_drive(&drive);
    assert_eq!(items[0].subtitle, "Document");
    assert_eq!(
        items[0].doc.as_ref().and_then(|d| d.edited_by.as_deref()),
        Some("Mira Chen")
    );
    let confluence = fixture("confluence-search.json");
    let items = map_confluence(&confluence, "https://acme.atlassian.net");
    assert_eq!(items[0].subtitle, "Engineering");
    assert!(
        items[0]
            .url
            .starts_with("https://acme.atlassian.net/wiki/spaces/ENG")
    );
    let bb = map_bitbucket(&json!({"id": 7, "title": "Fix", "updated_on": "2026-01-01T00:00:00Z", "comment_count": 2, "author": {"display_name": "Ann"}, "source": {"branch": {"name": "fix"}}, "destination": {"branch": {"name": "main"}, "repository": {"full_name": "acme/app"}}, "links": {"html": {"href": "https://bitbucket.org/acme/app/pull-requests/7"}}, "participants": [{"role": "REVIEWER", "state": "approved"}]}), None).expect("bitbucket");
    assert_eq!(bb.id, "bitbucket:acme/app#7");
    assert_eq!(bb.pr.and_then(|p| p.review), Some(ReviewState::Approved));
}

#[test]
fn status_and_error_copy() {
    let mut s = LiveState::default();
    let f = s.create_folder("lf".into(), "p", LiveFolderKind::Documents, None, 0);
    assert_eq!(s.status_text(&f, 0, None), "Loading…");
    s.set_status(&f, |st| {
        st.state = FolderState::Idle;
        st.last_fetch = Some(0);
    });
    assert_eq!(s.status_text(&f, 30_000, None), "Updated just now");
    assert_eq!(s.status_text(&f, 5 * 60_000, None), "Updated 5 min ago");
    assert_eq!(s.status_text(&f, 125 * 60_000, None), "Updated 2 hr ago");
    assert_eq!(
        error_text(
            LiveErrorKind::RateLimited,
            LiveSourceId::Github,
            0,
            Some(60_000)
        ),
        "GitHub rate limit reached. Updating again in a minute."
    );
    assert_eq!(
        error_text(LiveErrorKind::NotConfigured, LiveSourceId::Gdrive, 0, None),
        "Connect Google Drive in Settings"
    );
    assert_eq!(
        parse_rfc3339("2026-09-25T09:00:00Z"),
        Some(1_790_326_800_000)
    );
    assert_eq!(
        parse_rfc3339("2026-09-25T11:00:00+02:00"),
        Some(1_790_326_800_000)
    );
}

#[test]
fn removing_a_folder_drops_its_state() {
    let mut s = LiveState::default();
    let f = s.create_folder("lf".into(), "p", LiveFolderKind::PullRequests, None, 0);
    s.mark_unread(&f, "x");
    s.toggle_stack("stack:a");
    s.remove_folder(&f);
    assert!(s.folders.is_empty() && s.unread.is_empty() && s.folder_order.is_empty());
    assert!(!s.arrange_folders(&[]));
}

#[test]
fn folder_after_keeps_missing_null_and_string_apart() {
    let base = json!({"id": "f", "profileId": "p", "kind": "documents", "name": "D"});
    let read = |extra: Value| -> LiveFolder {
        let mut v = base.clone();
        if let (Some(obj), Value::Object(more)) = (v.as_object_mut(), extra) {
            obj.extend(more);
        }
        serde_json::from_value(v).expect("folder")
    };
    let missing = read(json!({}));
    let top = read(json!({"after": null}));
    let after = read(json!({"after": "lf-2"}));
    assert_eq!(missing.after, None);
    assert_eq!(top.after, Some(None));
    assert_eq!(after.after, Some(Some("lf-2".to_owned())));
    let written = |f: &LiveFolder| serde_json::to_value(f).expect("json");
    assert!(written(&missing).get("after").is_none());
    assert_eq!(written(&top)["after"], Value::Null);
    assert_eq!(written(&after)["after"], "lf-2");
    let round: LiveFolder = serde_json::from_value(written(&top)).expect("round");
    assert_eq!(round.after, Some(None));
}

#[test]
fn github_session_toggle_and_status_recording() {
    let mut s = LiveState::default();
    assert!(!s.github_session_off);
    assert!(s.apply_local(&LiveCommand::SetGithubSession { on: false }, 0));
    assert!(s.github_session_off);
    s.apply_local(&LiveCommand::SetGithubSession { on: true }, 0);
    assert!(!s.github_session_off);
    s.record_github_session(
        "p",
        Some(GithubSessionStatus::SignedIn {
            login: "octo".into(),
        }),
    );
    assert_eq!(
        s.github_sessions.get("p"),
        Some(&GithubSessionStatus::SignedIn {
            login: "octo".into()
        })
    );
    s.record_github_session("p", Some(GithubSessionStatus::SignedOut));
    assert_eq!(
        s.github_sessions.get("p"),
        Some(&GithubSessionStatus::SignedOut)
    );
    s.record_github_session("p", None);
    assert!(!s.github_sessions.contains_key("p"));
    let saved = s.saved();
    assert!(saved.get("githubSessions").is_none());
}

#[test]
fn github_counts_as_connected_without_a_token_when_the_session_is_on() {
    let mut s = LiveState::default();
    assert_eq!(
        s.connected_sources(LiveFolderKind::PullRequests),
        vec![LiveSourceId::Github]
    );
    s.github_session_off = true;
    assert!(s.connected_sources(LiveFolderKind::PullRequests).is_empty());
    s.github_session_off = false;
    s.set_account(
        LiveSourceId::Github,
        Some(LiveAccount {
            login: "octo".into(),
            name: None,
            avatar: None,
            connected_at: 1,
        }),
    );
    assert_eq!(
        s.connected_sources(LiveFolderKind::PullRequests),
        vec![LiveSourceId::Github]
    );
}

fn authored_by(item: LiveItem, author: &str, draft: bool) -> LiveItem {
    let mut item = item;
    if let Some(pr) = item.pr.as_mut() {
        pr.author = author.into();
        pr.draft = draft;
    }
    item
}

#[test]
fn a_query_lists_what_github_search_would() {
    let mine = pr("mine", "acme/one", "a", "main", 1);
    let draft = authored_by(pr("draft", "acme/two", "b", "main", 2), "me", true);
    let review = LiveItem {
        section: Some(PullRequestSection::Review),
        ..authored_by(pr("review", "Other/three", "c", "main", 3), "Sam", false)
    };
    let items = [mine, draft, review];
    let listed = |text: &str| -> Vec<&str> {
        let query = PullRequestQuery::parse(text).expect(text);
        items
            .iter()
            .filter(|it| query.lists(it))
            .map(|it| it.id.as_str())
            .collect()
    };
    assert_eq!(listed(""), ["mine", "draft", "review"]);
    assert_eq!(listed("draft:false"), ["mine", "review"]);
    assert_eq!(listed("-draft:true"), ["mine", "review"]);
    assert_eq!(listed("draft:true"), ["draft"]);
    assert_eq!(listed("org:ACME"), ["mine", "draft"]);
    assert_eq!(listed("user:other"), ["review"]);
    assert_eq!(
        listed("repo:acme/two repo:other/three"),
        ["draft", "review"]
    );
    assert_eq!(listed("org:other repo:acme/one"), ["mine", "review"]);
    assert_eq!(listed("org:acme -repo:acme/two"), ["mine"]);
    assert_eq!(listed("org:acme draft:false"), ["mine"]);
    assert_eq!(listed("author:sam"), ["review"]);
    assert_eq!(listed("-author:@me"), ["review"]);
    assert_eq!(listed("org:nobody"), Vec::<&str>::new());
}

#[test]
fn a_query_names_the_term_it_cannot_read() {
    for (text, term) in [
        ("draft:false label:bug", "label:bug"),
        ("-label:bug", "-label:bug"),
        ("crash", "crash"),
        ("draft:maybe", "draft:maybe"),
        ("org:", "org:"),
        ("org:acme/one", "org:acme/one"),
        ("repo:acme", "repo:acme"),
        ("repo:/one", "repo:/one"),
        ("-", "-"),
    ] {
        assert_eq!(
            PullRequestQuery::parse(text),
            Err(UnknownTerm(term.to_owned())),
            "{text}"
        );
    }
}

#[test]
fn setting_a_query_takes_unlisted_items_out_without_completing_them() {
    let mut s = LiveState::default();
    let f = s.create_folder("lf".into(), "p", LiveFolderKind::PullRequests, None, 0);
    let ready = pr("ready", "acme/one", "a", "main", 1);
    let draft = authored_by(pr("draft", "acme/one", "b", "main", 2), "me", true);
    let parked = authored_by(pr("parked", "acme/one", "c", "main", 3), "me", true);
    s.items
        .insert(f.clone(), vec![ready.clone(), draft, parked.clone()]);
    s.unread
        .insert(f.clone(), vec!["ready".into(), "draft".into()]);
    s.hide_items(&f, vec![parked]);
    s.set_query(&f, " draft:false ");
    assert_eq!(s.folders[&f].query, "draft:false");
    assert_eq!(s.items[&f], vec![ready.clone()]);
    assert_eq!(s.unread[&f], vec!["ready".to_owned()]);
    assert!(s.completed.get(&f).is_none_or(Vec::is_empty));
    s.unhide(&f);
    assert_eq!(s.items[&f], vec![ready]);
}

#[test]
fn a_saved_query_loads_back_and_an_unreadable_one_hides_nothing() {
    let load = |folder: Value| -> LiveFolder { serde_json::from_value(folder).expect("folder") };
    let plain = json!({"id": "lf", "profileId": "p", "kind": "pullRequests", "name": "PRs"});
    let without = load(plain.clone());
    assert_eq!(without.query, "");
    assert!(
        serde_json::to_value(&without)
            .expect("saved")
            .get("query")
            .is_none()
    );
    let mut asked = plain;
    asked["query"] = json!("org:other");
    let item = pr("a", "acme/one", "x", "main", 1);
    let folder = load(asked.clone());
    assert_eq!(
        serde_json::to_value(&folder).expect("saved")["query"],
        "org:other"
    );
    assert!(!folder.shown()(&item));
    asked["query"] = json!("from-a-newer:version");
    assert!(load(asked).shown()(&item));
}

#[test]
fn a_long_query_checks_each_term_once() {
    let text = (0..40_000)
        .map(|n| format!("org:o{n}"))
        .chain(["org:acme".to_owned(), "draft:false".to_owned()])
        .collect::<Vec<_>>()
        .join(" ");
    let query = PullRequestQuery::parse(&text).expect("query");
    let item = pr("a", "acme/one", "x", "main", 1);
    let started = std::time::Instant::now();
    assert!(query.lists(&item));
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
}
