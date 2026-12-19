use std::collections::BTreeSet;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::error::{Error, Result};
use crate::now_rfc3339;

const TOKEN_NAMESPACE: &str = "nbl_";
const PREFIX_RANDOM_BYTES: usize = 4;
const PREFIX_HEX_LEN: usize = PREFIX_RANDOM_BYTES * 2;
const SECRET_RANDOM_BYTES: usize = 32;
const SECRET_B64_LEN: usize = 43;
const MAX_KEY_NAME_LEN: usize = 128;
const LAST_USED_UPDATE_INTERVAL_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyScope {
    Read,
    Write,
    Sql,
    Admin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyInfo {
    pub id: String,
    pub name: String,
    pub key_prefix: String,
    pub scopes: Vec<ApiKeyScope>,
    pub created_at: String,
    pub revoked_at: Option<String>,
    pub last_used_at: Option<String>,
}

impl ApiKeyInfo {
    pub fn is_revoked(&self) -> bool {
        self.revoked_at.is_some()
    }

    pub fn allows(&self, required: ApiKeyScope) -> bool {
        !self.is_revoked()
            && (self.scopes.contains(&ApiKeyScope::Admin) || self.scopes.contains(&required))
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintedApiKey {
    pub key: ApiKeyInfo,
    pub token: String,
}

impl fmt::Debug for MintedApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MintedApiKey")
            .field("key", &self.key)
            .field("token", &"<redacted>")
            .finish()
    }
}

pub(crate) fn mint_api_key(
    conn: &Connection,
    name: &str,
    scopes: &[ApiKeyScope],
) -> Result<MintedApiKey> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() || trimmed_name.len() > MAX_KEY_NAME_LEN {
        return Err(Error::InvalidApiKey(format!(
            "key name must be 1-{MAX_KEY_NAME_LEN} characters"
        )));
    }
    if scopes.is_empty() {
        return Err(Error::InvalidApiKey(
            "at least one scope is required".to_string(),
        ));
    }

    let unique_scopes: Vec<ApiKeyScope> = scopes
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let mut prefix_bytes = [0u8; PREFIX_RANDOM_BYTES];
    let mut secret_bytes = [0u8; SECRET_RANDOM_BYTES];
    getrandom::fill(&mut prefix_bytes)
        .map_err(|_| Error::Io(std::io::Error::other("CSPRNG failure")))?;
    getrandom::fill(&mut secret_bytes)
        .map_err(|_| Error::Io(std::io::Error::other("CSPRNG failure")))?;

    let prefix_hex = encode_hex_lower(&prefix_bytes);
    let secret_b64 = URL_SAFE_NO_PAD.encode(secret_bytes);
    let key_prefix = format!("{TOKEN_NAMESPACE}{prefix_hex}");
    let token = format!("{key_prefix}_{secret_b64}");
    let key_hash = hash_token(&token);

    let id = Uuid::now_v7().to_string();
    let created_at = now_rfc3339();
    let scopes_json = serde_json::to_string(&unique_scopes)?;

    conn.execute(
        "INSERT INTO _niblet_api_keys \
         (id, name, key_prefix, key_hash, scopes_json, created_at, revoked_at, last_used_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL)",
        params![
            id,
            trimmed_name,
            key_prefix,
            key_hash,
            scopes_json,
            created_at
        ],
    )?;

    Ok(MintedApiKey {
        key: ApiKeyInfo {
            id,
            name: trimmed_name.to_string(),
            key_prefix,
            scopes: unique_scopes,
            created_at,
            revoked_at: None,
            last_used_at: None,
        },
        token,
    })
}

pub(crate) fn list_api_keys(conn: &Connection) -> Result<Vec<ApiKeyInfo>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, key_prefix, scopes_json, created_at, revoked_at, last_used_at \
         FROM _niblet_api_keys ORDER BY created_at ASC, id ASC",
    )?;
    let rows = stmt.query_map([], extract_info_tuple)?;

    let mut keys = Vec::new();
    for row in rows {
        keys.push(decode_info(row?)?);
    }
    Ok(keys)
}

pub(crate) fn revoke_api_key(conn: &Connection, id: &str) -> Result<ApiKeyInfo> {
    let existing = conn
        .query_row(
            "SELECT id, name, key_prefix, scopes_json, created_at, revoked_at, last_used_at \
             FROM _niblet_api_keys WHERE id = ?1",
            [id],
            extract_info_tuple,
        )
        .optional()?;

    let mut info = match existing {
        Some(tuple) => decode_info(tuple)?,
        None => return Err(Error::NotFound),
    };

    if info.revoked_at.is_none() {
        let now = now_rfc3339();
        conn.execute(
            "UPDATE _niblet_api_keys SET revoked_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        info.revoked_at = Some(now);
    }

    Ok(info)
}

pub(crate) fn verify_api_key(conn: &Connection, token: &str) -> Result<ApiKeyInfo> {
    let Some(key_prefix) = parse_token_prefix(token) else {
        return Err(Error::Unauthorized);
    };

    let candidate_hash = hash_token(token);

    let mut stmt = conn.prepare(
        "SELECT id, name, key_prefix, key_hash, scopes_json, created_at, revoked_at, last_used_at \
         FROM _niblet_api_keys WHERE key_prefix = ?1",
    )?;
    let rows = stmt.query_map([&key_prefix], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<String>>(6)?,
            row.get::<_, Option<String>>(7)?,
        ))
    })?;

    let mut matched: Option<InfoTuple> = None;
    for row in rows {
        let (id, name, prefix, stored_hash, scopes_json, created_at, revoked_at, last_used_at) =
            row?;
        let hashes_equal = bool::from(candidate_hash.as_bytes().ct_eq(stored_hash.as_bytes()));
        if hashes_equal && matched.is_none() {
            matched = Some((
                id,
                name,
                prefix,
                scopes_json,
                created_at,
                revoked_at,
                last_used_at,
            ));
        }
    }
    drop(stmt);

    let Some(tuple) = matched else {
        return Err(Error::Unauthorized);
    };

    let mut info = decode_info(tuple)?;
    if info.is_revoked() {
        return Err(Error::KeyRevoked);
    }

    let now = chrono::Utc::now();
    if should_update_last_used(info.last_used_at.as_deref(), now) {
        let now_str = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        if conn
            .execute(
                "UPDATE _niblet_api_keys SET last_used_at = ?1 WHERE id = ?2",
                params![now_str, info.id],
            )
            .is_ok()
        {
            info.last_used_at = Some(now_str);
        }
    }

    Ok(info)
}

fn should_update_last_used(last_used_at: Option<&str>, now: chrono::DateTime<chrono::Utc>) -> bool {
    let Some(raw) = last_used_at else {
        return true;
    };
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return true;
    };
    now.signed_duration_since(parsed.with_timezone(&chrono::Utc))
        >= chrono::Duration::seconds(LAST_USED_UPDATE_INTERVAL_SECS)
}

fn parse_token_prefix(token: &str) -> Option<String> {
    let rest = token.strip_prefix(TOKEN_NAMESPACE)?;
    let (prefix_hex, secret) = rest.split_once('_')?;
    if prefix_hex.len() != PREFIX_HEX_LEN
        || !prefix_hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    if secret.len() != SECRET_B64_LEN
        || !secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(format!("{TOKEN_NAMESPACE}{prefix_hex}"))
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    encode_hex_lower(&digest)
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

type InfoTuple = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

fn extract_info_tuple(row: &rusqlite::Row<'_>) -> rusqlite::Result<InfoTuple> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

fn decode_info(tuple: InfoTuple) -> Result<ApiKeyInfo> {
    let (id, name, key_prefix, scopes_json, created_at, revoked_at, last_used_at) = tuple;
    let scopes: Vec<ApiKeyScope> = serde_json::from_str(&scopes_json)?;
    Ok(ApiKeyInfo {
        id,
        name,
        key_prefix,
        scopes,
        created_at,
        revoked_at,
        last_used_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::open_rw_connection;
    use tempfile::tempdir;

    #[test]
    fn should_update_last_used_respects_60s_interval() {
        let now = chrono::Utc::now();
        assert!(should_update_last_used(None, now));
        assert!(should_update_last_used(Some("not-a-timestamp"), now));

        let recent = (now - chrono::Duration::seconds(30))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        assert!(!should_update_last_used(Some(&recent), now));

        let almost = (now - chrono::Duration::seconds(59))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        assert!(!should_update_last_used(Some(&almost), now));

        let exact = (now - chrono::Duration::seconds(60))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        assert!(should_update_last_used(Some(&exact), now));

        let old = (now - chrono::Duration::seconds(120))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        assert!(should_update_last_used(Some(&old), now));
    }

    #[test]
    fn verify_api_key_throttles_writes_and_survives_write_failure() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("test.sqlite");
        let conn = open_rw_connection(&db_path).unwrap();

        let minted = mint_api_key(&conn, "reader", &[ApiKeyScope::Read]).unwrap();

        let first = verify_api_key(&conn, &minted.token).unwrap();
        assert!(first.last_used_at.is_some());

        std::thread::sleep(std::time::Duration::from_millis(10));
        let second = verify_api_key(&conn, &minted.token).unwrap();
        assert_eq!(second.last_used_at, first.last_used_at);

        let old_ts = (chrono::Utc::now() - chrono::Duration::seconds(120))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        conn.execute(
            "UPDATE _niblet_api_keys SET last_used_at = ?1 WHERE id = ?2",
            params![old_ts, minted.key.id],
        )
        .unwrap();

        let refreshed = verify_api_key(&conn, &minted.token).unwrap();
        assert_ne!(refreshed.last_used_at.as_deref(), Some(old_ts.as_str()));

        conn.execute(
            "UPDATE _niblet_api_keys SET last_used_at = NULL WHERE id = ?1",
            [&minted.key.id],
        )
        .unwrap();
        conn.execute_batch("PRAGMA query_only = ON;").unwrap();

        let ro_verified = verify_api_key(&conn, &minted.token).unwrap();
        assert_eq!(ro_verified.id, minted.key.id);
        assert!(ro_verified.last_used_at.is_none());
    }
}
