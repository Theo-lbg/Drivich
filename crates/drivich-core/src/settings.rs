// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Theo-lbg

//! Instance settings stored as JSON in the `settings` table.

use crate::db::Pool;
use crate::error::{CoreError, Result};
use serde_json::Value;

pub async fn get(pool: &Pool, key: &str) -> Result<Option<Value>> {
    Ok(
        sqlx::query_scalar("SELECT value FROM settings WHERE key = $1")
            .bind(key)
            .fetch_optional(pool)
            .await?,
    )
}

pub async fn set(pool: &Pool, key: &str, value: &Value) -> Result<()> {
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES ($1, $2) \
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn get_bool(pool: &Pool, key: &str, default: bool) -> Result<bool> {
    Ok(get(pool, key)
        .await?
        .and_then(|v| v.as_bool())
        .unwrap_or(default))
}

pub async fn get_i64(pool: &Pool, key: &str) -> Result<Option<i64>> {
    Ok(get(pool, key).await?.and_then(|v| v.as_i64()))
}

pub const ALLOW_SIGNUP: &str = "allow_signup";
pub const DEFAULT_QUOTA: &str = "default_quota_bytes";
pub const IMMICH_URL: &str = "immich_url";
/// Set once the first administrator exists; never cleared by the application.
pub const SETUP_COMPLETE: &str = "setup_complete";

/// An instance setting fixed by an environment variable (`DRIVICH_CONFIG_<KEY>`).
/// The server writes it to the database at startup, so every reader sees it,
/// and the administration page shows it read-only. Removing the variable keeps
/// the last value but makes it editable again.
#[derive(Clone, Debug, PartialEq)]
pub struct Override {
    pub key: &'static str,
    pub env: &'static str,
    pub value: Value,
}

/// Settings that can be fixed by the environment, with their variable.
pub const OVERRIDABLE: [(&str, &str); 3] = [
    (ALLOW_SIGNUP, "DRIVICH_CONFIG_ALLOW_SIGNUP"),
    (DEFAULT_QUOTA, "DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES"),
    (IMMICH_URL, "DRIVICH_CONFIG_IMMICH_URL"),
];

/// Read the overrides through `lookup` (the process environment in production).
/// An empty variable counts as unset, since compose files pass `${VAR:-}`;
/// `none` clears the default quota or the Immich address. An invalid value is
/// an error: the server refuses to start rather than ignore it.
pub fn overrides_from(lookup: impl Fn(&str) -> Option<String>) -> Result<Vec<Override>> {
    let mut out = Vec::new();
    for (key, env) in OVERRIDABLE {
        let Some(raw) = lookup(env) else { continue };
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let none = raw.eq_ignore_ascii_case("none");
        let invalid = |what: &str| CoreError::bad(format!("{env}: {what}, got {raw:?}"));
        let value = match key {
            ALLOW_SIGNUP => match raw.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Value::Bool(true),
                "false" | "0" | "no" => Value::Bool(false),
                _ => return Err(invalid("expected true or false")),
            },
            DEFAULT_QUOTA if none => Value::Null,
            DEFAULT_QUOTA => match raw.parse::<i64>() {
                Ok(n) if n >= 0 => Value::from(n),
                _ => return Err(invalid("expected a number of bytes or none")),
            },
            _ if none => Value::Null,
            _ => Value::String(
                crate::users::normalize_external_url(raw)
                    .map_err(|e| CoreError::bad(format!("{env}: {e}")))?,
            ),
        };
        out.push(Override { key, env, value });
    }
    Ok(out)
}

/// Write the overrides to the database (at server startup).
pub async fn apply_overrides(pool: &Pool, overrides: &[Override]) -> Result<()> {
    for o in overrides {
        set(pool, o.key, &o.value).await?;
    }
    Ok(())
}

/// The Immich address to show to `user`: their own, else the server default.
pub async fn effective_immich_url(pool: &Pool, personal: Option<&str>) -> Result<Option<String>> {
    if let Some(u) = personal.filter(|s| !s.is_empty()) {
        return Ok(Some(u.to_string()));
    }
    Ok(get(pool, IMMICH_URL)
        .await?
        .and_then(|v| v.as_str().map(String::from))
        .filter(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(pairs: &[(&str, &str)]) -> Result<Vec<Override>> {
        let map: std::collections::HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        overrides_from(|k| map.get(k).cloned())
    }

    #[test]
    fn unset_or_empty_variables_fix_nothing() {
        assert!(read(&[]).unwrap().is_empty());
        let blank = [
            ("DRIVICH_CONFIG_ALLOW_SIGNUP", " "),
            ("DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES", ""),
        ];
        assert!(read(&blank).unwrap().is_empty());
    }

    #[test]
    fn values_are_parsed_per_setting() {
        let o = read(&[
            ("DRIVICH_CONFIG_ALLOW_SIGNUP", "TRUE"),
            ("DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES", "1073741824"),
            ("DRIVICH_CONFIG_IMMICH_URL", "https://photos.example/"),
        ])
        .unwrap();
        let by_key = |k: &str| o.iter().find(|x| x.key == k).unwrap().value.clone();
        assert_eq!(by_key(ALLOW_SIGNUP), json!(true));
        assert_eq!(by_key(DEFAULT_QUOTA), json!(1_073_741_824));
        assert!(
            by_key(IMMICH_URL)
                .as_str()
                .unwrap()
                .starts_with("https://photos.example")
        );
        assert_eq!(o[0].env, "DRIVICH_CONFIG_ALLOW_SIGNUP");

        let o = read(&[
            ("DRIVICH_CONFIG_ALLOW_SIGNUP", "no"),
            ("DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES", "None"),
            ("DRIVICH_CONFIG_IMMICH_URL", "none"),
        ])
        .unwrap();
        let values: Vec<Value> = o.into_iter().map(|x| x.value).collect();
        assert_eq!(values, vec![json!(false), Value::Null, Value::Null]);
    }

    #[test]
    fn invalid_values_are_errors_naming_the_variable() {
        for (env, raw) in [
            ("DRIVICH_CONFIG_ALLOW_SIGNUP", "maybe"),
            ("DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES", "-1"),
            ("DRIVICH_CONFIG_DEFAULT_QUOTA_BYTES", "10GB"),
            ("DRIVICH_CONFIG_IMMICH_URL", "javascript:alert(1)"),
        ] {
            let err = read(&[(env, raw)]).unwrap_err().to_string();
            assert!(err.contains(env), "{err}");
        }
    }
}
