use std::collections::HashMap;

use ardia_state::live::documents::{
    CONFLUENCE_CQL, DRIVE_QUERY, map_bitbucket, map_confluence, map_drive, map_notion,
    notion_search_body,
};
use ardia_state::live::github::{
    self as gh, DETAILS_PAGE, Listing, SEARCH_AUTHORED, SEARCH_DIRECT, SEARCH_REVIEW,
};
use ardia_state::live::{
    CompletionState, LiveAccount, LiveError, LiveErrorKind, LiveFolder, LiveItem, LiveSourceId,
    LiveState, PullRequestSection,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use url::Url;

use crate::net::{NetError, Reply, Transport, encode, form};
use crate::secrets::{SecretRead, SecretStore};

pub const LIST_SHARED_MS: i64 = 30_000;
pub const DETAILS_FRESH_MS: i64 = 10 * 60_000;
pub const PENDING_FRESH_MS: i64 = 60_000;
pub const FALLBACK_COOLDOWN_MS: i64 = 30_000;
pub const GITHUB_RENEW_BEFORE_EXPIRY_MS: i64 = 60_000;
const MAX_FALLBACK_COOLDOWN_MS: i64 = 15 * 60_000;
const RESERVE_RATIO: f64 = 0.1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GithubTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    pub client_id: Option<String>,
}

pub fn github_tokens_of(stored: &str) -> Result<GithubTokens, LiveError> {
    let raw = match serde_json::from_str::<Value>(stored) {
        Ok(Value::Object(map)) => map,
        _ => {
            return Ok(GithubTokens {
                access_token: stored.to_owned(),
                refresh_token: None,
                expires_at: None,
                client_id: None,
            });
        }
    };
    let text = |key: &str| {
        raw.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let access_token = text("access_token").ok_or_else(|| {
        LiveError::new(
            LiveErrorKind::SignedOut,
            "The saved GitHub sign-in can't be read",
        )
    })?;
    let expires_at = raw.get("expires_at").and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_f64().filter(|n| n.is_finite()).map(|n| n as i64))
    });
    Ok(GithubTokens {
        access_token,
        refresh_token: text("refresh_token"),
        expires_at,
        client_id: text("client_id"),
    })
}

pub fn stored_github_tokens(tokens: &GithubTokens) -> String {
    json!({
        "access_token": tokens.access_token,
        "refresh_token": tokens.refresh_token,
        "expires_at": tokens.expires_at,
        "client_id": tokens.client_id,
    })
    .to_string()
}

pub fn github_expires_soon(tokens: &GithubTokens, now: i64) -> bool {
    tokens
        .expires_at
        .is_some_and(|at| at <= now.saturating_add(GITHUB_RENEW_BEFORE_EXPIRY_MS))
}

pub fn github_expiry_of(seconds: Option<&Value>, now: i64) -> Option<i64> {
    seconds
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| now.saturating_add((s * 1000.0) as i64))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub mock: Option<String>,
}

impl Endpoints {
    pub fn from_env() -> Endpoints {
        Endpoints {
            mock: std::env::var("ARDIA_LIVE_MOCK")
                .ok()
                .filter(|m| !m.is_empty()),
        }
    }

    fn pick(&self, mocked: &str, real: &str) -> String {
        match &self.mock {
            Some(base) => format!("{}{mocked}", base.trim_end_matches('/')),
            None => real.to_owned(),
        }
    }

    pub fn github_graphql(&self) -> String {
        self.pick("/github/graphql", "https://api.github.com/graphql")
    }

    pub fn github_web(&self) -> String {
        self.pick("/github", "https://github.com")
    }

    pub fn bitbucket(&self) -> String {
        self.pick("/bitbucket/2.0", "https://api.bitbucket.org/2.0")
    }

    pub fn notion(&self) -> String {
        self.pick("/notion/v1", "https://api.notion.com/v1")
    }

    pub fn confluence(&self, site: &str) -> String {
        self.pick("/confluence", site.trim_end_matches('/'))
    }

    pub fn google_auth(&self) -> String {
        self.pick(
            "/google/auth",
            "https://accounts.google.com/o/oauth2/v2/auth",
        )
    }

    pub fn google_token(&self) -> String {
        self.pick("/google/token", "https://oauth2.googleapis.com/token")
    }

    pub fn drive(&self) -> String {
        self.pick("/google/drive/v3", "https://www.googleapis.com/drive/v3")
    }

    pub fn account(&self, source: LiveSourceId) -> String {
        if self.mock.is_some() {
            format!("mock:{}", source.key())
        } else {
            source.key().to_owned()
        }
    }
}

pub fn elapsed_from(base: i64, started: std::time::Instant) -> i64 {
    base.saturating_add(started.elapsed().as_millis().min(i64::MAX as u128) as i64)
}

fn is_rate_limit_reply(reply: &Reply, github: bool) -> bool {
    reply.status == 429
        || (reply.status == 403
            && ((github
                && reply
                    .header("retry-after")
                    .is_some_and(|v| !v.trim().is_empty()))
                || reply.header("x-ratelimit-remaining") == Some("0")
                || gh::names_rate_limit(&reply.text())))
}

fn check_reply(reply: &Reply, github: bool) -> Result<Value, LiveError> {
    if reply.status == 401 {
        return Err(LiveError::new(LiveErrorKind::SignedOut, "Signed out"));
    }
    if reply.status == 403 && reply.header("x-github-sso").is_some() {
        return Err(LiveError::new(LiveErrorKind::Sso, "Needs Single Sign-On"));
    }
    if is_rate_limit_reply(reply, github) {
        return Err(LiveError::new(
            LiveErrorKind::RateLimited,
            "Rate Limit Exceeded",
        ));
    }
    if !reply.ok() {
        let kind = if reply.status == 403 {
            LiveErrorKind::SignedOut
        } else {
            LiveErrorKind::Other
        };
        return Err(LiveError::new(
            kind,
            format!("The server answered {}", reply.status),
        ));
    }
    reply
        .json()
        .ok_or_else(|| LiveError::new(LiveErrorKind::Other, "The server's answer couldn't be read"))
}

pub struct Net<'a> {
    pub transport: &'a dyn Transport,
    pub endpoints: &'a Endpoints,
    pub secrets: &'a SecretStore,
}

impl Net<'_> {
    pub fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<Vec<u8>>,
    ) -> Result<(Value, Reply), LiveError> {
        let mut all: Vec<(&str, String)> = vec![("Accept", "application/json".into())];
        all.extend(headers.iter().cloned());
        let reply = self
            .transport
            .send(method, url, &all, body)
            .map_err(|e| match e {
                NetError::Unreachable(_) | NetError::TimedOut => {
                    LiveError::new(LiveErrorKind::Network, "Couldn't connect")
                }
            })?;
        let value = check_reply(&reply, false)?;
        Ok((value, reply))
    }

    pub fn secret(&self, state: &LiveState, source: LiveSourceId) -> Result<String, LiveError> {
        match self.secrets.read(&self.endpoints.account(source)) {
            SecretRead::Found(value) => Ok(value),
            SecretRead::Error => Err(LiveError::new(
                LiveErrorKind::Other,
                "The Keychain couldn't be read",
            )),
            SecretRead::Missing => {
                let kind = if state.accounts.contains_key(&source) {
                    LiveErrorKind::SignedOut
                } else {
                    LiveErrorKind::NotConfigured
                };
                Err(LiveError::new(kind, "Not signed in"))
            }
        }
    }

    pub fn github_sign_in(&self, state: &LiveState) -> Result<GithubTokens, LiveError> {
        let consent = ardia_telemetry::counts::consent_in_scope();
        match self
            .secrets
            .read(&self.endpoints.account(LiveSourceId::Github))
        {
            SecretRead::Found(value) => github_tokens_of(&value),
            SecretRead::Error => {
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "live_github_keychain_unreadable",
                    1,
                );
                Err(LiveError::new(
                    LiveErrorKind::Other,
                    "The Keychain couldn't be read",
                ))
            }
            SecretRead::Missing => {
                let kind = if state.accounts.contains_key(&LiveSourceId::Github) {
                    LiveErrorKind::SignedOut
                } else {
                    LiveErrorKind::NotConfigured
                };
                Err(LiveError::new(kind, "Not signed in"))
            }
        }
    }
}

fn base64(text: &str) -> String {
    const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = text.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn basic(user: &str, secret: &str) -> String {
    format!("Basic {}", base64(&format!("{user}:{secret}")))
}

pub fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Quota {
    limit: i64,
    remaining: i64,
    reset_at: i64,
    capped_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pause {
    attempt: u32,
    retry_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
struct Detail {
    key: Option<String>,
    at: i64,
    item: Option<LiveItem>,
}

#[derive(Clone, Debug)]
struct PendingGithubSave {
    tokens: GithubTokens,
    consent: Option<ardia_telemetry::Consent>,
}

#[derive(Debug, Default)]
pub struct GithubAuth {
    generation: u64,
    last_connect_seq: u64,
    pending_save: Option<PendingGithubSave>,
    refused_refresh: Option<String>,
}

impl GithubAuth {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_connect_seq(&self) -> u64 {
        self.last_connect_seq
    }

    pub fn record_connect_seq(&mut self, seq: u64) {
        self.last_connect_seq = self.last_connect_seq.max(seq);
    }

    pub fn bump_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.pending_save = None;
        self.refused_refresh = None;
        self.generation
    }

    fn flush_pending_save(&mut self, net: &Net) -> Result<Option<GithubTokens>, LiveError> {
        let Some(pending) = self.pending_save.clone() else {
            return Ok(None);
        };
        if !net.secrets.set(
            &net.endpoints.account(LiveSourceId::Github),
            &stored_github_tokens(&pending.tokens),
        ) {
            return Err(LiveError::new(
                LiveErrorKind::Other,
                "The Keychain didn't save the sign-in",
            ));
        }
        self.pending_save = None;
        ardia_telemetry::counts::add_for(
            pending.consent.as_ref(),
            "live_github_token_refreshes",
            1,
        );
        Ok(Some(pending.tokens))
    }
}

#[derive(Debug, Default)]
pub struct GithubClient {
    token: Option<String>,
    generation: u64,
    list: Option<(i64, Listing)>,
    details: HashMap<String, Detail>,
    quota: Option<Quota>,
    pause: Option<Pause>,
    oauth_pause: Option<Pause>,
    last_held: bool,
}

fn fallback_cooldown(attempt: u32) -> i64 {
    (FALLBACK_COOLDOWN_MS * 2i64.pow(attempt.saturating_sub(1).min(16)))
        .min(MAX_FALLBACK_COOLDOWN_MS)
}

const MAX_RETRY_AFTER_MS: i64 = 24 * 60 * 60 * 1000;

fn parse_month(text: &str) -> Option<u32> {
    match text.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn civil_from_ms(now: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = now.div_euclid(86_400_000);
    let rem_s = (now.rem_euclid(86_400_000) / 1000) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, rem_s / 3600, (rem_s % 3600) / 60, rem_s % 60)
}

fn valid_short_day(text: &str) -> bool {
    matches!(
        text.to_ascii_lowercase().as_str(),
        "sun" | "mon" | "tue" | "wed" | "thu" | "fri" | "sat"
    )
}

fn valid_long_day(text: &str) -> bool {
    matches!(
        text.to_ascii_lowercase().as_str(),
        "sunday" | "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday"
    )
}

fn parse_http_date(text: &str, now: i64) -> Option<i64> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let (year, rfc850_yy, month, day, clock) = match tokens.as_slice() {
        [dow, d, m, y, clock, tz]
            if dow.strip_suffix(',').is_some_and(valid_short_day)
                && tz.eq_ignore_ascii_case("GMT") =>
        {
            (
                Some(y.parse::<i64>().ok()?),
                None,
                parse_month(m)?,
                d.parse::<u32>().ok()?,
                *clock,
            )
        }
        [dow, dmy, clock, tz]
            if dow.strip_suffix(',').is_some_and(valid_long_day)
                && tz.eq_ignore_ascii_case("GMT") =>
        {
            let mut p = dmy.split('-');
            let d = p.next()?.parse::<u32>().ok()?;
            let m = parse_month(p.next()?)?;
            let yy = p.next()?.parse::<i64>().ok()?;
            if p.next().is_some() || !(0..=99).contains(&yy) {
                return None;
            }
            (None, Some(yy), m, d, *clock)
        }
        [dow, m, d, clock, y] if valid_short_day(dow) => (
            Some(y.parse::<i64>().ok()?),
            None,
            parse_month(m)?,
            d.parse::<u32>().ok()?,
            *clock,
        ),
        _ => return None,
    };
    let mut c = clock.split(':');
    let hour = c.next()?.parse::<u32>().ok()?;
    let minute = c.next()?.parse::<u32>().ok()?;
    let second = c.next()?.parse::<u32>().ok()?;
    if c.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let sec = second.min(59);
    let build = |y: i64| -> Option<i64> {
        if !(1970..=9999).contains(&y) || day < 1 || day > days_in_month(y, month) {
            return None;
        }
        gh::parse_rfc3339(&format!(
            "{y:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{sec:02}Z"
        ))
    };
    if let Some(y) = year {
        return build(y);
    }
    let yy = rfc850_yy?;
    let (cy, cm, cd, ch, cmin, csec) = civil_from_ms(now);
    let cutoff_y = cy + 50;
    let cutoff_d = cd.min(days_in_month(cutoff_y, cm));
    let cutoff = gh::parse_rfc3339(&format!(
        "{cutoff_y:04}-{cm:02}-{cutoff_d:02}T{ch:02}:{cmin:02}:{csec:02}Z"
    ))?;
    let century = (cy / 100) * 100;
    [century + 100 + yy, century + yy, century - 100 + yy]
        .into_iter()
        .filter_map(build)
        .find(|&ts| ts <= cutoff)
}

pub fn retry_at_from(reply: &Reply, now: i64) -> Option<i64> {
    if let Some(raw) = reply.header("retry-after").map(str::trim) {
        if let Some(seconds) = raw.parse::<i64>().ok().filter(|&s| s > 0) {
            let delay = seconds
                .checked_mul(1000)
                .map_or(MAX_RETRY_AFTER_MS, |ms| ms.min(MAX_RETRY_AFTER_MS));
            return Some(now.saturating_add(delay));
        }
        if let Some(date) = parse_http_date(raw, now).filter(|&d| d > now) {
            return Some(date.min(now.saturating_add(MAX_RETRY_AFTER_MS)));
        }
    }
    reply
        .header("x-ratelimit-reset")
        .map(str::trim)
        .and_then(|r| r.parse::<i64>().ok())
        .and_then(|r| r.checked_mul(1000))
        .filter(|&r| r > now)
        .map(|r| r.min(now.saturating_add(MAX_RETRY_AFTER_MS)))
}

#[derive(Clone, Copy)]
pub struct GithubFetch<'a> {
    pub auth: &'a Mutex<GithubAuth>,
    pub net: &'a Net<'a>,
    pub state: &'a LiveState,
    pub interactive: bool,
    pub now: i64,
}

impl GithubClient {
    fn adopt(&mut self, token: &str) {
        if self.token.as_deref() != Some(token) {
            *self = GithubClient {
                token: Some(token.to_owned()),
                ..GithubClient::default()
            };
        }
    }

    pub fn forget(&mut self) {
        *self = GithubClient::default();
    }

    fn sync_generation(&mut self, generation: u64) {
        if self.generation != generation {
            self.forget();
            self.generation = generation;
        }
    }

    pub fn blocked_until(&self, interactive: bool, now: i64) -> Option<i64> {
        let floor = if interactive {
            1.0
        } else {
            self.quota.map_or(0.0, |q| q.limit as f64 * RESERVE_RATIO)
        };
        let by_quota = self
            .quota
            .filter(|q| q.capped_at > now && (q.remaining as f64) < floor)
            .map(|q| q.capped_at);
        let by_pause = self
            .pause
            .filter(|p| !interactive && p.retry_at > now)
            .map(|p| p.retry_at);
        match (by_quota, by_pause) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).max(b.unwrap_or(0))),
        }
    }

    pub fn was_held(&self) -> bool {
        self.last_held
    }

    pub fn paused_until(&self, now: i64) -> Option<i64> {
        let graphql = self.blocked_until(false, now);
        let oauth = self
            .oauth_pause
            .filter(|p| p.retry_at > now)
            .map(|p| p.retry_at);
        match (graphql, oauth) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).max(b.unwrap_or(0))),
        }
    }

    fn record(&mut self, mut quota: Quota, now: i64) {
        if let Some(q) = self.quota.filter(|q| q.capped_at > now) {
            if quota.reset_at < q.reset_at
                || (quota.reset_at == q.reset_at && quota.remaining > q.remaining)
            {
                return;
            }
            if quota.reset_at == q.reset_at {
                quota.capped_at = quota.capped_at.min(q.capped_at);
            }
        }
        self.quota = Some(quota);
    }

    fn observe_headers(&mut self, reply: &Reply, now: i64) {
        let num = |name: &str| reply.header(name).and_then(|v| v.parse::<i64>().ok());
        if let (Some(limit), Some(remaining), Some(reset_at)) = (
            num("x-ratelimit-limit"),
            num("x-ratelimit-remaining"),
            num("x-ratelimit-reset").and_then(|r| r.checked_mul(1000)),
        ) && limit > 0
            && remaining >= 0
        {
            self.record(
                Quota {
                    limit,
                    remaining,
                    reset_at,
                    capped_at: reset_at.min(now.saturating_add(MAX_RETRY_AFTER_MS)),
                },
                now,
            );
        }
    }

    fn observe_body(&mut self, body: &Value, now: i64) {
        if let Some(rate) = body.pointer("/data/rateLimit")
            && let (Some(limit), Some(remaining), Some(reset)) = (
                rate.get("limit").and_then(Value::as_i64),
                rate.get("remaining").and_then(Value::as_i64),
                rate.get("resetAt")
                    .and_then(Value::as_str)
                    .and_then(gh::parse_rfc3339),
            )
            && limit > 0
            && remaining >= 0
        {
            self.record(
                Quota {
                    limit,
                    remaining,
                    reset_at: reset,
                    capped_at: reset.min(now.saturating_add(MAX_RETRY_AFTER_MS)),
                },
                now,
            );
        }
    }

    fn next_pause(previous: Option<Pause>, retry_at: Option<i64>, now: i64) -> Pause {
        let attempt = match previous {
            Some(p) if p.retry_at > now => p.attempt,
            Some(p) => p.attempt + 1,
            None => 1,
        };
        let proposed = retry_at
            .filter(|r| *r > now)
            .unwrap_or(now + fallback_cooldown(attempt));
        let retry_at = match previous {
            Some(p) if p.retry_at > now => p.retry_at.max(proposed),
            _ => proposed,
        };
        Pause { attempt, retry_at }
    }

    fn rate_limited(&mut self, retry_at: Option<i64>, now: i64) {
        self.pause = Some(Self::next_pause(self.pause, retry_at, now));
    }

    fn oauth_rate_limited(&mut self, retry_at: Option<i64>, now: i64) {
        self.oauth_pause = Some(Self::next_pause(self.oauth_pause, retry_at, now));
    }

    fn renew_github(
        &mut self,
        fetch: GithubFetch<'_>,
        generation: u64,
        failed: Option<&str>,
    ) -> Result<Option<GithubTokens>, LiveError> {
        let GithubFetch {
            auth,
            net,
            state,
            interactive,
            now,
        } = fetch;
        let consent = ardia_telemetry::counts::consent_in_scope();
        if !interactive && self.paused_until(now).is_some() {
            self.last_held = true;
            return Err(LiveError::new(
                LiveErrorKind::RateLimited,
                "Waiting for the GitHub rate limit to reset",
            ));
        }
        let stored = {
            let mut guard = auth.lock();
            if guard.generation != generation {
                return Err(LiveError::new(LiveErrorKind::SignedOut, "Not signed in"));
            }
            if let Some(saved) = guard.flush_pending_save(net)?
                && failed != Some(saved.access_token.as_str())
                && !github_expires_soon(&saved, now)
            {
                return Ok(Some(saved));
            }
            net.github_sign_in(state)?
        };
        if failed.is_some_and(|f| f != stored.access_token) && !github_expires_soon(&stored, now) {
            return Ok(Some(stored));
        }
        let client_id = stored
            .client_id
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                (!state.config.github_client_id.is_empty())
                    .then(|| state.config.github_client_id.clone())
            });
        let (Some(refresh_token), Some(client_id)) = (stored.refresh_token.as_deref(), client_id)
        else {
            return Ok(None);
        };
        if !interactive && auth.lock().refused_refresh.as_deref() == Some(refresh_token) {
            self.last_held = true;
            return Err(LiveError::new(
                LiveErrorKind::SignedOut,
                "GitHub didn't renew the sign-in",
            ));
        }
        let body = form(&[
            ("client_id", client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ]);
        let reply = net
            .transport
            .send(
                "POST",
                &format!("{}/login/oauth/access_token", net.endpoints.github_web()),
                &[
                    ("Accept", "application/json".to_owned()),
                    (
                        "Content-Type",
                        "application/x-www-form-urlencoded".to_owned(),
                    ),
                ],
                Some(body.into_bytes()),
            )
            .map_err(|_| LiveError::new(LiveErrorKind::Network, "Couldn't connect"))?;
        let ok = (200..300).contains(&reply.status);
        let object = serde_json::from_slice::<Value>(&reply.body)
            .ok()
            .and_then(|value| value.as_object().cloned());
        let text = |key: &str| {
            object
                .as_ref()?
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let mut guard = auth.lock();
        if guard.generation != generation {
            return Err(LiveError::new(LiveErrorKind::SignedOut, "Not signed in"));
        }
        if ok && let Some(access_token) = text("access_token") {
            self.oauth_pause = None;
            guard.refused_refresh = None;
            let renewed = GithubTokens {
                access_token,
                refresh_token: text("refresh_token").or(stored.refresh_token),
                expires_at: github_expiry_of(
                    object.as_ref().and_then(|o| o.get("expires_in")),
                    now,
                ),
                client_id: Some(client_id),
            };
            guard.pending_save = Some(PendingGithubSave {
                tokens: renewed,
                consent,
            });
            return guard.flush_pending_save(net);
        }
        if is_rate_limit_reply(&reply, true) {
            let at = crate::live::now_ms().max(now);
            self.oauth_rate_limited(retry_at_from(&reply, at), at);
            return Err(LiveError::new(
                LiveErrorKind::RateLimited,
                "Rate Limit Exceeded",
            ));
        }
        if let Some(error) = text("error") {
            if matches!(
                error.as_str(),
                "bad_refresh_token"
                    | "invalid_grant"
                    | "incorrect_client_credentials"
                    | "access_denied"
                    | "unauthorized_client"
                    | "invalid_client"
                    | "invalid_request"
                    | "unsupported_grant_type"
            ) {
                guard.refused_refresh = Some(refresh_token.to_owned());
                ardia_telemetry::counts::add_for(
                    consent.as_ref(),
                    "live_github_refreshes_refused",
                    1,
                );
                return Err(LiveError::new(
                    LiveErrorKind::SignedOut,
                    "GitHub didn't renew the sign-in",
                ));
            }
            return Err(LiveError::new(
                LiveErrorKind::Other,
                "GitHub couldn't renew the sign-in right now",
            ));
        }
        Err(LiveError::new(
            LiveErrorKind::Other,
            if ok {
                "The server's answer couldn't be read".to_owned()
            } else {
                format!("The server answered {}", reply.status)
            },
        ))
    }

    fn active_token(
        &mut self,
        fetch: GithubFetch<'_>,
        expected_gen: Option<u64>,
    ) -> Result<(String, u64), LiveError> {
        let GithubFetch {
            auth,
            net,
            state,
            interactive,
            now,
        } = fetch;
        let (generation, mut tokens) = {
            let mut guard = auth.lock();
            let generation = guard.generation;
            if expected_gen.is_some_and(|want| generation != want) {
                return Err(LiveError::new(LiveErrorKind::SignedOut, "Not signed in"));
            }
            let tokens = match guard.flush_pending_save(net)? {
                Some(saved) => saved,
                None => net.github_sign_in(state)?,
            };
            (generation, tokens)
        };
        self.sync_generation(generation);
        if !interactive && self.oauth_pause.is_some_and(|p| p.retry_at > now) {
            self.last_held = true;
            return Err(LiveError::new(
                LiveErrorKind::RateLimited,
                "Waiting for the GitHub rate limit to reset",
            ));
        }
        if !interactive
            && tokens
                .refresh_token
                .as_deref()
                .is_some_and(|rt| auth.lock().refused_refresh.as_deref() == Some(rt))
        {
            self.last_held = true;
            return Err(LiveError::new(
                LiveErrorKind::SignedOut,
                "GitHub didn't renew the sign-in",
            ));
        }
        if github_expires_soon(&tokens, now)
            && let Some(renewed) =
                self.renew_github(fetch, generation, Some(&tokens.access_token))?
        {
            tokens = renewed;
        }
        Ok((tokens.access_token, generation))
    }

    fn graphql_once(
        &mut self,
        net: &Net,
        stored_gen: Option<(&Mutex<GithubAuth>, u64)>,
        interactive: bool,
        now: i64,
        query: &str,
        variables: &Value,
    ) -> Result<Value, (LiveError, Option<u16>)> {
        let started = std::time::Instant::now();
        if self.blocked_until(interactive, now).is_some() {
            self.last_held = true;
            ardia_telemetry::counts::count("live_github_requests_held");
            return Err((
                LiveError::new(
                    LiveErrorKind::RateLimited,
                    "Waiting for the GitHub rate limit to reset",
                ),
                None,
            ));
        }
        let token = self.token.clone().unwrap_or_default();
        let body = json!({ "query": query, "variables": variables })
            .to_string()
            .into_bytes();
        let headers = [
            ("Authorization", bearer(&token)),
            ("Content-Type", "application/json".to_owned()),
        ];
        let mut all: Vec<(&str, String)> = vec![("Accept", "application/json".into())];
        all.extend(headers.iter().cloned());
        if let Some((auth, generation)) = stored_gen
            && auth.lock().generation() != generation
        {
            return Err((
                LiveError::new(LiveErrorKind::SignedOut, "Not signed in"),
                None,
            ));
        }
        ardia_telemetry::counts::count("live_github_requests");
        let reply = net
            .transport
            .send("POST", &net.endpoints.github_graphql(), &all, Some(body))
            .map_err(|_| {
                (
                    LiveError::new(LiveErrorKind::Network, "Couldn't connect"),
                    None,
                )
            })?;
        let at = elapsed_from(now, started);
        let status = reply.status;
        self.observe_headers(&reply, at);
        let json = match check_reply(&reply, true) {
            Ok(json) => json,
            Err(error) if error.kind == LiveErrorKind::RateLimited => {
                ardia_telemetry::counts::count("live_github_rate_limited");
                self.rate_limited(retry_at_from(&reply, at), at);
                return Err((
                    LiveError::new(LiveErrorKind::RateLimited, "Rate Limit Exceeded"),
                    Some(status),
                ));
            }
            Err(error) => return Err((error, Some(status))),
        };
        self.observe_body(&json, at);
        if gh::graphql_rate_limited(&json, reply.header("x-ratelimit-remaining")) {
            ardia_telemetry::counts::count("live_github_rate_limited");
            self.rate_limited(retry_at_from(&reply, at), at);
            return Err((
                LiveError::new(LiveErrorKind::RateLimited, "Rate Limit Exceeded"),
                Some(status),
            ));
        }
        if self.pause.is_some_and(|p| p.retry_at <= at) {
            self.pause = None;
        }
        let has_error = json
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(|e| !e.is_empty());
        if has_error && json.get("data").is_none_or(Value::is_null) {
            return Err((
                LiveError::new(LiveErrorKind::Other, "GitHub couldn't answer that request"),
                Some(status),
            ));
        }
        Ok(json)
    }

    fn graphql(
        &mut self,
        net: &Net,
        stored: Option<(&Mutex<GithubAuth>, &LiveState, u64)>,
        interactive: bool,
        now: i64,
        query: &str,
        variables: Value,
    ) -> Result<Value, LiveError> {
        let stored_gen = stored.map(|(auth, _, generation)| (auth, generation));
        let started = std::time::Instant::now();
        match self.graphql_once(net, stored_gen, interactive, now, query, &variables) {
            Ok(json) => Ok(json),
            Err((error, Some(401))) => {
                let Some((auth, state, generation)) = stored else {
                    return Err(error);
                };
                let sent = self.token.clone();
                let Some(renewed) = self.renew_github(
                    GithubFetch {
                        auth,
                        net,
                        state,
                        interactive,
                        now: elapsed_from(now, started),
                    },
                    generation,
                    sent.as_deref(),
                )?
                else {
                    return Err(error);
                };
                if sent.as_deref() == Some(renewed.access_token.as_str()) {
                    return Err(error);
                }
                self.token = Some(renewed.access_token);
                self.graphql_once(
                    net,
                    Some((auth, generation)),
                    interactive,
                    elapsed_from(now, started),
                    query,
                    &variables,
                )
                .map_err(|(e, _)| e)
            }
            Err((error, _)) => Err(error),
        }
    }

    fn listing(
        &mut self,
        net: &Net,
        stored: Option<(&Mutex<GithubAuth>, &LiveState, u64)>,
        interactive: bool,
        now: i64,
    ) -> Result<Listing, LiveError> {
        let started = std::time::Instant::now();
        if let Some((at, listing)) = &self.list
            && !interactive
            && now - at < LIST_SHARED_MS
        {
            return Ok(listing.clone());
        }
        let search = gh::search_query();
        let authored = self.graphql(
            net,
            stored,
            interactive,
            elapsed_from(now, started),
            &search,
            json!({ "q": SEARCH_AUTHORED }),
        )?;
        let review = self.graphql(
            net,
            stored,
            interactive,
            elapsed_from(now, started),
            &search,
            json!({ "q": SEARCH_REVIEW }),
        )?;
        let direct = self.graphql(
            net,
            stored,
            interactive,
            elapsed_from(now, started),
            &gh::direct_query(),
            json!({ "q": SEARCH_DIRECT }),
        )?;
        let listing = gh::listing_of(&authored, &review, &direct);
        if listing.blocked.is_some() {
            ardia_telemetry::counts::count("live_github_blocked_listings");
        }
        self.details.retain(|id, _| listing.keys.contains_key(id));
        self.list = Some((elapsed_from(now, started), listing.clone()));
        Ok(listing)
    }

    fn ensure_details(
        &mut self,
        net: &Net,
        stored: Option<(&Mutex<GithubAuth>, &LiveState, u64)>,
        interactive: bool,
        now: i64,
        listing: &Listing,
        ids: &[String],
    ) -> Result<(), LiveError> {
        let stale: Vec<String> = ids
            .iter()
            .filter(|id| {
                let key = listing.keys.get(*id).cloned().flatten();
                let unsettled = |item: &Option<LiveItem>| {
                    item.as_ref().and_then(|i| i.pr.as_ref()).is_some_and(|p| {
                        p.checks.iter().any(|c| {
                            matches!(
                                c.state,
                                ardia_state::live::CheckState::Pending
                                    | ardia_state::live::CheckState::Queued
                            )
                        })
                    })
                };
                !self.details.get(*id).is_some_and(|d| {
                    key.is_some()
                        && d.key == key
                        && now - d.at
                            < if unsettled(&d.item) {
                                PENDING_FRESH_MS
                            } else {
                                DETAILS_FRESH_MS
                            }
                })
            })
            .cloned()
            .collect();
        ardia_telemetry::counts::add("live_github_details_fetched", stale.len() as u64);
        ardia_telemetry::counts::add(
            "live_github_details_reused",
            ids.len().saturating_sub(stale.len()) as u64,
        );
        let started = std::time::Instant::now();
        for page in stale.chunks(DETAILS_PAGE) {
            let ids: Vec<String> = page.to_vec();
            let read = |client: &mut GithubClient| -> Result<Vec<Value>, LiveError> {
                let response = client.graphql(
                    net,
                    stored,
                    interactive,
                    elapsed_from(now, started),
                    &gh::details_query(),
                    json!({ "ids": ids }),
                )?;
                gh::detail_nodes(&ids, &response)
            };
            let nodes = match read(self) {
                Err(e) if matches!(e.kind, LiveErrorKind::Other | LiveErrorKind::Network) => {
                    read(self)?
                }
                other => other?,
            };
            let by_id: HashMap<&str, &Value> = nodes
                .iter()
                .filter_map(|n| Some((n.get("id")?.as_str()?, n)))
                .collect();
            let at = elapsed_from(now, started);
            for id in page {
                let item = by_id
                    .get(id.as_str())
                    .filter(|n| n.get("state").and_then(Value::as_str) == Some("OPEN"))
                    .and_then(|n| gh::pr_item(n, None));
                let key = listing.keys.get(id).cloned().flatten();
                self.details.insert(id.clone(), Detail { key, at, item });
            }
        }
        Ok(())
    }

    pub fn fetch_folder_for_gen(
        &mut self,
        fetch: GithubFetch<'_>,
        folder: &LiveFolder,
        expected_gen: u64,
    ) -> Result<Vec<LiveItem>, LiveError> {
        self.fetch_folder_stored_inner(fetch, folder, Some(expected_gen))
    }

    pub fn fetch_folder_stored(
        &mut self,
        auth: &Mutex<GithubAuth>,
        net: &Net,
        state: &LiveState,
        folder: &LiveFolder,
        interactive: bool,
        now: i64,
    ) -> Result<Vec<LiveItem>, LiveError> {
        let fetch = GithubFetch {
            auth,
            net,
            state,
            interactive,
            now,
        };
        self.fetch_folder_stored_inner(fetch, folder, None)
    }

    fn fetch_folder_stored_inner(
        &mut self,
        fetch: GithubFetch<'_>,
        folder: &LiveFolder,
        expected_gen: Option<u64>,
    ) -> Result<Vec<LiveItem>, LiveError> {
        self.last_held = false;
        let started = std::time::Instant::now();
        let (token, generation) = self.active_token(fetch, expected_gen)?;
        self.token = Some(token);
        self.fetch_folder_inner(
            fetch.net,
            Some((fetch.auth, fetch.state, generation)),
            folder,
            fetch.interactive,
            elapsed_from(fetch.now, started),
        )
    }

    pub fn fetch_folder(
        &mut self,
        net: &Net,
        token: &str,
        folder: &LiveFolder,
        interactive: bool,
        now: i64,
    ) -> Result<Vec<LiveItem>, LiveError> {
        self.adopt(token);
        self.fetch_folder_inner(net, None, folder, interactive, now)
    }

    fn fetch_folder_inner(
        &mut self,
        net: &Net,
        stored: Option<(&Mutex<GithubAuth>, &LiveState, u64)>,
        folder: &LiveFolder,
        interactive: bool,
        now: i64,
    ) -> Result<Vec<LiveItem>, LiveError> {
        let started = std::time::Instant::now();
        let listing = self.listing(net, stored, interactive, now)?;
        let wanted = gh::sectioned(
            &listing,
            folder.filters.authored,
            folder.filters.review_requests,
        );
        let ids: Vec<String> = wanted.iter().map(|(id, _)| id.clone()).collect();
        self.ensure_details(
            net,
            stored,
            interactive,
            elapsed_from(now, started),
            &listing,
            &ids,
        )?;
        let items: Vec<LiveItem> = wanted
            .into_iter()
            .filter_map(|(id, section)| {
                let mut item = self.details.get(&id)?.item.clone()?;
                item.section = Some(section);
                Some(item)
            })
            .collect();
        Ok(gh::with_stacks(items))
    }

    pub fn resolve_gone_for_gen(
        &mut self,
        fetch: GithubFetch<'_>,
        items: &[LiveItem],
        expected_gen: u64,
    ) -> Result<HashMap<String, CompletionState>, LiveError> {
        self.last_held = false;
        let started = std::time::Instant::now();
        let (token, generation) = self.active_token(fetch, Some(expected_gen))?;
        self.token = Some(token);
        self.resolve_gone_inner(
            fetch.net,
            Some((fetch.auth, fetch.state, generation)),
            items,
            fetch.interactive,
            elapsed_from(fetch.now, started),
        )
    }

    fn resolve_gone_inner(
        &mut self,
        net: &Net,
        stored: Option<(&Mutex<GithubAuth>, &LiveState, u64)>,
        items: &[LiveItem],
        interactive: bool,
        now: i64,
    ) -> Result<HashMap<String, CompletionState>, LiveError> {
        let by_id: HashMap<String, &LiveItem> = items
            .iter()
            .filter(|it| it.source == LiveSourceId::Github)
            .filter_map(|it| Some((it.id.strip_prefix("github:")?.to_owned(), it)))
            .collect();
        if by_id.is_empty() {
            return Ok(HashMap::new());
        }
        let ids: Vec<&String> = by_id.keys().collect();
        let json = self.graphql(
            net,
            stored,
            interactive,
            now,
            gh::STATE_QUERY,
            json!({ "ids": ids }),
        )?;
        let mut out = HashMap::new();
        for node in json
            .pointer("/data/nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(item) = node
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| by_id.get(id))
            else {
                continue;
            };
            match node.get("state").and_then(Value::as_str) {
                Some("MERGED") => {
                    out.insert(item.id.clone(), CompletionState::Merged);
                }
                Some("CLOSED") => {
                    out.insert(item.id.clone(), CompletionState::Closed);
                }
                _ if matches!(
                    item.section,
                    Some(PullRequestSection::Review | PullRequestSection::Team)
                ) =>
                {
                    out.insert(item.id.clone(), CompletionState::Reviewed);
                }
                _ => {}
            }
        }
        Ok(out)
    }

    pub fn warning(&self) -> Option<LiveError> {
        self.list.as_ref().and_then(|(_, l)| l.blocked.clone())
    }

    pub fn viewer(
        &mut self,
        net: &Net,
        token: &str,
        now: i64,
    ) -> Result<Option<Viewer>, LiveError> {
        self.adopt(token);
        let json = self.graphql(net, None, true, now, gh::VIEWER_QUERY, json!({}))?;
        Ok(json.pointer("/data/viewer").and_then(|v| {
            Some((
                v.get("login")?.as_str()?.to_owned(),
                v.get("name").and_then(Value::as_str).map(str::to_owned),
                v.get("avatarUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            ))
        }))
    }
}

pub type Viewer = (String, Option<String>, Option<String>);

pub fn fetch_bitbucket(
    net: &Net,
    state: &LiveState,
    folder: &LiveFolder,
) -> Result<Vec<LiveItem>, LiveError> {
    if !folder.filters.authored {
        return Ok(Vec::new());
    }
    let auth = basic(
        &state.config.bitbucket_user,
        &net.secret(state, LiveSourceId::Bitbucket)?,
    );
    let me = state
        .accounts
        .get(&LiveSourceId::Bitbucket)
        .ok_or_else(|| LiveError::new(LiveErrorKind::SignedOut, "Not signed in"))?;
    let base = net.endpoints.bitbucket();
    let (page, _) = net.request(
        "GET",
        &format!(
            "{base}/pullrequests/{}?state=OPEN&pagelen=50",
            encode(&me.login)
        ),
        &[("Authorization", auth.clone())],
        None,
    )?;
    Ok(page
        .get("values")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pr| {
            let repo = pr
                .pointer("/destination/repository/full_name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let id = pr.get("id").and_then(Value::as_u64).unwrap_or(0);
            let statuses = net
                .request(
                    "GET",
                    &format!("{base}/repositories/{repo}/pullrequests/{id}/statuses?pagelen=50"),
                    &[("Authorization", auth.clone())],
                    None,
                )
                .ok()
                .map(|(v, _)| v);
            map_bitbucket(pr, statuses.as_ref())
        })
        .collect())
}

pub fn resolve_bitbucket(
    net: &Net,
    state: &LiveState,
    items: &[LiveItem],
) -> Result<HashMap<String, CompletionState>, LiveError> {
    let auth = basic(
        &state.config.bitbucket_user,
        &net.secret(state, LiveSourceId::Bitbucket)?,
    );
    let base = net.endpoints.bitbucket();
    let mut out = HashMap::new();
    for it in items {
        let Some(pr) = &it.pr else {
            continue;
        };
        let Ok((value, _)) = net.request(
            "GET",
            &format!("{base}/repositories/{}/pullrequests/{}", pr.repo, pr.number),
            &[("Authorization", auth.clone())],
            None,
        ) else {
            continue;
        };
        match value.get("state").and_then(Value::as_str) {
            Some("MERGED") => {
                out.insert(it.id.clone(), CompletionState::Merged);
            }
            Some("DECLINED" | "SUPERSEDED") => {
                out.insert(it.id.clone(), CompletionState::Closed);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn notion_headers(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", bearer(token)),
        ("Notion-Version", "2022-06-28".into()),
        ("Content-Type", "application/json".into()),
    ]
}

pub fn fetch_notion(net: &Net, state: &LiveState) -> Result<Vec<LiveItem>, LiveError> {
    let token = net.secret(state, LiveSourceId::Notion)?;
    let base = net.endpoints.notion();
    let (pages, _) = net.request(
        "POST",
        &format!("{base}/search"),
        &notion_headers(&token),
        Some(notion_search_body().to_string().into_bytes()),
    )?;
    let users = net
        .request(
            "GET",
            &format!("{base}/users?page_size=100"),
            &notion_headers(&token),
            None,
        )
        .ok()
        .map(|(v, _)| v);
    let workspace = state
        .accounts
        .get(&LiveSourceId::Notion)
        .and_then(|a| a.name.clone());
    Ok(map_notion(&pages, users.as_ref(), workspace.as_deref()))
}

pub const CONFLUENCE_NEEDS_HTTPS: &str =
    "Use an address that starts with https://, like https://your-team.atlassian.net";
pub const CONFLUENCE_ADDRESS_HAS_SIGN_IN: &str =
    "Leave the user name and password out of the address";

pub fn confluence_site(typed: &str) -> Result<String, LiveError> {
    let refused = |message| LiveError::new(LiveErrorKind::NotConfigured, message);
    let typed = typed.trim();
    let names_a_scheme = typed
        .split_once(':')
        .is_some_and(|(_, rest)| !rest.starts_with(|c: char| c.is_ascii_digit()));
    let address = if names_a_scheme {
        typed.to_owned()
    } else {
        format!("https://{typed}")
    };
    let url = Url::parse(&address)
        .ok()
        .filter(|url| url.scheme() == "https")
        .ok_or_else(|| refused(CONFLUENCE_NEEDS_HTTPS))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refused(CONFLUENCE_ADDRESS_HAS_SIGN_IN));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

pub fn fetch_confluence(net: &Net, state: &LiveState) -> Result<Vec<LiveItem>, LiveError> {
    let site = confluence_site(&state.config.confluence_site)?;
    let auth = basic(
        &state.config.confluence_email,
        &net.secret(state, LiveSourceId::Confluence)?,
    );
    let url = format!(
        "{}/wiki/rest/api/content/search?limit=30&expand=space,history.lastUpdated&cql={}",
        net.endpoints.confluence(&site),
        encode(CONFLUENCE_CQL)
    );
    let (json, _) = net.request("GET", &url, &[("Authorization", auth)], None)?;
    Ok(map_confluence(&json, &site))
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoogleTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub client_secret: String,
}

pub fn google_tokens_of(stored: &str) -> Result<GoogleTokens, LiveError> {
    let bad = || {
        LiveError::new(
            LiveErrorKind::SignedOut,
            "The saved Google sign-in can't be read",
        )
    };
    let raw: Value = serde_json::from_str(stored).map_err(|_| bad())?;
    let text = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    Ok(GoogleTokens {
        access_token: text("access_token").ok_or_else(bad)?,
        refresh_token: text("refresh_token").ok_or_else(bad)?,
        client_secret: text("client_secret").ok_or_else(bad)?,
        expires_at: raw
            .get("expires_at")
            .and_then(Value::as_f64)
            .ok_or_else(bad)? as i64,
    })
}

pub fn stored_google_tokens(tokens: &GoogleTokens) -> String {
    json!({
        "access_token": tokens.access_token,
        "refresh_token": tokens.refresh_token,
        "expires_at": tokens.expires_at,
        "client_secret": tokens.client_secret,
    })
    .to_string()
}

pub fn google_access_token(net: &Net, state: &LiveState, now: i64) -> Result<String, LiveError> {
    let stored = google_tokens_of(&net.secret(state, LiveSourceId::Gdrive)?)?;
    if stored.expires_at > now + 60_000 {
        return Ok(stored.access_token);
    }
    let body = form(&[
        ("client_id", &state.config.google_client_id),
        ("client_secret", &stored.client_secret),
        ("refresh_token", &stored.refresh_token),
        ("grant_type", "refresh_token"),
    ]);
    let (json, _) = net.request(
        "POST",
        &net.endpoints.google_token(),
        &[("Content-Type", "application/x-www-form-urlencoded".into())],
        Some(body.into_bytes()),
    )?;
    let access = json
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            LiveError::new(
                LiveErrorKind::SignedOut,
                "Google didn't refresh the sign-in",
            )
        })?
        .to_owned();
    let expires_in = json
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600);
    let next = GoogleTokens {
        access_token: access.clone(),
        expires_at: now + expires_in * 1000,
        ..stored
    };
    net.secrets.set(
        &net.endpoints.account(LiveSourceId::Gdrive),
        &stored_google_tokens(&next),
    );
    Ok(access)
}

pub fn fetch_drive(net: &Net, state: &LiveState, now: i64) -> Result<Vec<LiveItem>, LiveError> {
    let token = google_access_token(net, state, now)?;
    let query = DRIVE_QUERY
        .iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let (json, _) = net.request(
        "GET",
        &format!("{}/files?{query}", net.endpoints.drive()),
        &[("Authorization", bearer(&token))],
        None,
    )?;
    Ok(map_drive(&json))
}

pub fn account(
    login: impl Into<String>,
    name: Option<String>,
    avatar: Option<String>,
    now: i64,
) -> LiveAccount {
    LiveAccount {
        login: login.into(),
        name,
        avatar,
        connected_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::stub::{StubTransport, json as reply};

    fn net_with<'a>(
        transport: &'a StubTransport,
        endpoints: &'a Endpoints,
        secrets: &'a SecretStore,
    ) -> Net<'a> {
        Net {
            transport,
            endpoints,
            secrets,
        }
    }

    #[test]
    fn replies_map_to_live_errors() {
        let mut r = reply(401, json!({}));
        assert_eq!(
            check_reply(&r, false).map_err(|e| e.kind),
            Err(LiveErrorKind::SignedOut)
        );
        r.status = 403;
        r.headers.insert("x-ratelimit-remaining".into(), "0".into());
        assert_eq!(
            check_reply(&r, false).map_err(|e| e.kind),
            Err(LiveErrorKind::RateLimited)
        );
        assert_eq!(
            check_reply(&reply(500, json!({})), false).map_err(|e| e.kind),
            Err(LiveErrorKind::Other)
        );
        assert!(check_reply(&reply(200, json!({"a": 1})), false).is_ok());
        assert_eq!(basic("a", "b"), "Basic YTpi");
    }

    #[test]
    fn github_fetch_lists_then_reads_details_and_caches() {
        let dir = tempfile::tempdir().expect("dir");
        let secrets = SecretStore::isolated(dir.path().to_path_buf());
        let endpoints = Endpoints {
            mock: Some("http://stub".into()),
        };
        let pr = json!({"id": "PR_1", "state": "OPEN", "number": 1, "title": "One", "url": "https://github.com/a/b/pull/1", "isDraft": false, "updatedAt": "2026-01-01T00:00:00Z", "headRefName": "h", "baseRefName": "main", "mergeable": "MERGEABLE", "reviewDecision": null, "additions": 1, "deletions": 0, "changedFiles": 1, "repository": {"nameWithOwner": "a/b"}, "author": {"login": "me", "avatarUrl": "x"}, "comments": {"totalCount": 0}, "commits": {"nodes": []}});
        let transport = StubTransport::new(Box::new(move |_, url, body| {
            assert_eq!(url, "http://stub/github/graphql");
            let body: Value = serde_json::from_slice(body.unwrap_or_default()).unwrap_or_default();
            let query = body["query"].as_str().unwrap_or_default();
            if query.contains("LiveFolderSearch") {
                let q = body["variables"]["q"].as_str().unwrap_or_default();
                let nodes = if q.contains("author:@me") {
                    json!([{"id": "PR_1", "updatedAt": "t"}])
                } else {
                    json!([])
                };
                reply(200, json!({"data": {"search": {"nodes": nodes}}}))
            } else if query.contains("LiveFolderDirect") {
                reply(200, json!({"data": {"search": {"nodes": []}}}))
            } else {
                reply(200, json!({"data": {"nodes": [pr.clone()]}}))
            }
        }));
        let net = net_with(&transport, &endpoints, &secrets);
        let mut client = GithubClient::default();
        let folder: LiveFolder = serde_json::from_value(json!({"id": "f", "profileId": "p", "kind": "pullRequests", "name": "PRs", "sources": ["github"]})).expect("folder");
        let items = client
            .fetch_folder(&net, "tok", &folder, false, 0)
            .expect("items");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].section, Some(PullRequestSection::Authored));
        let sent = transport.calls.lock().len();
        assert_eq!(sent, 4);
        client
            .fetch_folder(&net, "tok", &folder, false, 1000)
            .expect("cached");
        assert_eq!(transport.calls.lock().len(), sent);
        assert!(
            transport.calls.lock()[0]
                .2
                .iter()
                .any(|(k, v)| k == "Authorization" && v == "Bearer tok")
        );
    }

    #[test]
    fn rate_limits_pause_background_requests() {
        let mut client = GithubClient::default();
        client.rate_limited(None, 0);
        assert_eq!(client.paused_until(0), Some(FALLBACK_COOLDOWN_MS));
        assert_eq!(client.blocked_until(true, 0), None);
        client.rate_limited(None, FALLBACK_COOLDOWN_MS + 1);
        assert_eq!(
            client.paused_until(FALLBACK_COOLDOWN_MS + 1),
            Some(FALLBACK_COOLDOWN_MS + 1 + 2 * FALLBACK_COOLDOWN_MS)
        );
    }

    #[test]
    fn google_tokens_round_trip_and_refresh() {
        let dir = tempfile::tempdir().expect("dir");
        let secrets = SecretStore::isolated(dir.path().to_path_buf());
        let endpoints = Endpoints {
            mock: Some("http://stub".into()),
        };
        let stored = stored_google_tokens(&GoogleTokens {
            access_token: "old".into(),
            refresh_token: "r".into(),
            expires_at: 0,
            client_secret: "s".into(),
        });
        secrets.set("mock:gdrive", &stored);
        let transport = StubTransport::new(Box::new(|_, url, _| {
            if url.ends_with("/google/token") {
                reply(200, json!({"access_token": "new", "expires_in": 60}))
            } else {
                reply(
                    200,
                    json!({"files": [{"id": "d1", "name": "Doc", "mimeType": "application/pdf", "webViewLink": "https://d", "modifiedTime": "2026-01-01T00:00:00Z"}]}),
                )
            }
        }));
        let net = net_with(&transport, &endpoints, &secrets);
        let mut state = LiveState::default();
        state.config.google_client_id = "cid".into();
        let items = fetch_drive(&net, &state, 1000).expect("drive");
        assert_eq!(items[0].subtitle, "PDF");
        let saved =
            google_tokens_of(&secrets.get("mock:gdrive").unwrap_or_default()).expect("saved");
        assert_eq!(saved.access_token, "new");
        assert_eq!(saved.expires_at, 61_000);
    }

    #[test]
    fn github_tokens_renew_on_expiry_and_401_without_rotating_on_403_or_malformed_replies() {
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let secrets = SecretStore::isolated(dir.path().to_path_buf());
        let endpoints = Endpoints {
            mock: Some("http://stub".into()),
        };
        let state = LiveState::default();
        let folder: LiveFolder = serde_json::from_value(json!({
            "id": "f", "profileId": "p", "kind": "pullRequests", "name": "PRs", "sources": ["github"]
        }))
        .expect("folder");
        secrets.set(
            "mock:github",
            &stored_github_tokens(&GithubTokens {
                access_token: "ghu_old".into(),
                refresh_token: Some("ghr_0".into()),
                expires_at: Some(1_000),
                client_id: Some("Iv1.cid".into()),
            }),
        );
        let mode = std::sync::Arc::new(parking_lot::Mutex::new("proactive"));
        let refresh_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mode_c = std::sync::Arc::clone(&mode);
        let calls_c = std::sync::Arc::clone(&refresh_calls);
        let transport = StubTransport::new(Box::new(move |_, url, body| {
            if url.ends_with("/login/oauth/access_token") {
                let n = calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                let text = String::from_utf8_lossy(body.unwrap_or_default()).into_owned();
                return match *mode_c.lock() {
                    "malformed" => reply(200, json!({})),
                    "transient" => reply(200, json!({"error": "temporarily_unavailable"})),
                    "bare_401" => reply(401, json!({"message": "Unauthorized"})),
                    "refuse_400" => reply(400, json!({"error": "invalid_grant"})),
                    "refuse" => reply(200, json!({"error": "bad_refresh_token"})),
                    _ => {
                        assert!(text.contains("grant_type=refresh_token"));
                        reply(
                            200,
                            json!({
                                "access_token": format!("ghu_access{n}"),
                                "refresh_token": format!("ghr_{n}"),
                                "expires_in": 28800
                            }),
                        )
                    }
                };
            }
            let current = *mode_c.lock();
            match current {
                "forbid" => reply(403, json!({"message": "Forbidden"})),
                "retry_401" => {
                    *mode_c.lock() = "ok";
                    reply(401, json!({"message": "Bad credentials"}))
                }
                _ => reply(200, json!({"data": {"search": {"nodes": []}}})),
            }
        }));
        let net = net_with(&transport, &endpoints, &secrets);
        let auth = Mutex::new(GithubAuth::default());
        let mut client = GithubClient::default();
        client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 500)
            .expect("proactive renewal");
        assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let saved = github_tokens_of(&secrets.get("mock:github").expect("saved")).expect("tokens");
        assert_eq!(saved.access_token, "ghu_access1");
        assert_eq!(saved.refresh_token.as_deref(), Some("ghr_1"));

        *mode.lock() = "retry_401";
        client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 1_000)
            .expect("401 renews once and retries");
        assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let saved2 = github_tokens_of(&secrets.get("mock:github").expect("saved")).expect("tokens");
        assert_eq!(saved2.access_token, "ghu_access2");
        assert_eq!(saved2.refresh_token.as_deref(), Some("ghr_2"));

        *mode.lock() = "forbid";
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 1_000)
            .expect_err("403 fails");
        assert_eq!(err.kind, LiveErrorKind::SignedOut);
        assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 2);

        *mode.lock() = "malformed";
        secrets.set(
            "mock:github",
            &stored_github_tokens(&GithubTokens {
                access_token: "ghu_access2".into(),
                refresh_token: Some("ghr_2".into()),
                expires_at: Some(1_000),
                client_id: Some("Iv1.cid".into()),
            }),
        );
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 2_000)
            .expect_err("malformed refresh reply is retryable");
        assert_eq!(err.kind, LiveErrorKind::Other);

        *mode.lock() = "transient";
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 2_000)
            .expect_err("transient OAuth error is retryable");
        assert_eq!(err.kind, LiveErrorKind::Other);

        *mode.lock() = "bare_401";
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 2_000)
            .expect_err("bare 401 without OAuth refusal code is retryable");
        assert_eq!(err.kind, LiveErrorKind::Other);

        *mode.lock() = "refuse_400";
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 2_000)
            .expect_err("HTTP 400 invalid_grant signs out");
        assert_eq!(err.kind, LiveErrorKind::SignedOut);

        *mode.lock() = "refuse";
        let err = client
            .fetch_folder_stored(&auth, &net, &state, &folder, true, 2_000)
            .expect_err("refused refresh signs out");
        assert_eq!(err.kind, LiveErrorKind::SignedOut);

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("live_github_token_refreshes")
                .and_then(Value::as_u64),
            Some(2)
        );
        assert_eq!(
            counts
                .get("live_github_refreshes_refused")
                .and_then(Value::as_u64),
            Some(2)
        );
    }

    #[test]
    fn github_unreadable_keychain_and_save_failure_preserve_sign_in() {
        let _telemetry = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join(crate::secrets::ISOLATED_FILE), b"{bad json")
            .expect("write");
        let secrets = SecretStore::isolated(dir.path().to_path_buf());
        let endpoints = Endpoints {
            mock: Some("http://stub".into()),
        };
        let state = LiveState::default();
        let transport = StubTransport::new(Box::new(|_, _, _| reply(200, json!({}))));
        let net = net_with(&transport, &endpoints, &secrets);
        let err = net.github_sign_in(&state).expect_err("unreadable");
        assert_eq!(err.kind, LiveErrorKind::Other);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("live_github_keychain_unreadable")
                .and_then(Value::as_u64),
            Some(1)
        );

        let dir2 = tempfile::tempdir().expect("dir2");
        let secrets2 = SecretStore::isolated(dir2.path().to_path_buf());
        secrets2.set(
            "mock:github",
            &stored_github_tokens(&GithubTokens {
                access_token: "ghu_old".into(),
                refresh_token: Some("ghr_0".into()),
                expires_at: Some(100),
                client_id: Some("Iv1.cid".into()),
            }),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let folder: LiveFolder = serde_json::from_value(json!({
                "id": "f", "profileId": "p", "kind": "pullRequests", "name": "PRs", "sources": ["github"]
            }))
            .expect("folder");
            let refresh_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let calls_c = std::sync::Arc::clone(&refresh_calls);
            let transport2 = StubTransport::new(Box::new(move |_, url, _| {
                if url.ends_with("/login/oauth/access_token") {
                    calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return reply(
                        200,
                        json!({"access_token": "ghu_rotated", "refresh_token": "ghr_rotated", "expires_in": 28800}),
                    );
                }
                reply(200, json!({"data": {"search": {"nodes": []}}}))
            }));
            let net2 = net_with(&transport2, &endpoints, &secrets2);
            let auth2 = Mutex::new(GithubAuth::default());
            let mut client = GithubClient::default();
            std::fs::set_permissions(dir2.path(), std::fs::Permissions::from_mode(0o555))
                .expect("readonly");
            let err = client
                .fetch_folder_stored(&auth2, &net2, &state, &folder, true, 500)
                .expect_err("save fails");
            assert_eq!(err.kind, LiveErrorKind::Other);
            assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            let err2 = client
                .fetch_folder_stored(&auth2, &net2, &state, &folder, true, 600)
                .expect_err("retry still fails without re-refreshing");
            assert_eq!(err2.kind, LiveErrorKind::Other);
            assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            std::fs::set_permissions(dir2.path(), std::fs::Permissions::from_mode(0o755))
                .expect("writable");
            client
                .fetch_folder_stored(&auth2, &net2, &state, &folder, true, 700)
                .expect("recovers without a second refresh");
            assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            let saved =
                github_tokens_of(&secrets2.get("mock:github").expect("saved")).expect("tokens");
            assert_eq!(saved.access_token, "ghu_rotated");
            assert_eq!(saved.refresh_token.as_deref(), Some("ghr_rotated"));
        }
    }

    #[test]
    fn github_counts_follow_originating_consent_across_blocking_and_deferred_saves() {
        let _telemetry = crate::telemetry::test_client::start_isolated(false);
        let dir = tempfile::tempdir().expect("dir");
        let secrets = SecretStore::isolated(dir.path().to_path_buf());
        secrets.set(
            "mock:github",
            &stored_github_tokens(&GithubTokens {
                access_token: "ghu_old".into(),
                refresh_token: Some("ghr_0".into()),
                expires_at: Some(100),
                client_id: Some("Iv1.cid".into()),
            }),
        );
        let endpoints = Endpoints {
            mock: Some("http://stub".into()),
        };
        let state = LiveState::default();
        let folder: LiveFolder = serde_json::from_value(json!({
            "id": "f", "profileId": "p", "kind": "pullRequests", "name": "PRs", "sources": ["github"]
        }))
        .expect("folder");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = std::sync::Arc::new(Mutex::new(release_rx));
        let transport = StubTransport::new(Box::new(move |_, url, _| {
            if url.ends_with("/login/oauth/access_token") {
                let _ = entered_tx.send(());
                let _ = release_rx.lock().recv();
                return reply(
                    200,
                    json!({"access_token": "ghu_new", "refresh_token": "ghr_1", "expires_in": 28800}),
                );
            }
            reply(200, json!({"data": {"search": {"nodes": []}}}))
        }));
        let scope = ardia_telemetry::scope::Carried::here();
        let auth = std::sync::Arc::new(Mutex::new(GithubAuth::default()));
        let auth_t = std::sync::Arc::clone(&auth);
        let secrets_t = SecretStore::isolated(dir.path().to_path_buf());
        let transport_t = std::sync::Arc::clone(&transport);
        let worker = std::thread::spawn(move || {
            scope.run(|| {
                let net = net_with(&transport_t, &endpoints, &secrets_t);
                let mut client = GithubClient::default();
                client.fetch_folder_stored(&auth_t, &net, &state, &folder, true, 500)
            })
        });
        entered_rx.recv().expect("refresh entered");
        ardia_telemetry::set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        release_tx.send(()).expect("release");
        worker
            .join()
            .expect("join")
            .expect("refresh completes after opt-in");
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("live_github_token_refreshes")
                .and_then(Value::as_u64),
            None
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir2 = tempfile::tempdir().expect("dir2");
            let secrets2 = SecretStore::isolated(dir2.path().to_path_buf());
            secrets2.set(
                "mock:github",
                &stored_github_tokens(&GithubTokens {
                    access_token: "ghu_a".into(),
                    refresh_token: Some("ghr_a".into()),
                    expires_at: Some(100),
                    client_id: Some("Iv1.cid".into()),
                }),
            );
            let endpoints2 = Endpoints {
                mock: Some("http://stub".into()),
            };
            let state2 = LiveState::default();
            let folder2: LiveFolder = serde_json::from_value(json!({
                "id": "f", "profileId": "p", "kind": "pullRequests", "name": "PRs", "sources": ["github"]
            }))
            .expect("folder");
            let transport2 = StubTransport::new(Box::new(|_, url, _| {
                if url.ends_with("/login/oauth/access_token") {
                    return reply(
                        200,
                        json!({"access_token": "ghu_b", "refresh_token": "ghr_b", "expires_in": 28800}),
                    );
                }
                reply(200, json!({"data": {"search": {"nodes": []}}}))
            }));
            let net2 = net_with(&transport2, &endpoints2, &secrets2);
            let auth2 = Mutex::new(GithubAuth::default());
            let mut client2 = GithubClient::default();
            std::fs::set_permissions(dir2.path(), std::fs::Permissions::from_mode(0o555))
                .expect("readonly");
            assert!(
                client2
                    .fetch_folder_stored(&auth2, &net2, &state2, &folder2, true, 500)
                    .is_err(),
                "read-only dir fails first save"
            );
            ardia_telemetry::set_sharing(false, ardia_telemetry::SharingSource::Settings, None);
            ardia_telemetry::set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
            let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
            std::fs::set_permissions(dir2.path(), std::fs::Permissions::from_mode(0o755))
                .expect("writable");
            client2
                .fetch_folder_stored(&auth2, &net2, &state2, &folder2, true, 600)
                .expect("deferred save flushes");
            let counts2 = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
            assert_eq!(
                counts2
                    .get("live_github_token_refreshes")
                    .and_then(Value::as_u64),
                None
            );
        }
    }
}
