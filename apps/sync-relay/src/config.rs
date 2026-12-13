use std::collections::HashMap;

pub const DEFAULT_PORT: u16 = 4321;
pub const DEFAULT_QUOTA_BYTES: u64 = 50 * 1024 * 1024;
pub const DEFAULT_RETENTION_DAYS: u64 = 365;
pub const DEFAULT_MAX_BLOB_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_INLINE_MAX_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_DEVICES: usize = 32;
pub const DEFAULT_MAX_SCOPES: usize = 64;
pub const DEFAULT_RATE_LIMIT_PER_MIN: u32 = 240;
pub const DEFAULT_PAIR_RATE_PER_MIN: u32 = 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid relay configuration: {0}")]
pub struct ConfigError(pub String);

#[derive(Debug, Clone)]
pub struct RelayConfig {
    pub host: String,
    pub port: u16,
    pub public_url: String,
    pub database_url: Option<String>,
    pub objects_url: Option<String>,
    pub client_ip_header: Option<String>,
    pub quota_bytes: u64,
    pub retention_days: u64,
    pub max_blob_bytes: usize,
    pub inline_max_bytes: usize,
    pub max_devices: usize,
    pub max_scopes: usize,
    pub rate_limit_per_min: u32,
    pub pair_rate_per_min: u32,
    pub allow_memory_store: bool,
}

impl RelayConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        let map: HashMap<String, String> = std::env::vars().collect();
        Self::from_map(&map)
    }

    pub fn from_map(env: &HashMap<String, String>) -> Result<Self, ConfigError> {
        let host = env
            .get("HOST")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "0.0.0.0".to_owned());
        let port = parse_opt(env, "PORT", DEFAULT_PORT)?;
        let public_url = env
            .get("RELAY_PUBLIC_URL")
            .cloned()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
        if !public_url.starts_with("https://") && !is_loopback_http(&public_url) {
            return Err(ConfigError(
                "RELAY_PUBLIC_URL must use https:// (or http:// on loopback)".to_owned(),
            ));
        }

        let database_url = resolve_database_url(env)?;
        let allow_memory_store = env
            .get("RELAY_MEMORY_STORE")
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        if database_url.is_none() && !allow_memory_store {
            return Err(ConfigError(
                "DATABASE_URL (or PGHOST/PGUSER/PGPASSWORD/PGDATABASE) is required unless RELAY_MEMORY_STORE=1"
                    .to_owned(),
            ));
        }

        let objects_url = env
            .get("OBJECTS_URL")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                env.get("OBJECTS_HOST")
                    .filter(|s| !s.is_empty())
                    .map(|h| format!("http://{h}:8888"))
            });

        let client_ip_header = env
            .get("RELAY_CLIENT_IP_HEADER")
            .cloned()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());

        Ok(RelayConfig {
            host,
            port,
            public_url: public_url.trim_end_matches('/').to_owned(),
            database_url,
            objects_url,
            client_ip_header,
            quota_bytes: parse_opt(env, "RELAY_QUOTA_BYTES", DEFAULT_QUOTA_BYTES)?,
            retention_days: parse_opt(env, "RELAY_RETENTION_DAYS", DEFAULT_RETENTION_DAYS)?,
            max_blob_bytes: parse_opt(env, "RELAY_MAX_BLOB_BYTES", DEFAULT_MAX_BLOB_BYTES)?,
            inline_max_bytes: parse_opt(env, "RELAY_INLINE_MAX_BYTES", DEFAULT_INLINE_MAX_BYTES)?,
            max_devices: parse_opt(env, "RELAY_MAX_DEVICES", DEFAULT_MAX_DEVICES)?,
            max_scopes: parse_opt(env, "RELAY_MAX_SCOPES", DEFAULT_MAX_SCOPES)?,
            rate_limit_per_min: parse_opt(
                env,
                "RELAY_RATE_LIMIT_PER_MIN",
                DEFAULT_RATE_LIMIT_PER_MIN,
            )?,
            pair_rate_per_min: parse_opt(
                env,
                "RELAY_PAIR_RATE_PER_MIN",
                DEFAULT_PAIR_RATE_PER_MIN,
            )?,
            allow_memory_store,
        })
    }

    pub fn for_tests(public_url: String) -> Self {
        RelayConfig {
            host: "127.0.0.1".to_owned(),
            port: 0,
            public_url: public_url.trim_end_matches('/').to_owned(),
            database_url: None,
            objects_url: None,
            client_ip_header: None,
            quota_bytes: DEFAULT_QUOTA_BYTES,
            retention_days: DEFAULT_RETENTION_DAYS,
            max_blob_bytes: DEFAULT_MAX_BLOB_BYTES,
            inline_max_bytes: DEFAULT_INLINE_MAX_BYTES,
            max_devices: DEFAULT_MAX_DEVICES,
            max_scopes: DEFAULT_MAX_SCOPES,
            rate_limit_per_min: 10_000,
            pair_rate_per_min: 1_000,
            allow_memory_store: true,
        }
    }
}

fn parse_opt<T: std::str::FromStr>(
    env: &HashMap<String, String>,
    key: &str,
    default: T,
) -> Result<T, ConfigError> {
    match env.get(key).filter(|s| !s.is_empty()) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<T>()
            .map_err(|_| ConfigError(format!("{key} has invalid value"))),
    }
}

fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn resolve_database_url(env: &HashMap<String, String>) -> Result<Option<String>, ConfigError> {
    if let Some(url) = env.get("DATABASE_URL").filter(|s| !s.is_empty()) {
        return Ok(Some(url.clone()));
    }
    let Some(host) = env.get("PGHOST").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let port = env
        .get("PGPORT")
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or("5432");
    let user = env
        .get("PGUSER")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ConfigError("PGUSER is required with PGHOST".to_owned()))?;
    let password = env
        .get("PGPASSWORD")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ConfigError("PGPASSWORD is required with PGHOST".to_owned()))?;
    let db = env
        .get("PGDATABASE")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ConfigError("PGDATABASE is required with PGHOST".to_owned()))?;
    Ok(Some(format!(
        "postgres://{user}:{password}@{host}:{port}/{db}"
    )))
}
