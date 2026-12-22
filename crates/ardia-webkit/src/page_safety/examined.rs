use super::security;

pub(super) struct Examined {
    errors: Vec<String>,
    print: Option<String>,
}

impl Examined {
    pub(super) fn of(trust: usize) -> Self {
        Self {
            errors: security::evaluate(trust),
            print: security::fingerprint(trust),
        }
    }

    pub(super) fn allowed(&self, excepted: impl FnOnce(&str, &[String]) -> bool) -> bool {
        !self.errors.is_empty()
            && self
                .print
                .as_deref()
                .is_some_and(|print| excepted(print, &self.errors))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_certificate_with_errors_and_a_matching_fingerprint_is_allowed() {
        let examined = |errors: &[&str], print: Option<&str>| Examined {
            errors: errors.iter().map(|error| (*error).to_owned()).collect(),
            print: print.map(str::to_owned),
        };
        let excepted = |print: &str, errors: &[String]| print == "AA" && errors == ["expired"];
        assert!(examined(&["expired"], Some("AA")).allowed(excepted));
        assert!(!examined(&["expired"], Some("BB")).allowed(excepted));
        assert!(!examined(&["invalid"], Some("AA")).allowed(excepted));
        let never = |_: &str, _: &[String]| panic!("no exception is looked up");
        assert!(!examined(&["expired"], None).allowed(never));
        assert!(!examined(&[], Some("AA")).allowed(never));
    }
}
