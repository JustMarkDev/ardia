use crate::settings::data::whats_sent_groups;

#[test]
fn whats_sent_says_only_visible_stutters_are_reported_at_most_six_a_minute() {
    let groups = whats_sent_groups();
    let speed = groups
        .iter()
        .find(|(title, _)| *title == "Speed")
        .expect("the Speed group")
        .1;
    for terms in [
        &[
            "4 or more screen refreshes",
            "refreshes missed so far",
            "at most six a minute",
        ][..],
        &[
            "slow frame that took 33 ms or more",
            "at most six a minute",
            "next one says how many",
        ],
    ] {
        assert!(
            speed
                .iter()
                .any(|line| terms.iter().all(|term| line.contains(*term))),
            "missing disclosure for {terms:?}"
        );
    }
}
