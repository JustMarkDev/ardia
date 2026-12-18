use super::{
    Bisect, Finish, NSError, NSString, Rc, RcBlock, RefCell, RejectedUserFilters, Retained,
    WKContentRuleList, WKContentRuleListStore, finish_loading, store, user_filters, with,
};
use ardia_content_rules::{CHECK_PREFIX, packer::NetworkRule};

fn reject_user(digest: String, error: String, rules: Vec<String>) {
    let rejected = RejectedUserFilters {
        digest,
        error,
        rules: Some(rules),
    };
    let base = with(|b| {
        b.user_edited = true;
        b.rejected_user = Some(rejected.clone());
        b.base.clone()
    });
    if let Some(base) = base {
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(&base);
            if let Ok(data) = serde_json::to_vec(&rejected) {
                let _ = std::fs::write(base.join("user-filters-rejected.json"), data);
            }
        });
    }
}

pub(super) fn isolate_uncompiled(rules: Vec<NetworkRule>, error: String, wanted: String) {
    let Some(store) = store() else {
        finish_loading(wanted, None);
        return;
    };
    let digest = with(|b| b.user.digest.clone());
    let earlier: Vec<String> = with(|b| {
        b.rejected_user
            .as_ref()
            .filter(|r| r.digest == digest)
            .and_then(|r| r.rules.clone())
            .unwrap_or_default()
    });
    let search = Rc::new(RefCell::new(Bisect::new(rules.len())));
    let checks = Rc::new(RefCell::new(0usize));
    let rules = Rc::new(rules);
    fn step(
        store: Retained<WKContentRuleListStore>,
        search: Rc<RefCell<Bisect>>,
        checks: Rc<RefCell<usize>>,
        rules: Rc<Vec<NetworkRule>>,
        finish: Finish,
    ) {
        let Some(range) = search.borrow().next() else {
            let done = search.borrow().clone();
            let count = *checks.borrow();
            return finish(&done, count);
        };
        *checks.borrow_mut() += 1;
        let identifier = format!("{}{}", CHECK_PREFIX, checks.borrow());
        let json = format!(
            "[{}]",
            rules[range.clone()]
                .iter()
                .map(|r| r.json.as_str())
                .collect::<Vec<_>>()
                .join(",")
        );
        let keep = store.clone();
        let compiling = identifier.clone();
        let next_checks = checks;
        let handler = RcBlock::new(move |list: *mut WKContentRuleList, _: *mut NSError| {
            let compiled = !list.is_null();
            let done = RcBlock::new(|_: *mut NSError| {});
            unsafe {
                keep.removeContentRuleListForIdentifier_completionHandler(
                    Some(&NSString::from_str(&identifier)),
                    Some(&done),
                )
            };
            search.borrow_mut().record(range.clone(), compiled);
            step(
                keep.clone(),
                search.clone(),
                next_checks.clone(),
                rules.clone(),
                finish.clone(),
            );
        });
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(&NSString::from_str(&compiling)),
                Some(&NSString::from_str(&json)),
                Some(&handler),
            )
        };
    }
    let finish_rules = rules.clone();
    let finish: Finish = Rc::new(move |search: &Bisect, checks: usize| {
        let found: Vec<String> = search
            .rejected()
            .into_iter()
            .filter_map(|i| finish_rules.get(i).map(|r| r.json.clone()))
            .collect();
        let dropped = if found.is_empty() {
            finish_rules.iter().map(|r| r.json.clone()).collect()
        } else {
            found
        };
        log::info!(
            "[blocker] {} of {} user filters didn't compile ({checks} checks)",
            dropped.len(),
            finish_rules.len()
        );
        if with(|b| b.user.digest != digest) {
            finish_loading(wanted.clone(), None);
            return;
        }
        let mut all = earlier.clone();
        all.extend(dropped);
        reject_user(digest.clone(), error.clone(), all);
        with(|b| {
            b.last_error = Some(
                user_filters::rejection_message(&b.user, b.rejected_user.as_ref())
                    .unwrap_or_else(|| error.clone()),
            )
        });
        finish_loading(wanted.clone(), None);
    });
    step(store, search, checks, rules, finish);
}
