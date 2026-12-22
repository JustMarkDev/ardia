use std::error::Error;
use std::fmt;

use http_client::{Response, Url};
use reqwest::redirect::Policy;

pub const MAX_REDIRECTS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Downgrade,
    Scheme,
    TooMany,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refused::Downgrade => "the server redirected from HTTPS to HTTP, which isn't allowed",
            Refused::Scheme => "the server redirected to an address that isn't HTTP or HTTPS",
            Refused::TooMany => "the server redirected too many times",
        })
    }
}

impl Error for Refused {}

pub fn check(visited: &[Url], next: &Url) -> Result<(), Refused> {
    match next.scheme() {
        "https" => {}
        "http" if visited.iter().any(|url| url.scheme() == "https") => {
            return Err(Refused::Downgrade);
        }
        "http" => {}
        _ => return Err(Refused::Scheme),
    }
    if visited.len() > MAX_REDIRECTS {
        return Err(Refused::TooMany);
    }
    Ok(())
}

pub fn policy() -> Policy {
    Policy::custom(|attempt| match check(attempt.previous(), attempt.url()) {
        Ok(()) => attempt.follow(),
        Err(refused) => attempt.error(refused),
    })
}

pub fn refused(error: &reqwest::Error) -> Option<Refused> {
    error.source()?.downcast_ref::<Refused>().copied()
}

pub fn next_hop<T>(visited: &[Url], response: &Response<T>) -> Option<Url> {
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let location = response.headers().get("location")?.to_str().ok()?;
    let next = visited.last()?.join(location).ok()?;
    check(visited, &next).ok()?;
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(urls: &[&str]) -> Vec<Url> {
        urls.iter().map(|url| Url::parse(url).unwrap()).collect()
    }

    fn checked(visited: &[&str], next: &str) -> Result<(), Refused> {
        check(&chain(visited), &Url::parse(next).unwrap())
    }

    #[test]
    fn a_chain_that_reached_https_never_returns_to_http() {
        assert_eq!(checked(&["https://a.test"], "https://b.test"), Ok(()));
        assert_eq!(checked(&["http://a.test"], "http://b.test"), Ok(()));
        assert_eq!(checked(&["http://a.test"], "https://b.test"), Ok(()));
        for visited in [
            &["https://a.test"][..],
            &["https://a.test", "https://b.test"],
            &["http://a.test", "https://b.test"],
        ] {
            assert_eq!(checked(visited, "http://a.test"), Err(Refused::Downgrade));
        }
        for next in ["ftp://a.test/x", "file:///x", "data:,x"] {
            assert_eq!(checked(&["http://a.test"], next), Err(Refused::Scheme));
        }
    }

    #[test]
    fn a_chain_ends_after_the_redirect_limit() {
        let visited = vec!["https://a.test"; MAX_REDIRECTS + 1];
        assert_eq!(checked(&visited[1..], "https://a.test"), Ok(()));
        assert_eq!(checked(&visited, "https://a.test"), Err(Refused::TooMany));
    }
}
