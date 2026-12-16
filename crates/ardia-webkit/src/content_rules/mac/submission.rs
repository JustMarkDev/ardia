use super::{
    HashMap, MainThreadMarker, Rc, RefCell, Retained, SendBox, WKContentRuleList, on_main,
};

pub(super) struct Gather {
    pub(super) found: HashMap<usize, Retained<WKContentRuleList>>,
    pub(super) left: usize,
    pub(super) failure: Option<String>,
}

impl Gather {
    pub(super) fn new(left: usize) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            found: HashMap::new(),
            left,
            failure: None,
        }))
    }
}

pub(super) type Submission = Box<dyn FnOnce()>;
type Submit = Rc<dyn Fn(usize, &str, Submission)>;

fn next_submission(job: Submission) {
    assert!(MainThreadMarker::new().is_some());
    let job = SendBox(job);
    on_main(move || {
        let job = job;
        job.0();
    });
}

pub(super) fn submit_lists(
    encoded: Vec<String>,
    submit: impl Fn(usize, &str, Submission) + 'static,
) {
    submit_next(
        encoded.into_iter().enumerate(),
        Rc::new(submit),
        next_submission,
    );
}

fn submit_next(
    mut lists: impl Iterator<Item = (usize, String)> + 'static,
    submit: Submit,
    enqueue: fn(Submission),
) {
    let Some((index, json)) = lists.next() else {
        return;
    };
    let again = submit.clone();
    let finished: Submission =
        Box::new(move || enqueue(Box::new(move || submit_next(lists, again, enqueue))));
    submit(index, &json, finished);
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static NEXT: RefCell<Option<Submission>> = const { RefCell::new(None) };
    }

    fn queue(job: Submission) {
        NEXT.with(|slot| assert!(slot.replace(Some(job)).is_none()));
    }

    fn run_queued() -> bool {
        NEXT.with(|slot| slot.take()).map(|job| job()).is_some()
    }

    #[test]
    fn compile_lists_wait_for_the_previous_list_and_a_main_turn() {
        let encoded = vec!["one".to_string(), "two".to_string(), "three".to_string()];
        let submitted = Rc::new(RefCell::new(Vec::new()));
        let compiling: Rc<RefCell<Option<Submission>>> = Rc::new(RefCell::new(None));
        let output = submitted.clone();
        let slot = compiling.clone();
        submit_next(
            encoded.clone().into_iter().enumerate(),
            Rc::new(move |index, json: &str, finished| {
                assert_eq!(output.borrow().len(), index);
                assert!(slot.replace(Some(finished)).is_none());
                output.borrow_mut().push(json.to_owned());
            }),
            queue,
        );
        for count in 1..=encoded.len() {
            assert_eq!(*submitted.borrow(), encoded[..count]);
            assert!(!run_queued());
            let finished = compiling.borrow_mut().take().expect("list compiling");
            finished();
            assert_eq!(submitted.borrow().len(), count);
            assert!(run_queued());
        }
        assert!(!run_queued());
        assert_eq!(*submitted.borrow(), encoded);
        assert!(compiling.borrow().is_none());
    }
}
