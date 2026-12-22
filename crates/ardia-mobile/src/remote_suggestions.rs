use ardia_omnibox::engines::parse_remote_suggestions;
use ardia_omnibox::safety::{LONGEST_QUERY, clamp_text};

use crate::omnibox::{Omnibox, RemoteSite, RemoteSuggestions};

const LONGEST_REMOTE_BODY: usize = 256 * 1024;
pub(crate) const MOST_REMOTE: usize = 20;

#[uniffi::export]
impl Omnibox {
    #[must_use]
    pub fn parse_remote(&self, body: Vec<u8>) -> RemoteSuggestions {
        if body.len() > LONGEST_REMOTE_BODY {
            return RemoteSuggestions {
                queries: Vec::new(),
                sites: Vec::new(),
            };
        }
        let text = String::from_utf8_lossy(&body);
        let parsed = parse_remote_suggestions(&text);
        RemoteSuggestions {
            queries: parsed
                .queries
                .into_iter()
                .take(MOST_REMOTE)
                .map(|query| clamp_text(&query, LONGEST_QUERY))
                .collect(),
            sites: parsed
                .sites
                .into_iter()
                .filter(|(url, _)| ardia_omnibox::safety::is_clean_url(url))
                .take(MOST_REMOTE)
                .map(|(url, title)| RemoteSite {
                    url,
                    title: ardia_omnibox::safety::clean_title(&title),
                })
                .collect(),
        }
    }
}
