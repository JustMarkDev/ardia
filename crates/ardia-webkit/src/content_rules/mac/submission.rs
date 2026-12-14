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

type Submission = Box<dyn FnOnce()>;

fn next_submission(job: Submission) {
    assert!(MainThreadMarker::new().is_some());
    let job = SendBox(job);
    on_main(move || {
        let job = job;
        job.0();
    });
}

pub(super) fn submit_lists(encoded: Vec<String>, submit: impl Fn(usize, &str) + 'static) {
    submit_next(encoded.into_iter().enumerate(), submit, next_submission);
}

fn submit_next(
    mut lists: impl ExactSizeIterator<Item = (usize, String)> + 'static,
    submit: impl Fn(usize, &str) + 'static,
    enqueue: fn(Submission),
) {
    if let Some((index, json)) = lists.next() {
        submit(index, &json);
        if lists.len() != 0 {
            enqueue(Box::new(move || submit_next(lists, submit, enqueue)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_lists_submits_one_list_per_main_turn() {
        thread_local! {
            static NEXT: RefCell<Option<Submission>> = const { RefCell::new(None) };
        }
        let encoded = vec!["one".to_string(), "two".to_string(), "three".to_string()];
        let submitted = Rc::new(RefCell::new(Vec::new()));
        let output = submitted.clone();
        submit_next(
            encoded.clone().into_iter().enumerate(),
            move |index, json| {
                assert_eq!(output.borrow().len(), index);
                output.borrow_mut().push(json.to_owned());
            },
            |job| NEXT.with(|slot| assert!(slot.replace(Some(job)).is_none())),
        );
        for count in 1..encoded.len() {
            assert_eq!(*submitted.borrow(), encoded[..count]);
            NEXT.with(|slot| slot.take().expect("queued list"))();
        }
        assert_eq!(*submitted.borrow(), encoded);
        assert!(NEXT.with(|slot| slot.take()).is_none());
    }
}
