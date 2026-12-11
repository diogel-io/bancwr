//! Schema and data migrations, versioned with SQLite's `PRAGMA user_version` (#24).
//!
//! `Database::new` creates any missing tables, then applies every migration above the stored
//! version, in order, each in its own transaction that also records the new version. A failure
//! stops startup rather than leave the bunker running on a half-migrated database. To change the
//! schema or stored data, append a migration; never edit or reorder one that has shipped.

use std::collections::HashMap;

use rusqlite::{params, Connection, Transaction};
use tracing::{info, warn};

use crate::audit::db_time;
use crate::registry::{canonical_pubkey, Role};

type Migration = fn(&Transaction) -> anyhow::Result<()>;

/// Index + 1 is the `user_version` each migration leaves the database at.
const MIGRATIONS: &[(&str, Migration)] = &[
    ("rename roles to administrator, user and signer", rename_roles),
    ("store pubkeys as lowercase hex", canonicalise_pubkeys),
    ("persist NIP-46 connection tokens and connections", nip46_connections),
    ("record who revoked a NIP-46 connection", nip46_revoked_by),
    ("record the member and connection a signature was for", signing_log_member),
    ("store the bunker's own NIP-46 relays", bunker_relays),
    ("replace the roles with administrator, signer and viewer", admin_signer_viewer_roles),
    ("record audit events", audit_events),
    ("normalise signing log timestamps", normalise_log_timestamps),
    ("let NIP-46 connections expire", nip46_connection_lifetime),
    ("limit NIP-46 request rates", nip46_rate_limit),
    ("hold chosen kinds for approval", nip46_approval_perms),
    ("hold several identities", identities),
    ("record the senders of NIP-46 requests", nip46_senders),
    ("make every viewer a signer", viewers_become_signers),
    ("retire identities", retire_identities),
    ("connect apps from their nostrconnect:// codes", nostrconnect_connections),
    ("mark signatures made from the console", console_signatures),
    ("group identities into departments", departments),
    ("remember handled NIP-46 requests", nip46_handled_events),
    ("ask before refusing ungranted requests", nip46_ask_ungranted),
    ("keep members' bunker sessions", member_sessions),
    ("let a member own an identity", owned_identities),
    ("end what members issued for others and no longer manage", issued_without_authority),
];

/// The version a fully migrated database is at.
pub const LATEST_VERSION: usize = MIGRATIONS.len();

pub fn run(conn: &mut Connection) -> anyhow::Result<()> {
    let current: usize = conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))? as usize;
    for (index, (name, migrate)) in MIGRATIONS.iter().enumerate().skip(current) {
        let version = index + 1;
        let tx = conn.transaction()?;
        migrate(&tx).map_err(|e| anyhow::anyhow!("Migration {} ({}) failed: {}", version, name, e))?;
        tx.pragma_update(None, "user_version", version as i64)?;
        tx.commit()?;
        info!("Applied database migration {}: {}", version, name);
    }
    Ok(())
}

/// 1. `admin` becomes `administrator` and `viewer` becomes `user`; `signer` is unchanged. (#77's
///    migration 7 later maps these to administrator, signer and viewer.) Any
///    other value is left as it is and logged: it grants no access until an administrator fixes it.
fn rename_roles(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute("UPDATE team_members SET role = 'administrator' WHERE role = 'admin'", [])?;
    tx.execute("UPDATE team_members SET role = 'user' WHERE role = 'viewer'", [])?;

    let mut stmt = tx.prepare("SELECT name, role FROM team_members")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    for row in rows {
        let (name, role) = row?;
        if role.parse::<Role>().is_err() {
            warn!("Team member '{}' has an unrecognised role '{}' and cannot sign in until it is corrected", name, role);
        }
    }
    Ok(())
}

/// 2. Every pubkey becomes lowercase hex. Before #24 anything starting `npub1` was accepted and
///    stored as given, so the same key could be stored twice under two encodings, which the UNIQUE
///    constraint could not see. For each key the oldest row is kept and later duplicates are deleted
///    and logged. A value that is not a valid key is left as it is and logged: it never matches.
fn canonicalise_pubkeys(tx: &Transaction) -> anyhow::Result<()> {
    struct Row {
        id: String,
        name: String,
        role: String,
        pubkey: String,
    }
    let rows: Vec<Row> = {
        let mut stmt = tx.prepare("SELECT id, name, role, pubkey FROM team_members ORDER BY created_at ASC, id ASC")?;
        let mapped = stmt.query_map([], |row| {
            Ok(Row { id: row.get(0)?, name: row.get(1)?, role: row.get(2)?, pubkey: row.get(3)? })
        })?;
        mapped.collect::<Result<_, _>>()?
    };

    // Oldest first, so the first row seen for a key is the one kept.
    let mut kept: HashMap<String, String> = HashMap::new();
    let mut updates: Vec<(String, String)> = Vec::new();
    for row in &rows {
        let Ok(hex) = canonical_pubkey(&row.pubkey) else {
            warn!("Team member '{}' has an invalid pubkey '{}' and cannot sign in until it is corrected", row.name, row.pubkey);
            continue;
        };
        if let Some(kept_name) = kept.get(&hex) {
            tx.execute("DELETE FROM team_members WHERE id = ?1", params![row.id])?;
            warn!(
                "Removed team member '{}' ({}): the same key is already registered as '{}'",
                row.name, row.role, kept_name
            );
            continue;
        }
        kept.insert(hex.clone(), row.name.clone());
        if hex != row.pubkey {
            updates.push((row.id.clone(), hex));
        }
    }
    // After the deletes, so no rewrite collides with a duplicate still present.
    for (id, hex) in updates {
        tx.execute("UPDATE team_members SET pubkey = ?1 WHERE id = ?2", params![hex, id])?;
    }
    Ok(())
}

/// 3. NIP-46 connection tokens and connections (#53): a client connects only with a single-use
///    token an administrator issued for a vault member, and the connection is kept (it used to
///    live in memory) and attributed to that member. Secrets are stored as SHA-256 hashes.
fn nip46_connections(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE nip46_tokens (
            id TEXT PRIMARY KEY,
            secret_hash TEXT NOT NULL UNIQUE,
            for_pubkey TEXT NOT NULL,
            issued_by TEXT NOT NULL,
            label TEXT NOT NULL,
            perms TEXT NOT NULL,
            created_at TEXT NOT NULL,
            expires_at TEXT NOT NULL,
            used_at TEXT,
            revoked_at TEXT
        );
        CREATE INDEX idx_nip46_tokens_for ON nip46_tokens(for_pubkey);

        CREATE TABLE nip46_connections (
            id TEXT PRIMARY KEY,
            client_pubkey TEXT NOT NULL,
            token_id TEXT NOT NULL REFERENCES nip46_tokens(id),
            for_pubkey TEXT NOT NULL,
            perms TEXT NOT NULL,
            client_name TEXT,
            client_url TEXT,
            client_image TEXT,
            connected_at TEXT NOT NULL,
            last_used_at TEXT,
            revoked_at TEXT,
            revoked_reason TEXT
        );
        CREATE INDEX idx_nip46_connections_for ON nip46_connections(for_pubkey);
        -- One active connection per client key.
        CREATE UNIQUE INDEX idx_nip46_connections_active_client
            ON nip46_connections(client_pubkey) WHERE revoked_at IS NULL;",
    )?;
    Ok(())
}

/// 4. Who revoked a NIP-46 connection (#31): a member may now revoke connections made for them,
///    and an administrator any, so the record names the key that did. Empty for a connection that
///    ended any other way (logout, replaced, member removed).
fn nip46_revoked_by(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch("ALTER TABLE nip46_connections ADD COLUMN revoked_by TEXT;")?;
    Ok(())
}

/// 5. The member and connection each signature was for (diogel-io/workspace#38). `pubkey` has
///    always held the NIP-46 client's key, which the console showed as the member. Existing rows
///    are attributed to the connection that client held when it signed: connected at or before the
///    signature, and not revoked before it. A row no connection accounts for keeps NULLs.
fn signing_log_member(tx: &Transaction) -> anyhow::Result<()> {
    // Added only when missing, so a database whose version was rewound re-runs this cleanly.
    let columns: Vec<String> = tx
        .prepare("SELECT name FROM pragma_table_info('signing_logs')")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    for column in ["member_pubkey", "connection_id"] {
        if !columns.iter().any(|c| c == column) {
            tx.execute_batch(&format!("ALTER TABLE signing_logs ADD COLUMN {} TEXT;", column))?;
        }
    }
    // julianday, not text comparison: RFC 3339 timestamps vary in their fractional digits.
    tx.execute_batch(
        "UPDATE signing_logs SET connection_id = (
             SELECT c.id FROM nip46_connections c
             WHERE c.client_pubkey = signing_logs.pubkey
               AND julianday(c.connected_at) <= julianday(signing_logs.timestamp)
               AND (c.revoked_at IS NULL OR julianday(c.revoked_at) >= julianday(signing_logs.timestamp))
             ORDER BY julianday(c.connected_at) DESC
             LIMIT 1
         );
         UPDATE signing_logs SET member_pubkey = (
             SELECT c.for_pubkey FROM nip46_connections c WHERE c.id = signing_logs.connection_id
         )
         WHERE connection_id IS NOT NULL;",
    )?;
    let unattributed: i64 =
        tx.query_row("SELECT count(*) FROM signing_logs WHERE connection_id IS NULL", [], |row| row.get(0))?;
    if unattributed > 0 {
        warn!("{} signing log entries could not be attributed to a NIP-46 connection; they show no member", unattributed);
    }
    Ok(())
}

/// 6. The bunker's own NIP-46 relays (#78), as an administrator sets them in the console: kept
///    here, never published to Nostr, and in force unless NIP46_RELAYS overrides them. `position`
///    keeps the administrator's order, which is the order of the relays in a `bunker://` string.
///    `IF NOT EXISTS`, so a database whose version was rewound re-runs this cleanly.
fn bunker_relays(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS bunker_relays (
            url TEXT PRIMARY KEY,
            position INTEGER NOT NULL,
            added_by TEXT NOT NULL,
            added_at TEXT NOT NULL
        );",
    )?;
    Ok(())
}

/// 7. The roles become administrator, signer and viewer (#77), replacing #24's administrator, user
///    and signer. Least privilege: today's `signer` becomes `viewer` first, then `user` becomes
///    `signer`, in that order so no member is mapped twice; `administrator` is unchanged. A viewer
///    never holds a NIP-46 connection, so every active connection of a member who is now a viewer
///    is revoked (`role_changed`), and their unused tokens with it. Every change is logged.
///
///    The mapping is recorded in `role_migrations`, and is skipped when already recorded: a
///    database whose version was rewound re-runs this, and running the mapping twice would turn
///    the signers it made into viewers. The revocation is idempotent and always runs.
fn admin_signer_viewer_roles(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS role_migrations (
            name TEXT PRIMARY KEY,
            applied_at TEXT NOT NULL
        );",
    )?;
    let applied: bool =
        tx.query_row("SELECT EXISTS(SELECT 1 FROM role_migrations WHERE name = '77')", [], |row| row.get(0))?;
    let now = chrono::Utc::now().to_rfc3339();

    if !applied {
        // (name, from, to): read before any update, so each member is logged with their old role.
        let changes: Vec<(String, String, &str)> = {
            let mut stmt = tx.prepare("SELECT name, role FROM team_members WHERE role IN ('signer', 'user')")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
            rows.map(|row| row.map(|(name, role)| {
                let to = if role == "signer" { "viewer" } else { "signer" };
                (name, role, to)
            }))
            .collect::<Result<_, _>>()?
        };
        // Signer to viewer first: the other order would turn every user into a viewer.
        tx.execute("UPDATE team_members SET role = 'viewer' WHERE role = 'signer'", [])?;
        tx.execute("UPDATE team_members SET role = 'signer' WHERE role = 'user'", [])?;
        for (name, from, to) in &changes {
            info!("Team member '{}' changed role from {} to {} (#77)", name, from, to);
        }
        tx.execute("INSERT INTO role_migrations (name, applied_at) VALUES ('77', ?1)", params![now])?;
    }

    // Viewers cannot sign: end what they hold. Read first, to log each one.
    let revoked: Vec<(String, String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT c.id, m.name, COALESCE(c.client_name, c.client_pubkey) FROM nip46_connections c
             JOIN team_members m ON m.pubkey = c.for_pubkey
             WHERE c.revoked_at IS NULL AND m.role = 'viewer'",
        )?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    for (id, member, client) in &revoked {
        tx.execute(
            "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = 'role_changed' WHERE id = ?1",
            params![id, now],
        )?;
        warn!("Revoked NIP-46 connection {} ({}) of '{}': viewers cannot sign (#77)", id, client, member);
    }
    let tokens = tx.execute(
        "UPDATE nip46_tokens SET revoked_at = ?1
         WHERE revoked_at IS NULL AND used_at IS NULL
           AND for_pubkey IN (SELECT pubkey FROM team_members WHERE role = 'viewer')",
        params![now],
    )?;
    if tokens > 0 {
        warn!("Revoked {} unused NIP-46 connection tokens issued for members who are now viewers (#77)", tokens);
    }
    Ok(())
}

/// 8. Audit events (#96): who issued and revoked tokens, made and revoked connections, and
///    changed the team, the relays and the log's retention, beside the signing log. `member_name`
///    is the member's name when the event was recorded, so it survives their removal.
///
///    What the existing tables already say is backfilled: each token's issue and revocation, and
///    each connection's creation and revocation, with the actor where a column records one.
///    Members are not: their history before this migration is not known. Backfilled rows have
///    ids derived from the row they describe, so a database whose version was rewound re-runs this
///    without duplicating them.
fn audit_events(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS audit_events (
            id TEXT PRIMARY KEY,
            action TEXT NOT NULL,
            timestamp TEXT NOT NULL,
            actor_pubkey TEXT,
            member_pubkey TEXT,
            member_name TEXT,
            connection_id TEXT,
            token_id TEXT,
            client_pubkey TEXT,
            detail TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_audit_events_timestamp ON audit_events(timestamp);",
    )?;

    struct Backfill {
        id: String,
        action: &'static str,
        time: String,
        actor: Option<String>,
        member: String,
        connection: Option<String>,
        token: Option<String>,
        client: Option<String>,
        detail: String,
    }
    let mut rows: Vec<Backfill> = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT id, for_pubkey, issued_by, perms, created_at, expires_at, revoked_at FROM nip46_tokens")?;
        let tokens = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        for token in tokens {
            let (id, member, issued_by, perms, created_at, expires_at, revoked_at) = token?;
            rows.push(Backfill {
                id: format!("backfill:token_issued:{}", id),
                action: "token_issued",
                time: created_at,
                actor: (!issued_by.is_empty()).then_some(issued_by),
                member: member.clone(),
                connection: None,
                token: Some(id.clone()),
                client: None,
                detail: format!("perms={};expires_at={}", perms, normalise(&expires_at).unwrap_or(expires_at.clone())),
            });
            if let Some(revoked_at) = revoked_at {
                rows.push(Backfill {
                    id: format!("backfill:token_revoked:{}", id),
                    action: "token_revoked",
                    time: revoked_at,
                    actor: None,
                    member,
                    connection: None,
                    token: Some(id),
                    client: None,
                    detail: "reason=unknown".to_string(),
                });
            }
        }
    }
    {
        let mut stmt = tx.prepare(
            "SELECT id, client_pubkey, token_id, for_pubkey, perms, connected_at, revoked_at, revoked_reason, revoked_by FROM nip46_connections",
        )?;
        let connections = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
            ))
        })?;
        for connection in connections {
            let (id, client, token, member, perms, connected_at, revoked_at, reason, revoked_by) = connection?;
            rows.push(Backfill {
                id: format!("backfill:connection_created:{}", id),
                action: "connection_created",
                time: connected_at,
                actor: None,
                member: member.clone(),
                connection: Some(id.clone()),
                token: Some(token),
                client: Some(client.clone()),
                detail: format!("perms={}", perms),
            });
            if let Some(revoked_at) = revoked_at {
                rows.push(Backfill {
                    id: format!("backfill:connection_revoked:{}", id),
                    action: "connection_revoked",
                    time: revoked_at,
                    actor: revoked_by,
                    member,
                    connection: Some(id),
                    token: None,
                    client: Some(client),
                    detail: format!("reason={}", reason.unwrap_or_else(|| "unknown".to_string())),
                });
            }
        }
    }
    let mut unreadable = 0;
    for row in rows {
        let Some(time) = normalise(&row.time) else {
            unreadable += 1;
            continue;
        };
        tx.execute(
            "INSERT OR IGNORE INTO audit_events
                (id, action, timestamp, actor_pubkey, member_pubkey, member_name, connection_id, token_id, client_pubkey, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, (SELECT name FROM team_members WHERE pubkey = ?5), ?6, ?7, ?8, ?9)",
            params![row.id, row.action, time, row.actor, row.member, row.connection, row.token, row.client, row.detail],
        )?;
    }
    if unreadable > 0 {
        warn!("{} token or connection records have an unreadable time and were not added to the audit events", unreadable);
    }
    Ok(())
}

/// An RFC 3339 time as `db_time` writes it, or None when it does not parse.
fn normalise(value: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(value).ok().map(|t| db_time(t.with_timezone(&chrono::Utc)))
}

/// 9. Signing log timestamps become fixed-width UTC (`audit::db_time`) (#96). They were written
///    with a varying number of fractional digits, so text order was not always time order (see
///    migration 5). Paging and export ranges compare them as text, on the index. A value that does
///    not parse is left as it is and counted in a warning. Running it again changes nothing.
fn normalise_log_timestamps(tx: &Transaction) -> anyhow::Result<()> {
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare("SELECT id, timestamp FROM signing_logs")?;
        let mapped = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        mapped.collect::<Result<_, _>>()?
    };
    let mut unreadable = 0;
    let mut update = tx.prepare("UPDATE signing_logs SET timestamp = ?2 WHERE id = ?1")?;
    for (id, timestamp) in rows {
        match normalise(&timestamp) {
            Some(fixed) if fixed != timestamp => {
                update.execute(params![id, fixed])?;
            }
            Some(_) => {}
            None => unreadable += 1,
        }
    }
    if unreadable > 0 {
        warn!("{} signing log entries have an unreadable timestamp and were left as they are", unreadable);
    }
    Ok(())
}

/// 10. An optional lifetime for NIP-46 connections (#98). A token may carry
///     `connection_lifetime_hours`, and the connection it makes then has an `expires_at`, written
///     fixed-width (`audit::db_time`) so it compares as text. NULL in either means no limit, so
///     every existing token and connection keeps lasting until revoked. Each column is added only
///     when missing, so a database whose version was rewound re-runs this cleanly.
fn nip46_connection_lifetime(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("nip46_tokens", "connection_lifetime_hours", "INTEGER"), ("nip46_connections", "expires_at", "TEXT")])
}

/// 11. A rate limit per NIP-46 connection (#101). A token may carry `rate_per_minute` and
///     `rate_burst`, copied to the connection it makes. NULL means the default
///     (`rate_limit::RateLimit::DEFAULT`, 60 a minute with a burst of 20), so every existing token
///     and connection is limited to it from the upgrade. Each column is added only when missing.
fn nip46_rate_limit(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(
        tx,
        &[
            ("nip46_tokens", "rate_per_minute", "INTEGER"),
            ("nip46_tokens", "rate_burst", "INTEGER"),
            ("nip46_connections", "rate_per_minute", "INTEGER"),
            ("nip46_connections", "rate_burst", "INTEGER"),
        ],
    )
}

/// 12. Kinds held for an administrator's approval before signing (#102). A token may carry
///     `approval_perms`, a comma list of `sign_event:<kind>` within its `perms`, copied to the
///     connection it makes (those of them granted). NULL means nothing needs approval, so every
///     existing token and connection signs as before. Each column is added only when missing.
fn nip46_approval_perms(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("nip46_tokens", "approval_perms", "TEXT"), ("nip46_connections", "approval_perms", "TEXT")])
}

/// 13. Several signing identities in one bunker (#103). `identities` lists them: the primary, whose
///     key is `bunker-key.enc` (its row is written at startup, once the key is unlocked, since a
///     migration cannot read it), and each further one with its key encrypted under the same root
///     credential (`key_file`, the `bancwr-key v1` line). `identity_access` grants a member an
///     identity; the primary is the empty string. Tokens, connections, the signing log and audit
///     events gain `identity_pubkey`, where NULL means the primary, so every existing row keeps its
///     meaning and a single-key bunker works exactly as before.
fn identities(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS identities (
            pubkey TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            key_file TEXT,
            is_primary INTEGER NOT NULL DEFAULT 0,
            added_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS identity_access (
            identity_pubkey TEXT NOT NULL,
            member_pubkey TEXT NOT NULL,
            granted_by TEXT,
            granted_at TEXT NOT NULL,
            PRIMARY KEY (identity_pubkey, member_pubkey)
        );",
    )?;
    add_missing_columns(
        tx,
        &[
            ("nip46_tokens", "identity_pubkey", "TEXT"),
            ("nip46_connections", "identity_pubkey", "TEXT"),
            ("signing_logs", "identity_pubkey", "TEXT"),
            ("audit_events", "identity_pubkey", "TEXT"),
        ],
    )
}

/// 14. Every key that has sent the bunker a NIP-46 request, connected or not, with when it first
///     did. The encryption methods refuse each as a peer, as they refuse the key of any app that
///     has connected (`Database::is_nip46_client`). It starts empty: keys that connected before
///     are still refused through their connections.
fn nip46_senders(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS nip46_senders (
            pubkey TEXT PRIMARY KEY,
            first_seen_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_nip46_senders_first_seen ON nip46_senders (first_seen_at);",
    )?;
    Ok(())
}

/// Adds each `(table, column, type)` the table does not have yet, so a migration that adds columns
/// re-runs cleanly on a database whose version was rewound.
fn add_missing_columns(tx: &Transaction, wanted: &[(&str, &str, &str)]) -> anyhow::Result<()> {
    for (table, column, kind) in wanted {
        let columns: Vec<String> = tx
            .prepare(&format!("SELECT name FROM pragma_table_info('{}')", table))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        if !columns.iter().any(|c| c == column) {
            tx.execute_batch(&format!("ALTER TABLE {} ADD COLUMN {} {};", table, column, kind))?;
        }
    }
    Ok(())
}

/// 15. Two roles (#143): every `viewer`, #77's third role, becomes a `signer`. Each member changed
///     is logged with their name. Nothing is revoked: a viewer held no connections or unused tokens,
///     because migration 7 and every later demotion ended them. The update only matches viewers, so
///     running it again (a rewound database re-runs migration 7, whose mapping is then skipped, and
///     this) changes nothing.
fn viewers_become_signers(tx: &Transaction) -> anyhow::Result<()> {
    let names: Vec<String> = {
        let mut stmt = tx.prepare("SELECT name FROM team_members WHERE role = 'viewer' ORDER BY created_at ASC, id ASC")?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    tx.execute("UPDATE team_members SET role = 'signer' WHERE role = 'viewer'", [])?;
    for name in &names {
        info!("Team member '{}' changed role from viewer to signer (#143)", name);
    }
    Ok(())
}

/// 16. Retiring an identity (#146): `retired_at` marks one an administrator retired. Its row stays,
///     so the signing log and audit trail still name it and its key can never be registered as a
///     member (sign-in rule 10), but its `key_file` is cleared, so the key is gone. NULL for every
///     existing identity: none has been retired.
fn retire_identities(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("identities", "retired_at", "TEXT")])
}

/// 17. Connections made from an app's `nostrconnect://` code (#148). `nip46_connections.relays`
///     holds the relays the app chose, which the bunker also listens and answers on while the
///     connection lasts; NULL for a connection made with a token, which uses the bunker's relays.
///     Each such connection is backed by a token row the console creates already used, so every
///     connection still names a token and who made it; `nip46_tokens.origin` is `nostrconnect`
///     for those, which are not listed as tokens, and NULL for every token issued as before.
fn nostrconnect_connections(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("nip46_connections", "relays", "TEXT"), ("nip46_tokens", "origin", "TEXT")])
}

/// 18. Signatures the console asked for (#150): an administrator editing an identity's profile,
///     follows or relays, signed by the bunker as that identity. `signing_logs.origin` is `console`
///     for those, which name the administrator as both the member and the key that asked, and no
///     connection. NULL for every signature made for a NIP-46 app, as before.
fn console_signatures(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("signing_logs", "origin", "TEXT")])
}

/// 19. Departments (#147, departments ADR). Each grant gains a `role`, `member` or `lead`, and each
///     identity an `admin_only` mark. Every existing grant becomes a `member`: nobody becomes a
///     lead and no identity is marked, so nobody gains or loses access. One `department_migrated`
///     audit event is recorded per grant, naming the identity, the member and when the grant was
///     made, so the log names each change. Its id is derived from the grant, so a database whose
///     version was rewound re-runs this without recording any grant twice.
fn departments(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(
        tx,
        &[("identity_access", "role", "TEXT NOT NULL DEFAULT 'member'"), ("identities", "admin_only", "INTEGER NOT NULL DEFAULT 0")],
    )?;
    let now = db_time(chrono::Utc::now());
    tx.execute(
        "INSERT OR IGNORE INTO audit_events (id, action, timestamp, actor_pubkey, member_pubkey, member_name, identity_pubkey, detail)
         SELECT 'migration:department_migrated:' || a.identity_pubkey || ':' || a.member_pubkey, 'department_migrated', ?1, NULL,
                a.member_pubkey, (SELECT name FROM team_members WHERE pubkey = a.member_pubkey), NULLIF(a.identity_pubkey, ''),
                'role=' || a.role || ';granted_at=' || a.granted_at
         FROM identity_access a",
        params![now],
    )?;
    let count: i64 = tx.query_row("SELECT count(*) FROM identity_access", [], |row| row.get(0))?;
    if count > 0 {
        info!("Made {} identity grants department memberships (#147)", count);
    }
    Ok(())
}

/// 20. The id of every NIP-46 request from a connected app that the bunker has handled (#157),
///     with its sender, its `created_at` (Unix seconds) and when it was handled. The relay client
///     subscribes from a few minutes back and claims each such request here before handling it, so
///     a request a relay delivers again, before or after a restart, is handled once. Ids, keys and
///     times only, never content. Rows older than the largest window are pruned. `IF NOT EXISTS`,
///     so a database whose version was rewound re-runs this cleanly.
fn nip46_handled_events(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS nip46_handled_events (
            event_id TEXT PRIMARY KEY,
            sender TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            handled_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_nip46_handled_events_created_at ON nip46_handled_events (created_at);
        CREATE INDEX IF NOT EXISTS idx_nip46_handled_events_sender ON nip46_handled_events (sender);",
    )?;
    Ok(())
}

/// 21. Hold ungranted requests for a decision (#163, amendment 2 to the signing approval ADR). A
///     token may carry `ask_ungranted`, copied to the connection it makes: a `sign_event` for a kind
///     it isn't granted, or an encryption method it isn't granted, is held for approval rather than
///     refused. 0, the default, keeps every existing token and connection refusing as before. Each
///     column is added only when missing.
fn nip46_ask_ungranted(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(
        tx,
        &[("nip46_tokens", "ask_ungranted", "INTEGER NOT NULL DEFAULT 0"), ("nip46_connections", "ask_ungranted", "INTEGER NOT NULL DEFAULT 0")],
    )
}

/// 22. Members' bunker sessions (#151, the several-bunkers ADR): with `BANCWR_MEMBER_PROOF=required`
///     a member reaches this bunker only with a session it started after checking their own
///     sign-in. Kept here so a restart doesn't sign members out. The SHA-256 of each token, never
///     the token, with the member's pubkey and when it expires (Unix seconds). `IF NOT EXISTS`, so a
///     database whose version was rewound re-runs this cleanly.
fn member_sessions(tx: &Transaction) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS member_sessions (
            token_hash TEXT PRIMARY KEY,
            pubkey TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_member_sessions_pubkey ON member_sessions (pubkey);
        CREATE INDEX IF NOT EXISTS idx_member_sessions_expires_at ON member_sessions (expires_at);",
    )?;
    Ok(())
}

/// 23. A member's own key, held as an identity (#138, member key custody ADR). `owner_pubkey` is
///     the member it belongs to, by the key they sign in to the console with (hex), or NULL for the
///     bunker's own identities, so every existing identity keeps its meaning. Only its owner may use
///     an owned identity: no grant applies to it and administrators have no access to it. It never
///     makes grants matter, so a bunker whose only other identities are owned behaves as a
///     single-key bunker for everyone else.
fn owned_identities(tx: &Transaction) -> anyhow::Result<()> {
    add_missing_columns(tx, &[("identities", "owner_pubkey", "TEXT")])
}

/// 24. A connection or unused token one member issued for another now ends when the issuer may no
///     longer manage connections for its identity (`db::revoke_issued_for_others`). This applies
///     that rule once to what is already there: those whose issuer was removed, made a signer
///     from an administrator, or lost their lead of the department before the rule existed. Each
///     is revoked as `issuer_lost_access` and recorded, naming its issuer. What a member issued
///     for themselves, and what a current administrator or lead of the department issued, is
///     kept. Running it again finds nothing left to end.
fn issued_without_authority(tx: &Transaction) -> anyhow::Result<()> {
    let (connections, tokens) = crate::db::revoke_all_issued_without_authority(tx, chrono::Utc::now())?;
    if connections + tokens > 0 {
        warn!(
            "Ended {} connections and {} unused tokens whose issuer no longer manages connections for their identity; the members they were for can connect their apps again",
            connections, tokens
        );
    }
    Ok(())
}
