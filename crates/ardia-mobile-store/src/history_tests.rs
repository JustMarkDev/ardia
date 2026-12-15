use std::collections::BTreeMap;

use proptest::prelude::*;

use super::*;

fn store_of(visits: &[(u8, bool, i64)]) -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::schema::migrate(&mut conn).unwrap();
    let tx = conn.transaction().unwrap();
    for (n, (page, titled, at)) in visits.iter().enumerate() {
        let title = if *titled {
            format!("Title {n}")
        } else {
            String::new()
        };
        record(
            &tx,
            &VisitInput {
                url: format!("https://p{page}.example/"),
                title,
                transition: Transition::Link,
                space_id: None,
                visited_ms: *at,
                is_private: false,
            },
        )
        .unwrap();
    }
    tx.commit().unwrap();
    conn
}

fn expected(conn: &Connection, limit: usize) -> Vec<HistoryRow> {
    let mut by_url: BTreeMap<String, HistoryRow> = BTreeMap::new();
    for visit in newest(conn, u32::MAX).unwrap() {
        let row = by_url.entry(visit.url.clone()).or_insert(HistoryRow {
            url: visit.url.clone(),
            title: String::new(),
            visits: 0,
            last_visit_ms: visit.visited_ms,
        });
        row.visits += 1;
        if row.title.is_empty() {
            row.title.clone_from(&visit.title);
        }
    }
    let mut rows: Vec<HistoryRow> = by_url.into_values().collect();
    rows.sort_by(|a, b| {
        b.last_visit_ms
            .cmp(&a.last_visit_ms)
            .then_with(|| a.url.cmp(&b.url))
    });
    rows.truncate(limit);
    rows
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn the_sql_summary_matches_a_walk_over_every_visit(
        visits in prop::collection::vec((0u8..24, any::<bool>(), 0i64..40), 0..120),
        limit in 0u32..30,
    ) {
        let conn = store_of(&visits);
        let all = expected(&conn, usize::MAX);
        prop_assert_eq!(summary(&conn, limit).unwrap(), expected(&conn, limit as usize));
        prop_assert_eq!(summary_by_scan(&conn, limit).unwrap(), expected(&conn, limit as usize));
        prop_assert_eq!(summary_by_seek(&conn, limit).unwrap(), expected(&conn, limit as usize));
        for row in &all {
            prop_assert_eq!(summary_of(&conn, &row.url).unwrap(), Some(row.clone()));
        }
        prop_assert_eq!(summary_of(&conn, "https://missing.example/").unwrap(), None);
    }
}

fn visit_at(id: i64, url: &str, title: &str, visited_ms: i64) -> Visit {
    Visit {
        id,
        url: url.to_owned(),
        title: title.to_owned(),
        visited_ms,
        space_id: None,
        transition: Transition::Link,
    }
}

fn store_with(visits: &[Visit]) -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::schema::migrate(&mut conn).unwrap();
    let tx = conn.transaction().unwrap();
    for visit in visits {
        insert_visit(&tx, visit).unwrap();
    }
    tx.commit().unwrap();
    conn
}

fn every_summary(conn: &Connection, limit: u32) -> [Vec<HistoryRow>; 3] {
    [
        summary(conn, limit).unwrap(),
        summary_by_scan(conn, limit.min(SUMMARY_LIMIT)).unwrap(),
        summary_by_seek(conn, limit.min(SUMMARY_LIMIT)).unwrap(),
    ]
}

#[test]
fn an_empty_newest_title_falls_back_to_the_newest_non_empty_one() {
    let url = "https://a.example/";
    let conn = store_with(&[
        visit_at(1, url, "Oldest", 10),
        visit_at(2, url, "Newer", 20),
        visit_at(3, url, "", 30),
    ]);
    let row = HistoryRow {
        url: url.to_owned(),
        title: "Newer".to_owned(),
        visits: 3,
        last_visit_ms: 30,
    };
    for rows in every_summary(&conn, 10) {
        assert_eq!(rows, vec![row.clone()]);
    }
    assert_eq!(summary_of(&conn, url).unwrap(), Some(row));
}

#[test]
fn equal_visit_times_take_the_title_of_the_highest_id() {
    let url = "https://tie.example/";
    let conn = store_with(&[
        visit_at(9, url, "Highest id", 50),
        visit_at(4, url, "Lower id", 50),
        visit_at(7, url, "Older", 40),
    ]);
    for rows in every_summary(&conn, 10) {
        assert_eq!(rows[0].title, "Highest id");
        assert_eq!(rows[0].visits, 3);
    }
    assert_eq!(summary_of(&conn, url).unwrap().unwrap().title, "Highest id");
}

#[test]
fn pages_without_any_title_report_an_empty_title() {
    let url = "https://untitled.example/";
    let conn = store_with(&[visit_at(1, url, "", 5), visit_at(2, url, "", 6)]);
    for rows in every_summary(&conn, 10) {
        assert_eq!(rows[0].title, "");
        assert_eq!(rows[0].visits, 2);
        assert_eq!(rows[0].last_visit_ms, 6);
    }
    assert_eq!(summary_of(&conn, url).unwrap().unwrap().title, "");
}

#[test]
fn equal_last_visits_order_by_url_and_limits_clamp_to_the_summary_limit() {
    let pages = SUMMARY_LIMIT + 7;
    let visits: Vec<Visit> = (0..pages)
        .map(|n| {
            visit_at(
                i64::from(n) + 1,
                &format!("https://p{n:05}.example/"),
                &format!("Page {n}"),
                i64::from(n / 3),
            )
        })
        .collect();
    let conn = store_with(&visits);
    let all = expected(&conn, usize::MAX);
    for limit in [
        0,
        1,
        2,
        3,
        400,
        MOST_SEEKED_SUMMARY,
        MOST_SEEKED_SUMMARY + 1,
        SUMMARY_LIMIT,
    ] {
        let wanted = all[..usize::try_from(limit).unwrap()].to_vec();
        for rows in every_summary(&conn, limit) {
            assert_eq!(rows, wanted);
        }
    }
    let clamped = all[..usize::try_from(SUMMARY_LIMIT).unwrap()].to_vec();
    for limit in [SUMMARY_LIMIT + 1, u32::MAX] {
        for rows in every_summary(&conn, limit) {
            assert_eq!(rows, clamped);
        }
    }
}
