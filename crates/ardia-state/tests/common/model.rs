use stateright::{Checker, CheckerBuilder, Model};
use std::fmt::Debug;
use std::hash::Hash;

pub fn explore<M>(builder: CheckerBuilder<M>, max_visits: usize) -> impl Checker<M>
where
    M: Model + Send + Sync + 'static,
    M::State: Debug + Hash + Send + Sync + Clone + PartialEq + 'static,
    M::Action: Debug + Clone + PartialEq,
{
    let checker = builder
        .target_state_count(max_visits + 1)
        .spawn_bfs()
        .join();
    let visits = checker.state_count();
    assert!(
        visits <= max_visits,
        "model exceeded {max_visits} visits ({visits} visits, {} distinct states)",
        checker.unique_state_count()
    );
    assert!(checker.is_done());
    checker.assert_properties();
    checker
}
