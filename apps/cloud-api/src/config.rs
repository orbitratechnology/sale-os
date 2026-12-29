use base64::Engine;

/// Settings, from the Worker's variables and secrets or from environment variables. Secrets
/// never come from files in the repository.
#[derive(Debug, Clone)]
pub struct Config {
    /// `POS_DEBUG_ROUTES=1` mounts `/v1/_debug/*`. Never enabled in production.
    pub debug_routes: bool,
    /// `POS_MIN_APP_VERSION`, default `0.1.0`.
    pub min_app_version: String,
    /// `POS_LATEST_APP_VERSION`, default this build's version.
    pub latest_app_version: String,
    /// `POS_UPDATE_URL`, optional.
    pub update_url: Option<String>,
    /// `POS_DELETION_GRACE_DAYS` (E19-T10), default 30: how long a requested business
    /// deletion can be cancelled before its data is removed.
    pub deletion_grace_days: u32,
    /// `POS_BACKUP_LIMIT_MB`, default 9000: no more backups are taken once all businesses'
    /// would pass it. The object store's free 10 GB are charged for beyond that, not refused.
    pub backup_limit_bytes: i64,
    /// `POS_JWT_SIGNING_KEY` (a secret): the Ed25519 private seed (32 bytes, base64).
    pub jwt_signing_key: [u8; 32],
    /// `POS_JWT_ISSUER`, default `sale-os`.
    pub jwt_issuer: String,
    /// `POS_ARGON2_MEMORY_KIB` and `POS_ARGON2_PASSES` (ADR-013 defaults: 65536, 3).
    pub argon2_memory_kib: u32,
    pub argon2_passes: u32,
    /// The header in which the platform names the caller's address, set by the host alone:
    /// anyone could send it where no platform overwrites it.
    pub address_header: Option<&'static str>,
}

fn number(name: &str, value: Option<String>, default: u32) -> anyhow::Result<u32> {
    value.map_or(Ok(default), |v| {
        v.parse().map_err(|e| anyhow::anyhow!("{name}: {e}"))
    })
}

impl Config {
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |k: &str| get(k).filter(|s| !s.is_empty());
        let seed = get("POS_JWT_SIGNING_KEY")
            .ok_or_else(|| anyhow::anyhow!("POS_JWT_SIGNING_KEY is required (32 bytes, base64)"))?;
        Ok(Self {
            debug_routes: matches!(get("POS_DEBUG_ROUTES").as_deref(), Some("1" | "true" | "yes")),
            min_app_version: get("POS_MIN_APP_VERSION").unwrap_or_else(|| "0.1.0".to_owned()),
            latest_app_version: get("POS_LATEST_APP_VERSION")
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned()),
            update_url: get("POS_UPDATE_URL"),
            deletion_grace_days: number("POS_DELETION_GRACE_DAYS", get("POS_DELETION_GRACE_DAYS"), 30)?,
            backup_limit_bytes: 1_000_000
                * i64::from(number("POS_BACKUP_LIMIT_MB", get("POS_BACKUP_LIMIT_MB"), 9000)?),
            jwt_signing_key: base64::engine::general_purpose::STANDARD
                .decode(seed.trim())
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| anyhow::anyhow!("POS_JWT_SIGNING_KEY: expected 32 bytes, base64"))?,
            jwt_issuer: get("POS_JWT_ISSUER").unwrap_or_else(|| "sale-os".to_owned()),
            argon2_memory_kib: number("POS_ARGON2_MEMORY_KIB", get("POS_ARGON2_MEMORY_KIB"), 65_536)?,
            argon2_passes: number("POS_ARGON2_PASSES", get("POS_ARGON2_PASSES"), 3)?,
            address_header: None,
        })
    }

    /// Configuration for tests: debug routes on, a fixed signing key and a cheap Argon2 cost
    /// (the production cost is ADR-013's).
    pub fn for_tests() -> Self {
        Self::from_lookup(|k| match k {
            "POS_DEBUG_ROUTES" => Some("1".to_owned()),
            // 32 bytes of 0x2a.
            "POS_JWT_SIGNING_KEY" => Some("KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=".to_owned()),
            "POS_ARGON2_MEMORY_KIB" => Some("1024".to_owned()),
            "POS_ARGON2_PASSES" => Some("1".to_owned()),
            _ => None,
        })
        .expect("valid test config")
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn a_cloud_without_a_signing_key_does_not_start() {
        for key in [None, Some(""), Some("c2hvcnQ=")] {
            let config = Config::from_lookup(|k| {
                (k == "POS_JWT_SIGNING_KEY")
                    .then_some(key)
                    .flatten()
                    .map(str::to_owned)
            });
            assert!(config.is_err(), "{key:?}");
        }
    }
}
