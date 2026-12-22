use super::QueuedRecords;

#[derive(Clone, Copy, Debug)]
enum Step {
    Settle,
    Hold,
    Release,
}

fn walk(steps: &mut Vec<Step>, links: usize, holds_left: usize, held: usize, seen: &mut usize) {
    if links == 0 && held == 0 {
        *seen += 1;
        check(steps);
        return;
    }
    if links > 0 {
        steps.push(Step::Settle);
        walk(steps, links - 1, holds_left, held, seen);
        steps.pop();
        if holds_left > 0 {
            steps.push(Step::Hold);
            walk(steps, links, holds_left - 1, held + 1, seen);
            steps.pop();
        }
    }
    if held > 0 {
        steps.push(Step::Release);
        walk(steps, links, holds_left, held - 1, seen);
        steps.pop();
    }
}

fn check(steps: &[Step]) {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().canonicalize().unwrap().join("record");
    std::fs::write(&file, "links").unwrap();
    let records = QueuedRecords::default();
    let links = steps.iter().filter(|s| matches!(s, Step::Settle)).count();
    records.add(1, file.clone(), links);
    for (at, step) in steps.iter().enumerate() {
        assert!(file.exists(), "{steps:?} lost its record before step {at}");
        assert!(records.is_opening(&file));
        match step {
            Step::Settle => records.link_settled(1),
            Step::Hold => records.hold(1),
            Step::Release => records.release(1),
        }
    }
    assert!(!records.is_opening(&file), "{steps:?} never finished");
    assert_eq!(file.exists(), cfg!(windows), "{steps:?} left its record");
}

#[test]
fn a_record_stays_until_its_last_link_opened_in_every_order() {
    let mut seen = 0;
    for links in 1..=3 {
        walk(&mut Vec::new(), links, 2, 0, &mut seen);
    }
    assert!(seen > 50, "only {seen} orders were walked");
}

#[cfg(unix)]
#[path = "crash_tests.rs"]
mod crash_tests;
