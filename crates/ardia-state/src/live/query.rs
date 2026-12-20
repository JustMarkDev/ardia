use std::collections::HashSet;

use super::{
    LiveFolder, LiveItem, LiveState, MAX_KNOWN, PullRequestInfo, PullRequestSection, order_items,
    repo_key,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Term {
    Draft(bool),
    Owner(String),
    Repo(String),
    Me,
    Author(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullRequestQuery {
    wanted: Vec<Term>,
    unwanted: Vec<Term>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownTerm(pub String);

#[derive(PartialEq, Eq)]
enum Subject {
    Draft,
    Place,
    Author,
}

impl Term {
    fn parse(text: &str) -> Option<Term> {
        let (name, value) = text.split_once(':')?;
        let value = value.trim_matches('"');
        if value.is_empty() {
            return None;
        }
        match name.to_ascii_lowercase().as_str() {
            "draft" => value.to_ascii_lowercase().parse().ok().map(Term::Draft),
            "org" | "user" => (!value.contains('/')).then(|| Term::Owner(value.to_owned())),
            "repo" => value
                .split_once('/')
                .filter(|(owner, name)| !owner.is_empty() && !name.is_empty())
                .map(|_| Term::Repo(value.to_owned())),
            "author" if value.eq_ignore_ascii_case("@me") => Some(Term::Me),
            "author" => Some(Term::Author(value.to_owned())),
            _ => None,
        }
    }

    fn subject(&self) -> Subject {
        match self {
            Term::Draft(_) => Subject::Draft,
            Term::Owner(_) | Term::Repo(_) => Subject::Place,
            Term::Me | Term::Author(_) => Subject::Author,
        }
    }

    fn matches(&self, item: &LiveItem, pr: &PullRequestInfo) -> bool {
        match self {
            Term::Draft(draft) => pr.draft == *draft,
            Term::Owner(owner) => pr
                .repo
                .split_once('/')
                .is_some_and(|(of, _)| of.eq_ignore_ascii_case(owner)),
            Term::Repo(repo) => pr.repo.eq_ignore_ascii_case(repo),
            Term::Me => item.section_or_authored() == PullRequestSection::Authored,
            Term::Author(author) => pr.author.eq_ignore_ascii_case(author),
        }
    }
}

impl PullRequestQuery {
    pub fn parse(text: &str) -> Result<Self, UnknownTerm> {
        let mut query = PullRequestQuery::default();
        for word in text.split_whitespace() {
            let (terms, term) = match word.strip_prefix('-') {
                Some(rest) => (&mut query.unwanted, rest),
                None => (&mut query.wanted, word),
            };
            terms.push(Term::parse(term).ok_or_else(|| UnknownTerm(word.to_owned()))?);
        }
        Ok(query)
    }

    pub fn lists(&self, item: &LiveItem) -> bool {
        let Some(pr) = item.pr.as_ref() else {
            return true;
        };
        let matches = |term: &Term| term.matches(item, pr);
        [Subject::Draft, Subject::Place, Subject::Author]
            .iter()
            .all(|subject| {
                let mut asked = self
                    .wanted
                    .iter()
                    .filter(|term| term.subject() == *subject)
                    .peekable();
                asked.peek().is_none() || asked.any(matches)
            })
            && !self.unwanted.iter().any(matches)
    }
}

impl LiveFolder {
    pub fn shown(&self) -> impl Fn(&LiveItem) -> bool + use<> {
        let hidden_repos = self.hidden_repos.clone();
        let query = PullRequestQuery::parse(&self.query).unwrap_or_default();
        move |it| repo_key(it).is_none_or(|repo| !hidden_repos.contains(&repo)) && query.lists(it)
    }
}

impl LiveState {
    pub fn set_query(&mut self, folder: &str, query: &str) {
        self.update_folder(folder, |f| f.query = query.trim().to_owned());
        let Some(f) = self.folders.get(folder) else {
            return;
        };
        let shown = f.shown();
        let items = self.items.get(folder).into_iter().flatten();
        let completed = self.completed.get(folder).into_iter().flatten();
        let ids: HashSet<String> = items
            .chain(completed.map(|c| &c.item))
            .filter(|it| !shown(it))
            .map(|it| it.id.clone())
            .collect();
        self.unlist(folder, &ids);
    }

    pub fn relist(&mut self, folder: &str, fetched: &[LiveItem]) {
        let Some(shown) = self.folders.get(folder).map(LiveFolder::shown) else {
            return;
        };
        let completed = self.completed.get(folder).into_iter().flatten();
        let mut present: HashSet<String> = [&self.items, &self.hidden, &self.repo_hidden]
            .into_iter()
            .filter_map(|map| map.get(folder))
            .flatten()
            .chain(completed.map(|c| &c.item))
            .map(|it| it.id.clone())
            .collect();
        let back: Vec<LiveItem> = fetched
            .iter()
            .filter(|it| shown(it) && present.insert(it.id.clone()))
            .cloned()
            .collect();
        if back.is_empty() {
            return;
        }
        let known = self.known.entry(folder.to_owned()).or_default();
        let fresh: Vec<String> = back
            .iter()
            .filter(|it| !known.contains(&it.id))
            .map(|it| it.id.clone())
            .collect();
        known.extend(fresh.iter().cloned());
        let skip = known.len().saturating_sub(MAX_KNOWN);
        known.drain(..skip);
        self.unread
            .entry(folder.to_owned())
            .or_default()
            .extend(fresh);
        let items = self.items.entry(folder.to_owned()).or_default();
        items.extend(back);
        order_items(items);
    }

    pub(super) fn unlist(&mut self, folder: &str, ids: &HashSet<String>) {
        if let Some(items) = self.items.get_mut(folder) {
            items.retain(|it| !ids.contains(&it.id));
        }
        if let Some(unread) = self.unread.get_mut(folder) {
            unread.retain(|id| !ids.contains(id));
        }
        if let Some(completing) = self.completing.get_mut(folder) {
            completing.retain(|id| !ids.contains(id));
        }
        if let Some(completed) = self.completed.get_mut(folder) {
            completed.retain(|c| !ids.contains(&c.item.id));
        }
    }
}
