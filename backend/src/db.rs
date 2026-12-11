use rusqlite::{params, Connection, OptionalExtension};
use chrono::{DateTime, SubsecRound, Utc};
use uuid::Uuid;
use std::path::Path;
use std::fs;
use std::sync::{Arc, Mutex, MutexGuard};
use tracing::info;

use crate::audit::{self, action, db_time, Audit, Cursor};
use crate::rate_limit::RateLimit;
use crate::registry::Role;

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone)]
pub struct SigningLog {
    pub id: Uuid,
    pub event_id: String,
    /// The key that asked for the signature: the NIP-46 client's (hex), not the member's.
    pub pubkey: String,
    pub event_kind: u32,
    pub timestamp: DateTime<Utc>,
    /// The vault member the connection was made for (hex) (diogel-io/workspace#38). None for a row
    /// logged before #38 that no connection accounts for.
    pub member_pubkey: Option<String>,
    /// That member's name, read when the log is: None once the member has been removed.
    pub member_name: Option<String>,
    /// The NIP-46 connection that signed.
    pub connection_id: Option<String>,
    /// The identity that signed (#103), hex: the primary's for a row that names none. None only
    /// before the primary has been recorded.
    pub identity_pubkey: Option<String>,
    /// `console` for a signature the console asked for (#150), None for one made for an app.
    pub origin: Option<String>,
}

/// `signing_logs.origin` for a signature the console asked for (#150).
pub const CONSOLE_ORIGIN: &str = "console";

#[derive(Debug, Clone)]
pub struct TeamMember {
    pub id: Uuid,
    pub name: String,
    /// Lowercase hex (#24). Rows stored before #24 that could not be canonicalised keep their
    /// original value, which never matches a lookup.
    pub pubkey: String,
    /// As stored. Use `role()`: a value outside the two roles can only come from before #24,
    /// and grants nothing.
    pub role: String,
    pub created_at: DateTime<Utc>,
}

impl TeamMember {
    /// The member's role, or `None` for a stored value that is not one of the three.
    pub fn role(&self) -> Option<Role> {
        self.role.parse().ok()
    }
}

/// What `remove_team_member` did.
#[derive(Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed,
    NotFound,
    /// Refused: the member is the only administrator.
    LastAdministrator,
}

/// What `change_member_role` did.
#[derive(Debug, PartialEq, Eq)]
pub enum RoleChangeOutcome {
    Changed,
    NotFound,
    /// Refused: the member is the only administrator, and the new role is not.
    LastAdministrator,
}

/// What `seed_administrator` did.
#[derive(Debug, PartialEq, Eq)]
pub enum SeedOutcome {
    /// An administrator already exists, so nothing was changed.
    AdministratorExists,
    /// The key was not registered, and was added as an administrator.
    Added,
    /// The key was registered with another role, and was promoted to administrator.
    Promoted,
}

impl Database {
    /// Initialize database connection and create tables if not exist
    pub fn new(db_path: &str) -> anyhow::Result<Self> {
        if db_path != ":memory:" {
            let path = Path::new(db_path);
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() && !parent.exists() {
                    fs::create_dir_all(parent)?;
                }
            }
        }

        let mut conn = Connection::open(db_path)?;

        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA trusted_schema = OFF;
             PRAGMA journal_mode = WAL;",
        )?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS signing_logs (
                id TEXT PRIMARY KEY,
                event_id TEXT NOT NULL,
                pubkey TEXT NOT NULL,
                event_kind INTEGER NOT NULL,
                timestamp TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_logs_timestamp ON signing_logs(timestamp DESC);

            CREATE TABLE IF NOT EXISTS config (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS team_members (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                pubkey TEXT NOT NULL UNIQUE,
                role TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
        )?;

        crate::migrations::run(&mut conn)?;

        info!("Database initialized at {}", db_path);
        Ok(Self { conn: Arc::new(Mutex::new(conn)) })
    }

    /// The connection, for the modules that keep their queries beside their types (`audit`).
    pub(crate) fn lock(&self) -> anyhow::Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))
    }

    /// Log a signing event. `pubkey` is the requesting client's key; `member_pubkey` and
    /// `connection_id` say which member and connection it signed for (diogel-io/workspace#38).
    pub fn log_signing_event(
        &self,
        event_id: &str,
        pubkey: &str,
        member_pubkey: Option<&str>,
        connection_id: Option<&str>,
        event_kind: u32,
        timestamp: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        self.log_signing_event_for(event_id, pubkey, member_pubkey, connection_id, None, event_kind, timestamp)
    }

    /// `log_signing_event`, naming the identity that signed (#103; None: the primary).
    #[allow(clippy::too_many_arguments)]
    pub fn log_signing_event_for(
        &self,
        event_id: &str,
        pubkey: &str,
        member_pubkey: Option<&str>,
        connection_id: Option<&str>,
        identity: Option<&str>,
        event_kind: u32,
        timestamp: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let id = Uuid::new_v4().to_string();
        // Fixed width, so text order is time order (#96).
        let timestamp_str = db_time(timestamp);
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        conn.execute(
            "INSERT INTO signing_logs (id, event_id, pubkey, member_pubkey, connection_id, event_kind, timestamp, identity_pubkey)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, event_id, pubkey, member_pubkey, connection_id, event_kind, timestamp_str, identity],
        )?;
        Ok(())
    }

    /// Log a signature the console asked for (#150): `administrator` both asked and is the member
    /// it was for, with no connection, and the row is marked as the console's.
    pub fn log_console_signature(
        &self,
        event_id: &str,
        administrator: &str,
        identity: Option<&str>,
        event_kind: u32,
        timestamp: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        conn.execute(
            "INSERT INTO signing_logs (id, event_id, pubkey, member_pubkey, connection_id, event_kind, timestamp, identity_pubkey, origin)
             VALUES (?1, ?2, ?3, ?3, NULL, ?4, ?5, ?6, ?7)",
            params![Uuid::new_v4().to_string(), event_id, administrator, event_kind, db_time(timestamp), identity, CONSOLE_ORIGIN],
        )?;
        Ok(())
    }

    /// Get recent signing logs (for API)
    pub fn get_recent_logs(&self, limit: usize) -> anyhow::Result<Vec<SigningLog>> {
        self.recent_logs(None, None, limit)
    }

    /// One page of every member's signatures, newest first: the newest `limit`, or the `limit`
    /// before `before` (#96).
    pub fn logs_page(&self, before: Option<&Cursor>, limit: usize) -> anyhow::Result<Vec<SigningLog>> {
        self.recent_logs(None, before, limit)
    }

    /// The recent signatures made for one member (#77's `GET /api/bunker/logs/mine`), by the
    /// member each was attributed to (diogel-io/workspace#38), not the client that asked. A row
    /// logged before #38 that no connection accounts for has no member, so it is never included.
    pub fn get_recent_logs_for_member(&self, member_pubkey: &str, limit: usize) -> anyhow::Result<Vec<SigningLog>> {
        self.recent_logs(Some(member_pubkey), None, limit)
    }

    /// Every member's recent signatures, or only `member_pubkey`'s.
    /// Every member's recent signatures, or only `member_pubkey`'s, older than `before` if given.
    /// Ties on the timestamp are broken by id, so paging never skips or repeats a row.
    fn recent_logs(&self, member_pubkey: Option<&str>, before: Option<&Cursor>, limit: usize) -> anyhow::Result<Vec<SigningLog>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(
            "SELECT l.id, l.event_id, l.pubkey, l.event_kind, l.timestamp, l.member_pubkey, m.name, l.connection_id,
                    COALESCE(l.identity_pubkey, (SELECT pubkey FROM identities WHERE is_primary = 1)), l.origin
             FROM signing_logs l LEFT JOIN team_members m ON m.pubkey = l.member_pubkey
             WHERE (?2 IS NULL OR l.member_pubkey = ?2)
               AND (?3 IS NULL OR l.timestamp < ?3 OR (l.timestamp = ?3 AND l.id < ?4))
             ORDER BY l.timestamp DESC, l.id DESC LIMIT ?1",
        )?;
        let (before_time, before_id) = match before {
            Some(cursor) => (Some(cursor.timestamp.as_str()), Some(cursor.id.as_str())),
            None => (None, None),
        };
        let rows = stmt.query_map(params![limit as i64, member_pubkey, before_time, before_id], |row| {
            let id_str: String = row.get(0)?;
            let event_kind_raw: i64 = row.get(3)?;
            let timestamp_str: String = row.get(4)?;
            let attribution: (Option<String>, Option<String>, Option<String>, Option<String>) = (row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?);
            let origin: Option<String> = row.get(9)?;
            Ok((id_str, row.get::<_, String>(1)?, row.get::<_, String>(2)?, event_kind_raw, timestamp_str, attribution, origin))
        })?;

        let mut logs = Vec::new();
        for row in rows {
            let (id_str, event_id, pubkey, event_kind_raw, timestamp_str, (member_pubkey, member_name, connection_id, identity_pubkey), origin) = row?;
            let id = Uuid::parse_str(&id_str)
                .map_err(|e| anyhow::anyhow!("Malformed UUID in signing_logs.id '{}': {}", id_str, e))?;
            let timestamp = DateTime::parse_from_rfc3339(&timestamp_str)
                .map_err(|e| anyhow::anyhow!("Malformed timestamp in signing_logs.timestamp '{}': {}", timestamp_str, e))?
                .with_timezone(&Utc);
            logs.push(SigningLog {
                id,
                event_id,
                pubkey,
                event_kind: event_kind_raw as u32,
                timestamp,
                member_pubkey,
                member_name,
                connection_id,
                identity_pubkey,
                origin,
            });
        }
        Ok(logs)
    }

    /// Store configuration
    pub fn set_config(&self, key: &str, value: &str) -> anyhow::Result<()> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        conn.execute(
            "INSERT INTO config (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now],
        )?;
        Ok(())
    }

    /// Get configuration
    pub fn get_config(&self, key: &str) -> anyhow::Result<Option<String>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare("SELECT value FROM config WHERE key = ?1")?;
        let value = stmt.query_row(params![key], |row| row.get::<_, String>(0)).optional()?;
        Ok(value)
    }

    /// Securely delete the `nsec` and `nsec_file` rows that the removed
    /// `POST /api/bunker/config` used to write (#42). They were never read, and the nsec was
    /// stored in plain text. Returns true if an nsec was found and deleted.
    ///
    /// `secure_delete` makes SQLite overwrite deleted content instead of leaving it in free
    /// space, and the TRUNCATE checkpoint copies the change into the database file and empties the
    /// WAL file, which still held the frames that originally wrote the key. Afterwards the live
    /// `.db` and `-wal` files no longer contain it; copies of the database made earlier still do.
    pub fn purge_stored_key_config(&self) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let had_nsec: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM config WHERE key = 'nsec')",
            [],
            |row| row.get(0),
        )?;

        // Must be on before the DELETE, or the deleted bytes stay where they were.
        conn.execute_batch("PRAGMA secure_delete = ON;")?;
        let removed = conn.execute("DELETE FROM config WHERE key IN ('nsec', 'nsec_file')", [])?;
        if removed > 0 {
            // Returns a (busy, log, checkpointed) row, so query it rather than execute it.
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(had_nsec)
    }

    /// Reads the audit log's table, for the health check (#27). Cheap: at most one row.
    pub fn ping(&self) -> anyhow::Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        conn.query_row("SELECT count(*) FROM (SELECT 1 FROM signing_logs LIMIT 1)", [], |_| Ok(()))?;
        Ok(())
    }

    /// Get total number of signatures
    pub fn signature_count(&self) -> anyhow::Result<u64> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let count: i64 = conn.query_row("SELECT count(*) FROM signing_logs", [], |row| row.get(0))?;
        Ok(count as u64)
    }

    /// Add a team member. `pubkey` must already be canonical hex (`registry::canonical_pubkey`).
    pub fn add_team_member(
        &self,
        name: &str,
        pubkey: &str,
        role: Role,
    ) -> anyhow::Result<Uuid> {
        self.add_team_member_as(name, pubkey, role, None)
    }

    /// Adds a team member and records who added them (#96), in one transaction.
    pub fn add_team_member_as(&self, name: &str, pubkey: &str, role: Role, actor: Option<&str>) -> anyhow::Result<Uuid> {
        match self.add_team_member_with(name, pubkey, role, actor, None, Departments::Named(&[]))? {
            AddMemberOutcome::Added(id) => Ok(id),
            other => anyhow::bail!("no department was named and nobody acted as a lead, yet it was refused: {:?}", other),
        }
    }

    /// `add_team_member_as`, granting the new member departments as a `member`, in the same
    /// transaction (#103, #147). Everything that decides it is read in that transaction, so it
    /// cannot change between the check and the write: whether grants matter yet (until then the
    /// member gets no grant, and may use the primary like everyone); `Departments::Default`, the
    /// primary, for an administrator who named none; and, with `acting_lead`, that they lead every
    /// department named, and named one. An administrator only department refuses the whole
    /// registration, and nothing is stored. `member_added` names the departments in its detail, and
    /// each grant is recorded as `identity_access_granted`, all by `actor`.
    pub fn add_team_member_with(
        &self,
        name: &str,
        pubkey: &str,
        role: Role,
        actor: Option<&str>,
        acting_lead: Option<&str>,
        departments: Departments,
    ) -> anyhow::Result<AddMemberOutcome> {
        let id = Uuid::new_v4();
        let id_str = id.to_string();
        let now = Utc::now();
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let matter: bool = tx.query_row(&format!("SELECT {}", GRANTS_MATTER), [], |row| row.get(0))?;
        let mut grants: Vec<Option<String>> = Vec::new();
        if matter {
            match departments {
                Departments::Default if acting_lead.is_some() => return Ok(AddMemberOutcome::NotYourDepartment),
                Departments::Default => grants.push(None),
                Departments::Named(named) => {
                    for identity in named {
                        if !grants.contains(identity) {
                            grants.push(identity.clone());
                        }
                    }
                }
            }
        }
        if let Some(lead) = acting_lead {
            // A lead exists only once grants matter, so before then nobody registers as one.
            if grants.is_empty() {
                return Ok(AddMemberOutcome::NotYourDepartment);
            }
            for identity in &grants {
                if !may_lead(&tx, lead, identity.as_deref())? {
                    return Ok(AddMemberOutcome::NotYourDepartment);
                }
            }
        }
        for identity in &grants {
            if is_admin_only(&tx, identity.as_deref())? {
                return Ok(AddMemberOutcome::AdminOnly);
            }
        }
        let departments = &grants[..];
        tx.execute(
            "INSERT INTO team_members (id, name, pubkey, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id_str, name, pubkey, role.as_str(), now.to_rfc3339()],
        )?;
        let mut detail = format!("role={}", role.as_str());
        if !departments.is_empty() {
            let names: Vec<&str> = departments.iter().map(|d| d.as_deref().unwrap_or("primary")).collect();
            detail.push_str(&format!(";departments={}", names.join(",")));
        }
        audit::record(&tx, &Audit { actor, member: Some(pubkey), detail: Some(detail), ..Audit::new(action::MEMBER_ADDED) }, now)?;
        for identity in departments {
            tx.execute(
                "INSERT OR IGNORE INTO identity_access (identity_pubkey, member_pubkey, granted_by, granted_at, role) VALUES (?1, ?2, ?3, ?4, 'member')",
                params![access_key(identity.as_deref()), pubkey, actor, db_time(now)],
            )?;
            audit::record(
                &tx,
                &Audit { actor, member: Some(pubkey), identity: identity.as_deref(), detail: Some("role=member".to_string()), ..Audit::new(action::IDENTITY_ACCESS_GRANTED) },
                now,
            )?;
        }
        tx.commit()?;
        Ok(AddMemberOutcome::Added(id))
    }

    /// Get all team members
    pub fn get_team_members(&self) -> anyhow::Result<Vec<TeamMember>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, pubkey, role, created_at FROM team_members ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;

        let mut members = Vec::new();
        for row in rows {
            members.push(team_member_from_row(row?)?);
        }
        Ok(members)
    }

    /// The member registered under this key, if any. `pubkey` must be canonical hex. The
    /// single-key lookup #25 and #11 authorise against.
    pub fn find_member_by_pubkey(&self, pubkey: &str) -> anyhow::Result<Option<TeamMember>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let row = conn
            .query_row(
                "SELECT id, name, pubkey, role, created_at FROM team_members WHERE pubkey = ?1",
                params![pubkey],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        row.map(team_member_from_row).transpose()
    }

    /// The member with this id, if any: the id the console addresses a member by (#99).
    pub fn find_member_by_id(&self, id: Uuid) -> anyhow::Result<Option<TeamMember>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let row = conn
            .query_row(
                "SELECT id, name, pubkey, role, created_at FROM team_members WHERE id = ?1",
                params![id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        row.map(team_member_from_row).transpose()
    }

    /// How many members hold the administrator role.
    pub fn administrator_count(&self) -> anyhow::Result<u64> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let count: i64 = conn.query_row(
            "SELECT count(*) FROM team_members WHERE role = ?1",
            params![Role::Administrator.as_str()],
            |row| row.get(0),
        )?;
        Ok(count as u64)
    }

    /// First-administrator bootstrap (`BANCWR_ADMIN_PUBKEY`). When no administrator exists, add
    /// this key as one, or promote it if it is already a member. Once any administrator exists it
    /// changes nothing, so it never re-adds a removed key or demotes anyone. `pubkey` must be
    /// canonical hex.
    pub fn seed_administrator(&self, pubkey: &str) -> anyhow::Result<SeedOutcome> {
        if self.administrator_count()? > 0 {
            return Ok(SeedOutcome::AdministratorExists);
        }
        if self.find_member_by_pubkey(pubkey)?.is_some() {
            self.change_member_role(pubkey, Role::Administrator)?;
            return Ok(SeedOutcome::Promoted);
        }
        self.add_team_member("Administrator (bootstrap)", pubkey, Role::Administrator)?;
        Ok(SeedOutcome::Added)
    }

    /// Changes a member's role: the one place a stored role changes after the member is added.
    /// An administrator changes it from the team page (`PATCH /api/bunker/team/:id`, #99), and the
    /// first-administrator bootstrap promotes. `pubkey` must be canonical hex.
    ///
    /// Both roles sign (#143), so a member keeps their own NIP-46 connections and tokens through a
    /// role change. What an administrator issued for other members ends when they are made a
    /// signer, except for a department they lead (`revoke_issued_for_others`). The only
    /// administrator is never demoted, for the reason `remove_team_member` gives.
    pub fn change_member_role(&self, pubkey: &str, role: Role) -> anyhow::Result<RoleChangeOutcome> {
        self.change_member_role_as(pubkey, role, None)
    }

    /// `change_member_role`, recording who made the change (#96).
    pub fn change_member_role_as(&self, pubkey: &str, role: Role, actor: Option<&str>) -> anyhow::Result<RoleChangeOutcome> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let from: Option<String> =
            tx.query_row("SELECT role FROM team_members WHERE pubkey = ?1", params![pubkey], |row| row.get(0)).optional()?;
        let changed = tx.execute(
            "UPDATE team_members SET role = ?2 WHERE pubkey = ?1 AND NOT (
                ?2 != 'administrator' AND role = 'administrator'
                AND (SELECT count(*) FROM team_members WHERE role = 'administrator') = 1
            )",
            params![pubkey, role.as_str()],
        )?;
        if changed == 0 {
            let exists: bool =
                tx.query_row("SELECT EXISTS(SELECT 1 FROM team_members WHERE pubkey = ?1)", params![pubkey], |row| row.get(0))?;
            return Ok(if exists { RoleChangeOutcome::LastAdministrator } else { RoleChangeOutcome::NotFound });
        }
        let now = Utc::now();
        // Recorded only when the role is different: setting the same role changes nothing.
        if from.as_deref() != Some(role.as_str()) {
            audit::record(
                &tx,
                &Audit {
                    actor,
                    member: Some(pubkey),
                    detail: Some(format!("from={};to={}", from.as_deref().unwrap_or(""), role.as_str())),
                    ..Audit::new(action::MEMBER_ROLE_CHANGED)
                },
                now,
            )?;
        }
        // An administrator made a signer no longer manages every identity's connections: what they
        // issued for other members ends, except in a department they lead.
        revoke_issued_for_others(&tx, pubkey, now)?;
        tx.commit()?;
        Ok(RoleChangeOutcome::Changed)
    }

    /// Remove a team member, unless they are the only administrator: removing them would leave
    /// nobody able to administer the bunker (#25). One statement, so the check cannot race.
    pub fn remove_team_member(&self, id: Uuid) -> anyhow::Result<RemoveOutcome> {
        self.remove_team_member_as(id, None)
    }

    /// `remove_team_member`, recording who removed them (#96).
    pub fn remove_team_member_as(&self, id: Uuid, actor: Option<&str>) -> anyhow::Result<RemoveOutcome> {
        let id_str = id.to_string();
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let member: Option<(String, String)> = tx
            .query_row("SELECT pubkey, role FROM team_members WHERE id = ?1", params![id_str], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let now = Utc::now();
        // Recorded first, while the member's name can still be copied; rolled back if refused.
        if let Some((pubkey, role)) = &member {
            audit::record(
                &tx,
                &Audit { actor, member: Some(pubkey), detail: Some(format!("role={}", role)), ..Audit::new(action::MEMBER_REMOVED) },
                now,
            )?;
        }
        let removed = tx.execute(
            "DELETE FROM team_members WHERE id = ?1 AND NOT (
                role = 'administrator'
                AND (SELECT count(*) FROM team_members WHERE role = 'administrator') = 1
            )",
            params![id_str],
        )?;
        if removed > 0 {
            // Their NIP-46 tokens and connections end with them (#53), in the same transaction.
            if let Some((pubkey, _)) = &member {
                revoke_member_access(&tx, pubkey, "member_removed", now)?;
                // And what they issued for other members: they are no longer here to manage it.
                revoke_issued_for_others(&tx, pubkey, now)?;
                // And their identity grants (#103), so a key added again later starts with none.
                tx.execute("DELETE FROM identity_access WHERE member_pubkey = ?1", params![pubkey])?;
            }
            tx.commit()?;
            return Ok(RemoveOutcome::Removed);
        }
        drop(tx);
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_members WHERE id = ?1)",
            params![id_str],
            |row| row.get(0),
        )?;
        Ok(if exists { RemoveOutcome::LastAdministrator } else { RemoveOutcome::NotFound })
    }
}

/// Revokes a member's active connections (with `reason`) and unused tokens, recording each, inside
/// the caller's transaction. Returns how many connections and tokens it revoked.
fn revoke_member_access(conn: &Connection, pubkey: &str, reason: &str, now: DateTime<Utc>) -> rusqlite::Result<(usize, usize)> {
    let connections: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, client_pubkey FROM nip46_connections WHERE for_pubkey = ?1 AND revoked_at IS NULL")?;
        let rows = stmt.query_map(params![pubkey], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let tokens: Vec<String> = {
        let mut stmt = conn.prepare("SELECT id FROM nip46_tokens WHERE for_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL")?;
        let rows = stmt.query_map(params![pubkey], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    conn.execute(
        "UPDATE nip46_tokens SET revoked_at = ?2 WHERE for_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL",
        params![pubkey, now.to_rfc3339()],
    )?;
    conn.execute(
        "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = ?3 WHERE for_pubkey = ?1 AND revoked_at IS NULL",
        params![pubkey, now.to_rfc3339(), reason],
    )?;
    for (id, client) in &connections {
        audit::record(
            conn,
            &Audit {
                member: Some(pubkey),
                connection_id: Some(id),
                client_pubkey: Some(client),
                detail: Some(format!("reason={}", reason)),
                ..Audit::new(action::CONNECTION_REVOKED)
            },
            now,
        )?;
    }
    for id in &tokens {
        audit::record(
            conn,
            &Audit { member: Some(pubkey), token_id: Some(id), detail: Some(format!("reason={}", reason)), ..Audit::new(action::TOKEN_REVOKED) },
            now,
        )?;
    }
    Ok((connections.len(), tokens.len()))
}

/// A condition: the member `?1` manages connections for the identity in the column or parameter
/// `identity` (NULL: the primary), as an administrator or as a lead of its department (`may_lead`).
fn manages_connections_sql(identity: &str) -> String {
    format!(
        "(EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 AND m.role = 'administrator')
          OR (EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 {})
              AND EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = ?1 AND a.identity_pubkey = COALESCE({}, '')
                         AND a.role = 'lead' AND {})))",
        MEMBER_CAN_SIGN, identity, GRANT_COUNTS
    )
}

/// Whether `text` is a key as the registry stores one: 64 lowercase hex characters.
fn is_member_key(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `issuer` may, now, issue a connection or token for `for_pubkey` that signs as
/// `identity` (None: the primary), read in the caller's transaction: for themselves always, as far
/// as this goes; for someone else only while they manage that identity's connections. The same
/// rule `revoke_issued_for_others` ends them by, checked in the transaction that stores one, so
/// none is stored after its issuer stopped managing it. An issuer that is not a key (a bunker run
/// without enforcement) is not checked: that rule leaves an empty issuer alone, and the guard
/// only ever passes a member's key.
fn issuer_may_issue(conn: &Connection, issuer: &str, for_pubkey: &str, identity: Option<&str>) -> rusqlite::Result<bool> {
    if issuer == for_pubkey || !is_member_key(issuer) {
        return Ok(true);
    }
    conn.query_row(&format!("SELECT {}", manages_connections_sql("?2")), params![issuer, identity], |row| row.get(0))
}

/// `create_nip46_token` stored nothing: the issuer no longer manages connections for the identity
/// and the token is for someone else.
#[derive(Debug)]
pub struct IssuerLostAuthority;

impl std::fmt::Display for IssuerLostAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the issuer no longer manages connections for this identity")
    }
}

impl std::error::Error for IssuerLostAuthority {}

/// Why a connection or token ends when the member who issued it for someone else may no longer
/// manage connections for its identity.
pub const ISSUER_LOST_ACCESS_REASON: &str = "issuer_lost_access";

/// Revokes the active connections and unused tokens `issuer` issued for other members, for every
/// identity `issuer` may no longer manage connections for, recording each, inside the caller's
/// transaction. A member manages them as an administrator, or as a lead of the identity's
/// department (`may_lead`), so this runs wherever either can end: removal, a role change, and a
/// lead grant removed or made a member's. What `issuer` issued for themselves follows their own
/// access and is left to the caller. Returns how many connections and tokens it revoked.
pub(crate) fn revoke_issued_for_others(conn: &Connection, issuer: &str, now: DateTime<Utc>) -> rusqlite::Result<(usize, usize)> {
    if issuer.is_empty() {
        return Ok((0, 0));
    }
    let still_manages = manages_connections_sql;
    let connections: Vec<(String, String, String, Option<String>)> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT c.id, c.client_pubkey, c.for_pubkey, c.identity_pubkey FROM nip46_connections c JOIN nip46_tokens t ON t.id = c.token_id
             WHERE t.issued_by = ?1 AND c.for_pubkey != ?1 AND c.revoked_at IS NULL AND NOT {}",
            still_manages("c.identity_pubkey")
        ))?;
        let rows = stmt.query_map(params![issuer], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let tokens: Vec<(String, String, Option<String>)> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT t.id, t.for_pubkey, t.identity_pubkey FROM nip46_tokens t
             WHERE t.issued_by = ?1 AND t.for_pubkey != ?1 AND t.revoked_at IS NULL AND t.used_at IS NULL AND NOT {}",
            still_manages("t.identity_pubkey")
        ))?;
        let rows = stmt.query_map(params![issuer], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let detail = format!("reason={};issued_by={}", ISSUER_LOST_ACCESS_REASON, issuer);
    for (id, client, member, identity) in &connections {
        conn.execute(
            "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = ?3 WHERE id = ?1 AND revoked_at IS NULL",
            params![id, now.to_rfc3339(), ISSUER_LOST_ACCESS_REASON],
        )?;
        audit::record(
            conn,
            &Audit {
                member: Some(member),
                connection_id: Some(id),
                client_pubkey: Some(client),
                identity: identity.as_deref(),
                detail: Some(detail.clone()),
                ..Audit::new(action::CONNECTION_REVOKED)
            },
            now,
        )?;
    }
    for (id, member, identity) in &tokens {
        conn.execute("UPDATE nip46_tokens SET revoked_at = ?2 WHERE id = ?1 AND revoked_at IS NULL AND used_at IS NULL", params![id, now.to_rfc3339()])?;
        audit::record(
            conn,
            &Audit { member: Some(member), token_id: Some(id), identity: identity.as_deref(), detail: Some(detail.clone()), ..Audit::new(action::TOKEN_REVOKED) },
            now,
        )?;
    }
    Ok((connections.len(), tokens.len()))
}

/// `revoke_issued_for_others` for every member key that issued an active connection or unused
/// token for someone else, inside the caller's transaction: what a migration runs once, for
/// issuers removed or demoted before that rule existed. An issuer that is not a key (empty, from a
/// bunker run without enforcement) is left alone. Returns how many connections and tokens it
/// revoked.
pub(crate) fn revoke_all_issued_without_authority(conn: &Connection, now: DateTime<Utc>) -> rusqlite::Result<(usize, usize)> {
    let issuers: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT t.issued_by FROM nip46_tokens t
             WHERE t.issued_by != t.for_pubkey AND length(t.issued_by) = 64 AND t.issued_by NOT GLOB '*[^0-9a-f]*'
               AND ((t.revoked_at IS NULL AND t.used_at IS NULL)
                    OR EXISTS(SELECT 1 FROM nip46_connections c WHERE c.token_id = t.id AND c.revoked_at IS NULL))",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    let mut revoked = (0, 0);
    for issuer in &issuers {
        let (connections, tokens) = revoke_issued_for_others(conn, issuer, now)?;
        revoked = (revoked.0 + connections, revoked.1 + tokens);
    }
    Ok(revoked)
}

fn team_member_from_row(
    (id_str, name, pubkey, role, created_at_str): (String, String, String, String, String),
) -> anyhow::Result<TeamMember> {
    let id = Uuid::parse_str(&id_str)
        .map_err(|e| anyhow::anyhow!("Malformed UUID in team_members.id '{}': {}", id_str, e))?;
    let created_at = DateTime::parse_from_rfc3339(&created_at_str)
        .map_err(|e| anyhow::anyhow!("Malformed timestamp in team_members.created_at '{}': {}", created_at_str, e))?
        .with_timezone(&Utc);
    Ok(TeamMember { id, name, pubkey, role, created_at })
}

// NIP-46 connection tokens and connections (#53). See migrations.rs, migration 3.

/// A connection token as stored: never the secret, only its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nip46Token {
    pub id: String,
    /// The vault member the connection will be attributed to (hex).
    pub for_pubkey: String,
    /// The administrator who issued it (hex; empty only from an unauthenticated test router).
    pub issued_by: String,
    pub label: String,
    /// What a connection made with it may do, e.g. `sign_event:1,sign_event:7,nip44_encrypt`.
    pub perms: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// How long a connection made with it lasts, from when the app connects (#98). None: until
    /// revoked.
    pub connection_lifetime_hours: Option<u32>,
    /// The rate limit of a connection made with it (#101). None: `RateLimit::DEFAULT`.
    pub rate_limit: Option<RateLimit>,
    /// Which of its `sign_event:<kind>` permissions need an administrator's approval (#102).
    pub approval_perms: Vec<String>,
    /// The identity a connection made with it signs as (#103), hex. None: the primary.
    pub identity_pubkey: Option<String>,
    /// Whether a connection made with it holds ungranted requests for approval rather than refusing
    /// them (#163).
    pub ask_ungranted: bool,
    pub used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nip46Connection {
    pub id: String,
    /// The client's NIP-46 key (hex), which signs its requests.
    pub client_pubkey: String,
    pub token_id: String,
    pub for_pubkey: String,
    /// What it was granted: the token's perms intersected with what it asked for.
    pub perms: Vec<String>,
    /// NIP-46 client metadata: self-reported, unverified, for display only.
    pub client_name: Option<String>,
    pub client_url: Option<String>,
    pub client_image: Option<String>,
    pub connected_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_reason: Option<String>,
    /// The key that revoked it (#31), when someone did; empty for logout, replaced, member removed.
    pub revoked_by: Option<String>,
    /// When it stops working (#98): the token's lifetime after it connected. None: until revoked.
    pub expires_at: Option<DateTime<Utc>>,
    /// How fast it may use the bunker's key (#101), copied from its token. None: `RateLimit::DEFAULT`.
    pub rate_limit: Option<RateLimit>,
    /// Which of its `sign_event:<kind>` permissions are held for an administrator's approval
    /// (#102): the token's, of those it was granted.
    pub approval_perms: Vec<String>,
    /// The identity it signs as (#103), hex, copied from its token. None: the primary.
    pub identity_pubkey: Option<String>,
    /// The relays the app chose in its `nostrconnect://` code (#148), which the bunker also
    /// listens and answers on while the connection lasts. Empty for a connection made with a
    /// token: it uses the bunker's relays.
    pub relays: Vec<String>,
    /// Whether a `sign_event` for a kind it isn't granted, or an encryption method it isn't
    /// granted, is held for approval rather than refused (#163), copied from its token.
    pub ask_ungranted: bool,
}

impl Nip46Connection {
    /// The limit in force: its own, or the default.
    pub fn effective_rate_limit(&self) -> RateLimit {
        RateLimit::effective(self.rate_limit)
    }

    /// Whether signing `kind` waits for an administrator's approval (#102).
    pub fn needs_approval(&self, kind: u16) -> bool {
        self.approval_perms.contains(&crate::nip46::sign_permission(kind))
    }

    /// Whether it was granted `perm`: `sign_event:<kind>`, or an encryption method.
    pub fn has_perm(&self, perm: &str) -> bool {
        self.perms.iter().any(|p| p == perm)
    }
}

/// What a token gives the connection made with it, beyond its permissions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenOptions {
    /// How long the connection lasts once made (#98). None: until revoked.
    pub connection_lifetime_hours: Option<u32>,
    /// How fast it may use the bunker's key (#101). None: `RateLimit::DEFAULT`.
    pub rate_limit: Option<RateLimit>,
    /// Which kinds are held for an administrator's approval (#102), as `sign_event:<kind>`. Each
    /// must be among the token's perms. Empty: none.
    pub approval_perms: Vec<String>,
    /// The identity the connection signs as (#103), hex. None: the primary. The caller checks the
    /// member may use it.
    pub identity_pubkey: Option<String>,
    /// Hold ungranted requests for approval rather than refusing them (#163). Only a manager sets
    /// it; the caller checks.
    pub ask_ungranted: bool,
}

/// Unverified client metadata from `connect` (NIP-46 "Client metadata").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientMetadata {
    pub name: Option<String>,
    pub url: Option<String>,
    pub image: Option<String>,
}

/// The most new NIP-46 sender keys recorded in any hour (`Database::record_nip46_sender`).
pub const NEW_NIP46_SENDERS_PER_HOUR: i64 = 1000;

/// The most NIP-46 request ids kept as handled (#157), in all and for one sender. A claim is
/// refused rather than making room, because forgetting an id inside the window would let that
/// request be replayed. Only connected apps claim, and the relay client lets one sender claim no
/// faster than the highest rate limit (`relay::CLAIM_LIMIT`: 600 a minute, #101). A claim is kept
/// for up to 70 minutes: until its `created_at` is 65 minutes old (`relay::oldest_claim_kept`), and
/// a request may be dated up to 5 minutes ahead. The limit for one sender is above the 42,100 an
/// app can claim in that time.
///
/// The limit in all is shared out: once that many are kept, a sender is refused only while it
/// holds at least an equal share of them, counted over the senders that hold any. An app that has
/// claimed little is then still answered, however many the busiest hold, and the table can pass
/// the limit only by what those apps claim.
pub const MAX_NIP46_HANDLED_EVENTS: i64 = 200_000;
pub const MAX_NIP46_HANDLED_PER_SENDER: i64 = 45_000;

/// The most live bunker sessions one member keeps (#151): one per console session they hold, so
/// more than a member uses at once. Starting another ends their oldest.
pub const MAX_MEMBER_SESSIONS: usize = 20;

/// What `Database::claim_nip46_event` found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// Not handled before: it is now claimed, and is to be handled.
    New,
    /// Already handled, before or after a restart.
    Handled,
    /// `MAX_NIP46_HANDLED_PER_SENDER` are kept for this sender already, or
    /// `MAX_NIP46_HANDLED_EVENTS` in all while this sender holds an equal share of them or more,
    /// even after forgetting those past the window: not handled.
    Full,
    /// Not handled before, and the caller's `may_claim` said not to claim it now: not handled, and
    /// not recorded, so a later copy is tried again.
    Limited,
}

/// Why `redeem_nip46_token` refused a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedeemRefusal {
    UnknownSecret,
    Used,
    Revoked,
    Expired,
    /// The member the token was issued for is no longer in the vault.
    MemberRemoved,
    /// The member the token was issued for holds a stored role that is not recognised, which
    /// grants nothing (#77, #143).
    MemberCannotSign,
    /// The client asked only for permissions the token does not allow.
    NothingGrantable,
    /// The token's member is no longer granted the token's identity (#103).
    NoIdentityAccess,
    /// The token is for another identity than the `connect` was addressed to (#103).
    OtherIdentity,
}

impl RedeemRefusal {
    /// Whether this refusal comes after the secret matched a live token, which it then uses up: a
    /// `connect` refused for its identity, its member or its permissions can never be redeemed
    /// later, with these parameters or any others. Unknown, used, revoked and expired tokens are
    /// left as they are.
    pub fn uses_up_token(self) -> bool {
        self.reason().is_some()
    }

    /// The `refusal=` value recorded when the token is used up.
    fn reason(self) -> Option<&'static str> {
        match self {
            RedeemRefusal::UnknownSecret | RedeemRefusal::Used | RedeemRefusal::Revoked | RedeemRefusal::Expired => None,
            RedeemRefusal::MemberRemoved => Some("member_removed"),
            RedeemRefusal::MemberCannotSign => Some("member_cannot_sign"),
            RedeemRefusal::NothingGrantable => Some("nothing_grantable"),
            RedeemRefusal::NoIdentityAccess => Some("no_identity_access"),
            RedeemRefusal::OtherIdentity => Some("other_identity"),
        }
    }
}

/// Why a live token's `connect` is refused for its identity or its member (#77, #103), if it is.
fn member_refusal(conn: &Connection, token: &Nip46Token, identity: Option<&str>) -> rusqlite::Result<Option<RedeemRefusal>> {
    if token.identity_pubkey.as_deref() != identity {
        return Ok(Some(RedeemRefusal::OtherIdentity));
    }
    let role: Option<String> =
        conn.query_row("SELECT role FROM team_members WHERE pubkey = ?1", params![token.for_pubkey], |row| row.get(0)).optional()?;
    let Some(role) = role else { return Ok(Some(RedeemRefusal::MemberRemoved)) };
    if role.parse::<Role>().is_err() {
        return Ok(Some(RedeemRefusal::MemberCannotSign));
    }
    if !may_use_identity(conn, &token.for_pubkey, token.identity_pubkey.as_deref())? {
        return Ok(Some(RedeemRefusal::NoIdentityAccess));
    }
    Ok(None)
}

/// Marks `token` used by a `connect` from `client_pubkey` that was refused for `refusal`, inside
/// the caller's transaction, and records it as `token_revoked`, `reason=connect_refused`.
fn use_up_refused_token(conn: &Connection, token: &Nip46Token, client_pubkey: &str, refusal: RedeemRefusal, now: DateTime<Utc>) -> rusqlite::Result<()> {
    conn.execute("UPDATE nip46_tokens SET used_at = ?2 WHERE id = ?1 AND used_at IS NULL", params![token.id, now.to_rfc3339()])?;
    audit::record(
        conn,
        &Audit {
            member: Some(&token.for_pubkey),
            token_id: Some(&token.id),
            client_pubkey: Some(client_pubkey),
            identity: token.identity_pubkey.as_deref(),
            detail: Some(format!("reason=connect_refused;refusal={}", refusal.reason().unwrap_or("other"))),
            ..Audit::new(action::TOKEN_REVOKED)
        },
        now,
    )
}

/// The permissions granted: the token's, or those of them the client asked for. A request that
/// names none (or is empty) gets all of the token's. Only permissions the token holds are ever
/// granted.
pub fn grant(token_perms: &[String], requested: Option<&str>) -> Vec<String> {
    let requested: Vec<&str> = requested.unwrap_or("").split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    if requested.is_empty() {
        return token_perms.to_vec();
    }
    token_perms.iter().filter(|p| requested.contains(&p.as_str())).cloned().collect()
}

fn join_perms(perms: &[String]) -> String {
    perms.join(",")
}

/// An optional perms column: NULL when there are none.
fn optional_perms(perms: &[String]) -> Option<String> {
    (!perms.is_empty()).then(|| join_perms(perms))
}

/// A connection's own relays (#148) as stored: space-separated, since a relay address may hold a
/// comma. NULL for none.
fn optional_relays(relays: &[String]) -> Option<String> {
    (!relays.is_empty()).then(|| relays.join(" "))
}

fn split_relays(relays: Option<&str>) -> Vec<String> {
    relays.unwrap_or("").split(' ').filter(|r| !r.is_empty()).map(str::to_string).collect()
}

fn split_perms(perms: &str) -> Vec<String> {
    perms.split(',').filter(|p| !p.is_empty()).map(str::to_string).collect()
}

fn parse_time(value: &str) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn parse_optional_time(value: Option<String>) -> rusqlite::Result<Option<DateTime<Utc>>> {
    value.as_deref().map(parse_time).transpose()
}

/// The `config` key recording that grants decide who may use the primary (#147), set when the
/// primary is first granted to everyone. It is never cleared, so a single-identity bunker whose last
/// lead steps down keeps its grants, and nobody taken out of the primary's department regains it.
const GRANTS_MATTER_KEY: &str = "grants_matter";

/// A condition on `identities`: one of the bunker's own beside the primary, not a member's own key
/// (#138). Only these make grants matter.
const SHARED_IDENTITY: &str = "is_primary = 0 AND owner_pubkey IS NULL";

/// Whether grants decide who may use the primary (#103, #147): once the bunker holds an identity
/// of its own beside the primary (a member's own key, #138, does not count), once a department has
/// had a lead (`GRANTS_MATTER_KEY`), or while the primary is administrator only. Until then
/// everyone who may sign may use the primary, so a single-identity bunker behaves as before
/// departments.
const GRANTS_MATTER: &str = "(EXISTS(SELECT 1 FROM identities WHERE is_primary = 0 AND owner_pubkey IS NULL)
       OR EXISTS(SELECT 1 FROM identity_access WHERE role = 'lead')
       OR EXISTS(SELECT 1 FROM config WHERE key = 'grants_matter')
       OR EXISTS(SELECT 1 FROM identities WHERE is_primary = 1 AND admin_only = 1))";

/// A condition on the `identity_access` row `a`: it is a grant of a recognised role (#147; an
/// unrecognised one grants nothing, T4) on an identity that is not administrator only.
const GRANT_COUNTS: &str = "a.role IN ('member', 'lead')
       AND NOT EXISTS(SELECT 1 FROM identities i WHERE i.admin_only = 1
                      AND CASE WHEN a.identity_pubkey = '' THEN i.is_primary = 1 ELSE i.pubkey = a.identity_pubkey END)";

/// A condition on `nip46_connections c`: its member may use its identity (#103, #147, #138).
/// A member's own key only its owner may use, while it is not retired: no grant applies, and
/// administrators have no exception. Of the bunker's own identities, administrators may use every
/// one; until grants matter (`GRANTS_MATTER`) everyone may; otherwise the member needs a grant that
/// counts (`GRANT_COUNTS`). Matches `may_use_identity`, and both change together.
fn identity_allowed() -> String {
    format!(
        "(CASE WHEN EXISTS(SELECT 1 FROM identities io WHERE io.pubkey = COALESCE(c.identity_pubkey, '') AND io.owner_pubkey IS NOT NULL)
       THEN EXISTS(SELECT 1 FROM identities io WHERE io.pubkey = COALESCE(c.identity_pubkey, '') AND io.owner_pubkey = c.for_pubkey AND io.retired_at IS NULL)
       ELSE (EXISTS(SELECT 1 FROM team_members ma WHERE ma.pubkey = c.for_pubkey AND ma.role = 'administrator')
         OR NOT {}
         OR EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = c.for_pubkey AND a.identity_pubkey = COALESCE(c.identity_pubkey, '') AND {}))
       END)",
        GRANTS_MATTER, GRANT_COUNTS
    )
}

/// The key `identity_access` stores an identity under: its pubkey, or '' for the primary.
fn access_key(identity: Option<&str>) -> &str {
    identity.unwrap_or("")
}

/// Whether `member` may use `identity` (#103, #147, #138), as `identity_allowed` decides it.
fn may_use_identity(conn: &Connection, member: &str, identity: Option<&str>) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!(
            "SELECT CASE WHEN EXISTS(SELECT 1 FROM identities WHERE pubkey = ?2 AND owner_pubkey IS NOT NULL)
                 THEN EXISTS(SELECT 1 FROM identities WHERE pubkey = ?2 AND owner_pubkey = ?1 AND retired_at IS NULL)
                 ELSE (EXISTS(SELECT 1 FROM team_members WHERE pubkey = ?1 AND role = 'administrator')
                   OR NOT {}
                   OR EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = ?1 AND a.identity_pubkey = ?2 AND {}))
                 END",
            GRANTS_MATTER, GRANT_COUNTS
        ),
        params![member, access_key(identity)],
        |row| row.get(0),
    )
}

/// Whether `member` leads the department of `identity` (#147): they hold a `lead` grant that
/// counts on it and a recognised team role. Administrators manage every department without one;
/// callers check that separately.
fn may_lead(conn: &Connection, member: &str, identity: Option<&str>) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 {})
                AND EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = ?1 AND a.identity_pubkey = ?2 AND a.role = 'lead' AND {})",
            MEMBER_CAN_SIGN, GRANT_COUNTS
        ),
        params![member, access_key(identity)],
        |row| row.get(0),
    )
}

/// Whether `identity` (None: the primary) is administrator only (#147), read in the caller's
/// transaction.
fn is_admin_only(conn: &Connection, identity: Option<&str>) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM identities WHERE admin_only = 1 AND CASE WHEN ?1 = '' THEN is_primary = 1 ELSE pubkey = ?1 END)",
        params![access_key(identity)],
        |row| row.get(0),
    )
}

/// Whether `member` leads any department (#147), read in the caller's transaction.
fn leads_any(conn: &Connection, member: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 {})
                AND EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = ?1 AND a.role = 'lead' AND {})",
            MEMBER_CAN_SIGN, GRANT_COUNTS
        ),
        params![member],
        |row| row.get(0),
    )
}

/// A condition on a row of `table` (`nip46_tokens` or `nip46_connections`, unaliased), with
/// `?<n>` the member whose view applies: the row is theirs, or signs as an identity whose
/// department they lead (#147). `?<n>` NULL: every row, an administrator's view.
fn visible_to(table: &str, n: usize) -> String {
    format!(
        "(?{n} IS NULL OR {t}.for_pubkey = ?{n}
          OR EXISTS(SELECT 1 FROM identity_access a WHERE a.member_pubkey = ?{n} AND a.role = 'lead'
                    AND a.identity_pubkey = COALESCE({t}.identity_pubkey, '') AND {counts}))",
        n = n,
        t = table,
        counts = GRANT_COUNTS
    )
}

/// Grants the primary to every member who may sign, inside the caller's transaction, when grants
/// do not matter yet, so nobody loses access when they start to (#103, #147): before the first
/// identity is added beside the primary, or the first lead is appointed. From then on grants matter
/// for good (`GRANTS_MATTER_KEY`).
fn grant_primary_before_grants_matter(conn: &Connection, now: DateTime<Utc>) -> rusqlite::Result<()> {
    let matter: bool = conn.query_row(&format!("SELECT {}", GRANTS_MATTER), [], |row| row.get(0))?;
    if !matter {
        // Each new grant recorded, with no actor: the bunker made it, so nobody lost access.
        let members: Vec<String> = conn
            .prepare(&format!(
                "SELECT m.pubkey FROM team_members m WHERE 1 = 1 {}
                   AND NOT EXISTS(SELECT 1 FROM identity_access a WHERE a.identity_pubkey = '' AND a.member_pubkey = m.pubkey)
                 ORDER BY m.pubkey",
                MEMBER_CAN_SIGN
            ))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        for member in &members {
            conn.execute(
                "INSERT INTO identity_access (identity_pubkey, member_pubkey, granted_by, granted_at, role) VALUES ('', ?1, NULL, ?2, 'member')",
                params![member, db_time(now)],
            )?;
            audit::record(
                conn,
                &Audit { member: Some(member), detail: Some("role=member;reason=grants_matter".to_string()), ..Audit::new(action::IDENTITY_ACCESS_GRANTED) },
                now,
            )?;
        }
        conn.execute(
            "INSERT OR IGNORE INTO config (key, value, updated_at) VALUES (?1, 'true', ?2)",
            params![GRANTS_MATTER_KEY, db_time(now)],
        )?;
    }
    Ok(())
}

/// Appended inside `EXISTS(SELECT 1 FROM team_members m WHERE ...)`: the member holds a recognised
/// role, so may sign (#77, #143). Matches `Role::from_str`; a stored role it does not recognise
/// grants nothing.
const MEMBER_CAN_SIGN: &str = "AND m.role IN ('administrator', 'signer')";

const TOKEN_COLUMNS: &str =
    "id, for_pubkey, issued_by, label, perms, created_at, expires_at, used_at, revoked_at, connection_lifetime_hours, rate_per_minute, rate_burst, approval_perms, identity_pubkey, ask_ungranted";
const CONNECTION_COLUMNS: &str = "id, client_pubkey, token_id, for_pubkey, perms, client_name, client_url, client_image, connected_at, last_used_at, revoked_at, revoked_reason, revoked_by, expires_at, rate_per_minute, rate_burst, approval_perms, identity_pubkey, relays, ask_ungranted";

/// A stored rate limit (#101): both columns NULL is none, so the default; one NULL takes the
/// default's part, as issuing does. Values were checked when the token was issued.
fn stored_rate_limit(per_minute: Option<u32>, burst: Option<u32>) -> Option<RateLimit> {
    if per_minute.is_none() && burst.is_none() {
        return None;
    }
    Some(RateLimit { per_minute: per_minute.unwrap_or(RateLimit::DEFAULT.per_minute), burst: burst.unwrap_or(RateLimit::DEFAULT.burst) })
}

/// Appended to a query on `nip46_connections c`, with parameter `?<param>` bound to `db_time(now)`:
/// the connection has not reached its expiry (#98). `expires_at` is fixed-width, so text order is
/// time order.
fn not_expired(param: usize) -> String {
    format!("AND (c.expires_at IS NULL OR c.expires_at > ?{})", param)
}

fn token_from_row(row: &rusqlite::Row) -> rusqlite::Result<Nip46Token> {
    Ok(Nip46Token {
        id: row.get(0)?,
        for_pubkey: row.get(1)?,
        issued_by: row.get(2)?,
        label: row.get(3)?,
        perms: split_perms(&row.get::<_, String>(4)?),
        created_at: parse_time(&row.get::<_, String>(5)?)?,
        expires_at: parse_time(&row.get::<_, String>(6)?)?,
        used_at: parse_optional_time(row.get(7)?)?,
        revoked_at: parse_optional_time(row.get(8)?)?,
        connection_lifetime_hours: row.get(9)?,
        rate_limit: stored_rate_limit(row.get(10)?, row.get(11)?),
        approval_perms: split_perms(&row.get::<_, Option<String>>(12)?.unwrap_or_default()),
        identity_pubkey: row.get(13)?,
        ask_ungranted: row.get(14)?,
    })
}

fn connection_from_row(row: &rusqlite::Row) -> rusqlite::Result<Nip46Connection> {
    Ok(Nip46Connection {
        id: row.get(0)?,
        client_pubkey: row.get(1)?,
        token_id: row.get(2)?,
        for_pubkey: row.get(3)?,
        perms: split_perms(&row.get::<_, String>(4)?),
        client_name: row.get(5)?,
        client_url: row.get(6)?,
        client_image: row.get(7)?,
        connected_at: parse_time(&row.get::<_, String>(8)?)?,
        last_used_at: parse_optional_time(row.get(9)?)?,
        revoked_at: parse_optional_time(row.get(10)?)?,
        revoked_reason: row.get(11)?,
        revoked_by: row.get(12)?,
        expires_at: parse_optional_time(row.get(13)?)?,
        rate_limit: stored_rate_limit(row.get(14)?, row.get(15)?),
        approval_perms: split_perms(&row.get::<_, Option<String>>(16)?.unwrap_or_default()),
        identity_pubkey: row.get(17)?,
        relays: split_relays(row.get::<_, Option<String>>(18)?.as_deref()),
        ask_ungranted: row.get(19)?,
    })
}

impl Database {
    /// Stores a new token whose connection lasts until revoked. `secret_hash` is the hex SHA-256
    /// of the secret; the secret itself is handed to the administrator once and never stored.
    #[allow(clippy::too_many_arguments)]
    pub fn create_nip46_token(
        &self,
        secret_hash: &str,
        for_pubkey: &str,
        issued_by: &str,
        label: &str,
        perms: &[String],
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> anyhow::Result<Nip46Token> {
        self.create_nip46_token_with(secret_hash, for_pubkey, issued_by, label, perms, now, expires_at, TokenOptions::default())
    }

    /// Stores a new token, as `create_nip46_token`, whose connection lasts `connection_lifetime_hours`
    /// from when the app connects (#98), or until revoked when None.
    #[allow(clippy::too_many_arguments)]
    pub fn create_nip46_token_with_lifetime(
        &self,
        secret_hash: &str,
        for_pubkey: &str,
        issued_by: &str,
        label: &str,
        perms: &[String],
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
        connection_lifetime_hours: Option<u32>,
    ) -> anyhow::Result<Nip46Token> {
        let options = TokenOptions { connection_lifetime_hours, ..TokenOptions::default() };
        self.create_nip46_token_with(secret_hash, for_pubkey, issued_by, label, perms, now, expires_at, options)
    }

    /// Stores a new token, as `create_nip46_token`, with what a connection made with it gets beyond
    /// its permissions: its lifetime (#98) and its rate limit (#101).
    #[allow(clippy::too_many_arguments)]
    pub fn create_nip46_token_with(
        &self,
        secret_hash: &str,
        for_pubkey: &str,
        issued_by: &str,
        label: &str,
        perms: &[String],
        now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
        options: TokenOptions,
    ) -> anyhow::Result<Nip46Token> {
        let TokenOptions { connection_lifetime_hours, rate_limit, approval_perms, identity_pubkey, ask_ungranted } = options;
        let token = Nip46Token {
            id: Uuid::new_v4().to_string(),
            for_pubkey: for_pubkey.to_string(),
            issued_by: issued_by.to_string(),
            label: label.to_string(),
            perms: perms.to_vec(),
            created_at: now,
            expires_at,
            connection_lifetime_hours,
            rate_limit,
            approval_perms: approval_perms.clone(),
            identity_pubkey: identity_pubkey.clone(),
            ask_ungranted,
            used_at: None,
            revoked_at: None,
        };
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        // Checked again here, with the insert: the route checked it before this transaction began.
        if !issuer_may_issue(&tx, issued_by, for_pubkey, token.identity_pubkey.as_deref())? {
            return Err(IssuerLostAuthority.into());
        }
        tx.execute(
            "INSERT INTO nip46_tokens
                (id, secret_hash, for_pubkey, issued_by, label, perms, created_at, expires_at, connection_lifetime_hours, rate_per_minute, rate_burst,
                 approval_perms, identity_pubkey, ask_ungranted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                token.id, secret_hash, token.for_pubkey, token.issued_by, token.label, join_perms(perms), now.to_rfc3339(), expires_at.to_rfc3339(),
                connection_lifetime_hours, rate_limit.map(|l| l.per_minute), rate_limit.map(|l| l.burst), optional_perms(&approval_perms),
                identity_pubkey, ask_ungranted
            ],
        )?;
        audit::record(
            &tx,
            &Audit {
                actor: audit::actor(issued_by),
                member: Some(for_pubkey),
                token_id: Some(&token.id),
                identity: token.identity_pubkey.as_deref(),
                detail: Some({
                    let mut detail = format!("perms={};expires_at={}", join_perms(perms), db_time(expires_at));
                    if let Some(hours) = connection_lifetime_hours {
                        detail.push_str(&format!(";connection_lifetime_hours={}", hours));
                    }
                    if let Some(limit) = rate_limit.filter(|l| *l != RateLimit::DEFAULT) {
                        detail.push_str(&format!(";rate_per_minute={};rate_burst={}", limit.per_minute, limit.burst));
                    }
                    if !approval_perms.is_empty() {
                        detail.push_str(&format!(";approval={}", join_perms(&approval_perms)));
                    }
                    if ask_ungranted {
                        detail.push_str(";ask_ungranted=true");
                    }
                    detail
                }),
                ..Audit::new(action::TOKEN_ISSUED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(token)
    }

    /// Every token, newest first. Never the secrets.
    pub fn list_nip46_tokens(&self) -> anyhow::Result<Vec<Nip46Token>> {
        self.list_nip46_tokens_for(None)
    }

    /// `list_nip46_tokens`, only those `only_for` may see when it is given: issued for them (#142:
    /// a signer lists their own), or signing as an identity whose department they lead (#147).
    pub fn list_nip46_tokens_for(&self, only_for: Option<&str>) -> anyhow::Result<Vec<Nip46Token>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM nip46_tokens WHERE {} AND origin IS NULL ORDER BY created_at DESC",
            TOKEN_COLUMNS,
            visible_to("nip46_tokens", 1)
        ))?;
        let tokens = stmt.query_map(params![only_for], token_from_row)?.collect::<Result<_, _>>()?;
        Ok(tokens)
    }

    /// Revokes an unused, unrevoked token. False when there is no such token.
    pub fn revoke_nip46_token(&self, id: &str, now: DateTime<Utc>) -> anyhow::Result<bool> {
        self.revoke_nip46_token_as(id, None, now)
    }

    /// `revoke_nip46_token`, recording who revoked it (#96).
    pub fn revoke_nip46_token_as(&self, id: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<bool> {
        self.revoke_nip46_token_scoped(id, actor, None, now)
    }

    /// `revoke_nip46_token_as`, only a token `only_for` may see when it is given (#142: a signer
    /// revokes their own; #147: a lead also their department's). Any other token is false, as an
    /// unknown one is.
    pub fn revoke_nip46_token_scoped(&self, id: &str, actor: Option<&str>, only_for: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<bool> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let changed = tx.execute(
            &format!(
                "UPDATE nip46_tokens SET revoked_at = ?2
                 WHERE id = ?1 AND revoked_at IS NULL AND used_at IS NULL AND {}",
                visible_to("nip46_tokens", 3)
            ),
            params![id, now.to_rfc3339(), only_for],
        )?;
        if changed > 0 {
            let member = Database::token_member(&tx, id)?;
            audit::record(
                &tx,
                &Audit { actor, member: member.as_deref(), token_id: Some(id), detail: Some("reason=revoked".to_string()), ..Audit::new(action::TOKEN_REVOKED) },
                now,
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Connects `client_pubkey` with the token whose secret hashes to `secret_hash`, in one
    /// transaction: the token is checked (unused, unrevoked, unexpired, its member still in the
    /// vault), marked used, any earlier active connection of the client is replaced, and the new
    /// connection is stored with the granted permissions. A live token refused for its identity,
    /// its member or the permissions asked for is marked used all the same, and recorded as
    /// `token_revoked`, `reason=connect_refused` (`RedeemRefusal::uses_up_token`).
    pub fn redeem_nip46_token(
        &self,
        secret_hash: &str,
        client_pubkey: &str,
        requested_perms: Option<&str>,
        metadata: &ClientMetadata,
        now: DateTime<Utc>,
    ) -> anyhow::Result<Result<Nip46Connection, RedeemRefusal>> {
        self.redeem_nip46_token_for(secret_hash, None, client_pubkey, requested_perms, metadata, now)
    }

    /// `redeem_nip46_token` for a `connect` addressed to `identity` (#103; None: the primary): a
    /// token for another identity is refused, as is one whose member may no longer use it.
    pub fn redeem_nip46_token_for(
        &self,
        secret_hash: &str,
        identity: Option<&str>,
        client_pubkey: &str,
        requested_perms: Option<&str>,
        metadata: &ClientMetadata,
        now: DateTime<Utc>,
    ) -> anyhow::Result<Result<Nip46Connection, RedeemRefusal>> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let token = tx
            .query_row(
                &format!("SELECT {} FROM nip46_tokens WHERE secret_hash = ?1", TOKEN_COLUMNS),
                params![secret_hash],
                token_from_row,
            )
            .optional()?;
        let Some(token) = token else { return Ok(Err(RedeemRefusal::UnknownSecret)) };
        if token.revoked_at.is_some() {
            return Ok(Err(RedeemRefusal::Revoked));
        }
        if token.used_at.is_some() {
            return Ok(Err(RedeemRefusal::Used));
        }
        if token.expires_at <= now {
            return Ok(Err(RedeemRefusal::Expired));
        }
        // From here the secret matched a live token: a refusal uses it up, in this transaction.
        let perms = grant(&token.perms, requested_perms);
        let refusal = match member_refusal(&tx, &token, identity)? {
            Some(refusal) => Some(refusal),
            None if perms.is_empty() => Some(RedeemRefusal::NothingGrantable),
            None => None,
        };
        if let Some(refusal) = refusal {
            use_up_refused_token(&tx, &token, client_pubkey, refusal, now)?;
            tx.commit()?;
            return Ok(Err(refusal));
        }
        let perms_granted = perms.clone();

        tx.execute("UPDATE nip46_tokens SET used_at = ?2 WHERE id = ?1", params![token.id, now.to_rfc3339()])?;
        let replaced: Vec<(String, String)> = {
            let mut stmt = tx.prepare("SELECT id, for_pubkey FROM nip46_connections WHERE client_pubkey = ?1 AND revoked_at IS NULL")?;
            let rows = stmt.query_map(params![client_pubkey], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        tx.execute(
            "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = 'replaced'
             WHERE client_pubkey = ?1 AND revoked_at IS NULL",
            params![client_pubkey, now.to_rfc3339()],
        )?;
        for (id, member) in &replaced {
            audit::record(
                &tx,
                &Audit {
                    member: Some(member),
                    connection_id: Some(id),
                    client_pubkey: Some(client_pubkey),
                    detail: Some("reason=replaced".to_string()),
                    ..Audit::new(action::CONNECTION_REVOKED)
                },
                now,
            )?;
        }
        let connection = Nip46Connection {
            id: Uuid::new_v4().to_string(),
            client_pubkey: client_pubkey.to_string(),
            token_id: token.id.clone(),
            for_pubkey: token.for_pubkey.clone(),
            perms,
            client_name: metadata.name.clone(),
            client_url: metadata.url.clone(),
            client_image: metadata.image.clone(),
            connected_at: now,
            last_used_at: None,
            revoked_at: None,
            revoked_reason: None,
            revoked_by: None,
            // To the microsecond, as `db_time` stores it, so this value is the stored one.
            expires_at: token.connection_lifetime_hours.map(|hours| (now + chrono::Duration::hours(hours.into())).trunc_subsecs(6)),
            rate_limit: token.rate_limit,
            approval_perms: token.approval_perms.iter().filter(|p| perms_granted.contains(p)).cloned().collect(),
            identity_pubkey: token.identity_pubkey.clone(),
            relays: Vec::new(),
            ask_ungranted: token.ask_ungranted,
        };
        tx.execute(
            &format!(
                "INSERT INTO nip46_connections ({}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, NULL, NULL, NULL, ?10, ?11, ?12, ?13, ?14, NULL, ?15)",
                CONNECTION_COLUMNS
            ),
            params![
                connection.id, connection.client_pubkey, connection.token_id, connection.for_pubkey, join_perms(&connection.perms),
                connection.client_name, connection.client_url, connection.client_image, now.to_rfc3339(), connection.expires_at.map(db_time),
                connection.rate_limit.map(|l| l.per_minute), connection.rate_limit.map(|l| l.burst), optional_perms(&connection.approval_perms),
                connection.identity_pubkey, connection.ask_ungranted
            ],
        )?;
        audit::record(
            &tx,
            &Audit {
                member: Some(&connection.for_pubkey),
                connection_id: Some(&connection.id),
                token_id: Some(&connection.token_id),
                client_pubkey: Some(client_pubkey),
                identity: connection.identity_pubkey.as_deref(),
                detail: Some({
                    let mut detail = match connection.expires_at {
                        Some(expires_at) => format!("perms={};expires_at={}", join_perms(&connection.perms), db_time(expires_at)),
                        None => format!("perms={}", join_perms(&connection.perms)),
                    };
                    if !connection.approval_perms.is_empty() {
                        detail.push_str(&format!(";approval={}", join_perms(&connection.approval_perms)));
                    }
                    if connection.ask_ungranted {
                        detail.push_str(";ask_ungranted=true");
                    }
                    detail
                }),
                ..Audit::new(action::CONNECTION_CREATED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(Ok(connection))
    }

    /// The client's active connection, only while its member is still in the vault and holds a
    /// recognised role, so may sign (#77, #143): an unrecognised stored role is refused as a
    /// removed member is.
    pub fn active_nip46_connection(&self, client_pubkey: &str) -> anyhow::Result<Option<Nip46Connection>> {
        self.active_nip46_connection_at(client_pubkey, Utc::now())
    }

    /// `active_nip46_connection` as at `now`: a connection that has reached its expiry (#98) is not
    /// active, whether or not `expire_nip46_connections` has marked it yet.
    pub fn active_nip46_connection_at(&self, client_pubkey: &str, now: DateTime<Utc>) -> anyhow::Result<Option<Nip46Connection>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let connection = conn
            .query_row(
                &format!(
                    "SELECT {} FROM nip46_connections c
                     WHERE c.client_pubkey = ?1 AND c.revoked_at IS NULL {}
                       AND EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = c.for_pubkey {})
                       AND {}",
                    CONNECTION_COLUMNS.split(", ").map(|c| format!("c.{}", c)).collect::<Vec<_>>().join(", "),
                    not_expired(2),
                    MEMBER_CAN_SIGN,
                    identity_allowed()
                ),
                params![client_pubkey, db_time(now)],
                connection_from_row,
            )
            .optional()?;
        Ok(connection)
    }

    /// Ends every connection that has reached its expiry (#98) and is not yet revoked, in one
    /// transaction: `revoked_reason` `expired`, no `revoked_by`, and `revoked_at` the expiry itself,
    /// so the record shows when access ended rather than when the bunker noticed. Each is recorded
    /// as `connection_revoked`, `reason=expired`, with no actor. Returns the connections it ended.
    pub fn expire_nip46_connections(&self, now: DateTime<Utc>) -> anyhow::Result<Vec<Nip46Connection>> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let expired: Vec<Nip46Connection> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT {} FROM nip46_connections WHERE revoked_at IS NULL AND expires_at IS NOT NULL AND expires_at <= ?1 ORDER BY expires_at",
                CONNECTION_COLUMNS
            ))?;
            let rows = stmt.query_map(params![db_time(now)], connection_from_row)?;
            rows.collect::<Result<_, _>>()?
        };
        let mut ended = Vec::with_capacity(expired.len());
        for mut connection in expired {
            let Some(expires_at) = connection.expires_at else { continue };
            tx.execute(
                "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = 'expired' WHERE id = ?1 AND revoked_at IS NULL",
                params![connection.id, expires_at.to_rfc3339()],
            )?;
            audit::record(
                &tx,
                &Audit {
                    member: Some(&connection.for_pubkey),
                    connection_id: Some(&connection.id),
                    token_id: Some(&connection.token_id),
                    client_pubkey: Some(&connection.client_pubkey),
                    detail: Some("reason=expired".to_string()),
                    ..Audit::new(action::CONNECTION_REVOKED)
                },
                now,
            )?;
            connection.revoked_at = Some(expires_at);
            connection.revoked_reason = Some("expired".to_string());
            ended.push(connection);
        }
        tx.commit()?;
        Ok(ended)
    }

    /// Whether `pubkey` is the key of any NIP-46 app: one that has connected, active or not (#97),
    /// or that has sent the bunker any NIP-46 request, connected or not (`record_nip46_sender`).
    /// The traffic between those apps and the bunker is encrypted with the bunker's key, so the
    /// encryption methods refuse them as a peer.
    pub fn is_nip46_client(&self, pubkey: &str) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM nip46_connections WHERE client_pubkey = ?1)
                 OR EXISTS(SELECT 1 FROM nip46_senders WHERE pubkey = ?1)",
            params![pubkey],
            |row| row.get(0),
        )?)
    }

    /// Records `pubkey` (hex) as the sender of a NIP-46 request, the first time it sends one; later
    /// requests change nothing. Called for every request the bunker reads, before it is handled.
    ///
    /// Anyone can send a request from a new key, and a recorded key is never forgotten (it would
    /// become usable as an encryption peer again), so at most `NEW_NIP46_SENDERS_PER_HOUR` new keys
    /// are recorded in any hour. False when `pubkey` is new and that many already were: its request
    /// is then not handled. A key with a connection, live or not, is never new: it is already
    /// refused as a peer through that connection, including one made before senders were recorded.
    pub fn record_nip46_sender(&self, pubkey: &str, now: DateTime<Utc>) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let known: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM nip46_senders WHERE pubkey = ?1)
                 OR EXISTS(SELECT 1 FROM nip46_connections WHERE client_pubkey = ?1)",
            params![pubkey],
            |row| row.get(0),
        )?;
        if known {
            return Ok(true);
        }
        let recent: i64 = conn.query_row(
            "SELECT COUNT(*) FROM nip46_senders WHERE first_seen_at > ?1",
            params![db_time(now - chrono::Duration::hours(1))],
            |row| row.get(0),
        )?;
        if recent >= NEW_NIP46_SENDERS_PER_HOUR {
            return Ok(false);
        }
        conn.execute("INSERT OR IGNORE INTO nip46_senders (pubkey, first_seen_at) VALUES (?1, ?2)", params![pubkey, db_time(now)])?;
        Ok(true)
    }

    /// Claims the NIP-46 request `event_id` (hex) from `sender` (hex) for handling (#157): `New`
    /// once, `Handled` for every later copy, from any relay and across restarts. `created_at` is the
    /// event's, in Unix seconds. Claimed before the request is handled, so a request is handled at
    /// most once: a crash between the claim and the answer drops it.
    ///
    /// At a limit, the ids created before `expired_before` (Unix seconds), which no window accepts
    /// any more, are forgotten first, and the claim is tried again.
    pub fn claim_nip46_event(&self, event_id: &str, sender: &str, created_at: i64, expired_before: i64, now: DateTime<Utc>) -> anyhow::Result<Claim> {
        self.claim_nip46_event_if(event_id, sender, created_at, expired_before, now, || true)
    }

    /// `claim_nip46_event`, asking `may_claim` first when the request was not handled before:
    /// false gives `Limited` and records nothing. A copy of a handled request never asks, so it
    /// costs its sender nothing.
    pub fn claim_nip46_event_if(
        &self,
        event_id: &str,
        sender: &str,
        created_at: i64,
        expired_before: i64,
        now: DateTime<Utc>,
        may_claim: impl FnOnce() -> bool,
    ) -> anyhow::Result<Claim> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let handled: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM nip46_handled_events WHERE event_id = ?1)", params![event_id], |row| row.get(0))?;
        if handled {
            return Ok(Claim::Handled);
        }
        if !may_claim() {
            return Ok(Claim::Limited);
        }
        let at_a_limit = |conn: &Connection| -> rusqlite::Result<bool> {
            let theirs: i64 = conn.query_row("SELECT COUNT(*) FROM nip46_handled_events WHERE sender = ?1", params![sender], |row| row.get(0))?;
            if theirs >= MAX_NIP46_HANDLED_PER_SENDER {
                return Ok(true);
            }
            let kept: i64 = conn.query_row("SELECT COUNT(*) FROM nip46_handled_events", [], |row| row.get(0))?;
            if kept < MAX_NIP46_HANDLED_EVENTS {
                return Ok(false);
            }
            // Full in all: refused only at an equal share or more. A sender that holds none is
            // never at one.
            let senders: i64 = conn.query_row("SELECT COUNT(DISTINCT sender) FROM nip46_handled_events", [], |row| row.get(0))?;
            Ok(theirs > 0 && theirs.saturating_mul(senders) >= kept)
        };
        if at_a_limit(&conn)? {
            conn.execute("DELETE FROM nip46_handled_events WHERE created_at < ?1", params![expired_before])?;
            if at_a_limit(&conn)? {
                return Ok(Claim::Full);
            }
        }
        conn.execute(
            "INSERT INTO nip46_handled_events (event_id, sender, created_at, handled_at) VALUES (?1, ?2, ?3, ?4)",
            params![event_id, sender, created_at, db_time(now)],
        )?;
        Ok(Claim::New)
    }

    /// Forgets the handled NIP-46 requests (#157) whose `created_at` is before `before` (Unix
    /// seconds): the relay client ignores them anyway. Returns how many were removed.
    pub fn prune_nip46_events(&self, before: i64) -> anyhow::Result<usize> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.execute("DELETE FROM nip46_handled_events WHERE created_at < ?1", params![before])?)
    }

    /// Starts a member's bunker session (#151): records the SHA-256 of its token, never the token,
    /// until `expires_at` (Unix seconds). Expired sessions are dropped first. A member keeps at most
    /// `MAX_MEMBER_SESSIONS` live sessions: starting another ends their oldest, so a stream of
    /// sign-ins can't grow the table.
    pub fn start_member_session(&self, token_hash: &str, pubkey: &str, now: i64, expires_at: i64) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM member_sessions WHERE expires_at < ?1", params![now])?;
        tx.execute(
            "DELETE FROM member_sessions WHERE token_hash IN (
                SELECT token_hash FROM member_sessions WHERE pubkey = ?1
                ORDER BY created_at DESC, token_hash DESC LIMIT -1 OFFSET ?2
            )",
            params![pubkey, (MAX_MEMBER_SESSIONS - 1) as i64],
        )?;
        tx.execute(
            "INSERT INTO member_sessions (token_hash, pubkey, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![token_hash, pubkey, now, expires_at],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The pubkey a live member session was started for (#151), by the SHA-256 of its token.
    pub fn member_session_pubkey(&self, token_hash: &str, now: i64) -> anyhow::Result<Option<String>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn
            .query_row(
                "SELECT pubkey FROM member_sessions WHERE token_hash = ?1 AND expires_at >= ?2",
                params![token_hash, now],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Ends one member session (#151), by the SHA-256 of its token. Whether there was one.
    pub fn end_member_session(&self, token_hash: &str) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.execute("DELETE FROM member_sessions WHERE token_hash = ?1", params![token_hash])? > 0)
    }

    /// How many member sessions are kept, live or not yet pruned (#151).
    pub fn member_session_count(&self) -> anyhow::Result<i64> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.query_row("SELECT COUNT(*) FROM member_sessions", [], |row| row.get(0))?)
    }

    /// How many handled NIP-46 request ids are kept (#157).
    pub fn nip46_handled_event_count(&self) -> anyhow::Result<i64> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.query_row("SELECT COUNT(*) FROM nip46_handled_events", [], |row| row.get(0))?)
    }

    pub fn touch_nip46_connection(&self, id: &str, now: DateTime<Utc>) -> anyhow::Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        conn.execute("UPDATE nip46_connections SET last_used_at = ?2 WHERE id = ?1", params![id, now.to_rfc3339()])?;
        Ok(())
    }

    /// Revokes an active connection. False when there is no such active connection.
    pub fn revoke_nip46_connection(&self, id: &str, reason: &str, now: DateTime<Utc>) -> anyhow::Result<bool> {
        self.revoke_nip46_connection_as(id, reason, None, None, now)
    }

    /// Revokes an active connection on someone's behalf (#31): `revoked_by` is recorded, and with
    /// `only_for` set, only a connection that key may see is touched: made for it, or signing as an
    /// identity whose department it leads (#147). False when there is no such active connection, so
    /// a caller cannot tell another member's connection from none.
    pub fn revoke_nip46_connection_as(&self, id: &str, reason: &str, revoked_by: Option<&str>, only_for: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<bool> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let target: Option<(String, String)> = tx
            .query_row(
                &format!(
                    "SELECT for_pubkey, client_pubkey FROM nip46_connections
                     WHERE id = ?1 AND revoked_at IS NULL AND {}",
                    visible_to("nip46_connections", 2)
                ),
                params![id, only_for],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((member, client)) = target else { return Ok(false) };
        tx.execute(
            "UPDATE nip46_connections SET revoked_at = ?3, revoked_reason = ?2, revoked_by = ?4 WHERE id = ?1",
            params![id, reason, now.to_rfc3339(), revoked_by],
        )?;
        audit::record(
            &tx,
            &Audit {
                actor: revoked_by,
                member: Some(&member),
                connection_id: Some(id),
                client_pubkey: Some(&client),
                detail: Some(format!("reason={}", reason)),
                ..Audit::new(action::CONNECTION_REVOKED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// After a restore (#95): revokes every active NIP-46 connection (`restored`) and every token
    /// neither used nor revoked, in one transaction, so apps pair again with new tokens and nothing
    /// shut out after the backup comes back. Members, roles, the signing log and the relays are
    /// untouched. The audit event records when the restored backup was taken, `backup_created_at`.
    /// Returns how many connections and tokens it revoked.
    pub fn revoke_all_for_restore(&self, backup_created_at: DateTime<Utc>, now: DateTime<Utc>) -> anyhow::Result<(usize, usize)> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let members: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT for_pubkey FROM nip46_connections WHERE revoked_at IS NULL
                 UNION SELECT for_pubkey FROM nip46_tokens WHERE revoked_at IS NULL AND used_at IS NULL",
            )?;
            let rows = stmt.query_map([], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        let (mut connections, mut tokens) = (0, 0);
        for member in &members {
            let (c, t) = revoke_member_access(&tx, member, crate::backup::RESTORED_REASON, now)?;
            connections += c;
            tokens += t;
        }
        // Members' bunker sessions (#151) from the backup's time end too: everyone signs in again.
        tx.execute("DELETE FROM member_sessions", [])?;
        audit::record(
            &tx,
            &Audit {
                detail: Some(format!(
                    "connections={};tokens={};backup_created_at={}",
                    connections,
                    tokens,
                    backup_created_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                )),
                ..Audit::new(action::RESTORED)
            },
            now,
        )?;
        tx.commit()?;
        Ok((connections, tokens))
    }

    /// Every connection, newest first, or only those `for_pubkey` may see: made for them, or
    /// signing as an identity whose department they lead (#147).
    pub fn list_nip46_connections(&self, for_pubkey: Option<&str>) -> anyhow::Result<Vec<Nip46Connection>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM nip46_connections WHERE {} ORDER BY connected_at DESC",
            CONNECTION_COLUMNS,
            visible_to("nip46_connections", 1)
        ))?;
        let rows = stmt.query_map(params![for_pubkey], connection_from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Active connections whose member is still in the vault and may sign (#77).
    pub fn active_nip46_connection_count(&self) -> anyhow::Result<usize> {
        self.active_nip46_connection_count_at(Utc::now())
    }

    /// `active_nip46_connection_count` as at `now`: expired connections (#98) are not counted.
    pub fn active_nip46_connection_count_at(&self, now: DateTime<Utc>) -> anyhow::Result<usize> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let count: i64 = conn.query_row(
            &format!(
                "SELECT count(*) FROM nip46_connections c WHERE c.revoked_at IS NULL {}
                   AND EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = c.for_pubkey {})",
                not_expired(1),
                MEMBER_CAN_SIGN
            ),
            params![db_time(now)],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }
}

impl Database {
    /// Adds `perm` (`sign_event:<kind>` or an encryption method) to the connection `connection_id`
    /// only, for an approve always (#163), and records `connection_permission_added` with `actor`,
    /// in one transaction. The connection's token is never touched. Returns the connection as it
    /// now is, or None when it is no longer active (revoked, or expired at `now`). A permission it
    /// already has is not added twice, and nothing is recorded for it.
    pub fn add_nip46_connection_permission(&self, connection_id: &str, perm: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<Option<Nip46Connection>> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let connection = tx
            .query_row(
                &format!("SELECT {} FROM nip46_connections c WHERE c.id = ?1 AND c.revoked_at IS NULL {}", CONNECTION_COLUMNS, not_expired(2)),
                params![connection_id, db_time(now)],
                connection_from_row,
            )
            .optional()?;
        let Some(mut connection) = connection else { return Ok(None) };
        if connection.has_perm(perm) {
            return Ok(Some(connection));
        }
        connection.perms.push(perm.to_string());
        // Kinds in order, then methods, as a token lists them.
        connection.perms.sort_by_key(|p| match p.strip_prefix("sign_event:").and_then(|k| k.parse::<u32>().ok()) {
            Some(kind) => (0, kind, String::new()),
            None => (1, 0, p.clone()),
        });
        tx.execute("UPDATE nip46_connections SET perms = ?2 WHERE id = ?1", params![connection.id, join_perms(&connection.perms)])?;
        audit::record(
            &tx,
            &Audit {
                actor: actor.filter(|a| !a.is_empty()),
                member: Some(&connection.for_pubkey),
                connection_id: Some(&connection.id),
                token_id: Some(&connection.token_id),
                client_pubkey: Some(&connection.client_pubkey),
                identity: connection.identity_pubkey.as_deref(),
                detail: Some(format!("perm={}", perm)),
                ..Audit::new(action::CONNECTION_PERMISSION_ADDED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(Some(connection))
    }
}

/// The `origin` of a token row created for a connection made from a `nostrconnect://` code (#148).
pub const NOSTRCONNECT_ORIGIN: &str = "nostrconnect";
/// The `revoked_reason` of a connection whose `connect` response reached none of the app's relays.
pub const CONNECT_UNDELIVERED_REASON: &str = "connect_undelivered";

/// A connection a member confirmed in the console for an app's `nostrconnect://` code (#148).
#[derive(Debug, Clone)]
pub struct NostrConnectGrant<'a> {
    /// The member it is for (hex), checked by the caller as one they may connect for.
    pub for_pubkey: &'a str,
    /// Who made it in the console (hex; empty only from an unauthenticated test router).
    pub made_by: &'a str,
    /// The app's NIP-46 key (hex).
    pub client_pubkey: &'a str,
    /// What it may do, already bounded by what the app asked for.
    pub perms: &'a [String],
    pub options: TokenOptions,
    /// From the code: unverified, for display only. Never an image (see `nostrconnect.rs`).
    pub metadata: ClientMetadata,
    /// The app's relays, normalised.
    pub relays: &'a [String],
    /// The hex SHA-256 of a fresh random secret that is never handed out, for the token row that
    /// backs the connection. The app's own secret is never stored.
    pub secret_hash: &'a str,
}

/// Why `create_nostrconnect_connection` made nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NostrConnectRefusal {
    /// The app's key already has an active connection.
    AlreadyConnected,
    MemberRemoved,
    /// The member's stored role is not recognised, so they cannot sign (#77, #143).
    MemberCannotSign,
    /// The member may not sign as the identity (#103).
    NoIdentityAccess,
    /// Whoever made it for someone else no longer manages connections for the identity.
    MakerLostAuthority,
}

impl Database {
    /// Makes the connection a member confirmed for a `nostrconnect://` code (#148), in one
    /// transaction: a token row already used, so the connection names a token and who made it as
    /// any other does, and the connection itself with the app's relays. Recorded as
    /// `connection_created` with the maker as actor and `via=nostrconnect`. The member, their
    /// identity access, the maker's authority to connect for them and the app's key are checked
    /// again inside the transaction, so nothing that
    /// changed since the request was checked slips through.
    pub fn create_nostrconnect_connection(&self, grant: &NostrConnectGrant, now: DateTime<Utc>) -> anyhow::Result<Result<Nip46Connection, NostrConnectRefusal>> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let TokenOptions { connection_lifetime_hours, rate_limit, approval_perms, identity_pubkey, ask_ungranted } = grant.options.clone();

        let role: Option<String> =
            tx.query_row("SELECT role FROM team_members WHERE pubkey = ?1", params![grant.for_pubkey], |row| row.get(0)).optional()?;
        let Some(role) = role else { return Ok(Err(NostrConnectRefusal::MemberRemoved)) };
        if role.parse::<Role>().is_err() {
            return Ok(Err(NostrConnectRefusal::MemberCannotSign));
        }
        if !may_use_identity(&tx, grant.for_pubkey, identity_pubkey.as_deref())? {
            return Ok(Err(NostrConnectRefusal::NoIdentityAccess));
        }
        if !issuer_may_issue(&tx, grant.made_by, grant.for_pubkey, identity_pubkey.as_deref())? {
            return Ok(Err(NostrConnectRefusal::MakerLostAuthority));
        }
        let connected: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM nip46_connections WHERE client_pubkey = ?1 AND revoked_at IS NULL)",
            params![grant.client_pubkey],
            |row| row.get(0),
        )?;
        if connected {
            return Ok(Err(NostrConnectRefusal::AlreadyConnected));
        }

        let token_id = Uuid::new_v4().to_string();
        let label = grant.metadata.name.clone().unwrap_or_else(|| "nostrconnect:// app".to_string());
        tx.execute(
            "INSERT INTO nip46_tokens
                (id, secret_hash, for_pubkey, issued_by, label, perms, created_at, expires_at, used_at, connection_lifetime_hours, rate_per_minute,
                 rate_burst, approval_perms, identity_pubkey, origin, ask_ungranted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                token_id, grant.secret_hash, grant.for_pubkey, grant.made_by, label, join_perms(grant.perms), now.to_rfc3339(),
                connection_lifetime_hours, rate_limit.map(|l| l.per_minute), rate_limit.map(|l| l.burst), optional_perms(&approval_perms),
                identity_pubkey, NOSTRCONNECT_ORIGIN, ask_ungranted
            ],
        )?;
        let connection = Nip46Connection {
            id: Uuid::new_v4().to_string(),
            client_pubkey: grant.client_pubkey.to_string(),
            token_id,
            for_pubkey: grant.for_pubkey.to_string(),
            perms: grant.perms.to_vec(),
            client_name: grant.metadata.name.clone(),
            client_url: grant.metadata.url.clone(),
            client_image: None,
            connected_at: now,
            last_used_at: None,
            revoked_at: None,
            revoked_reason: None,
            revoked_by: None,
            // To the microsecond, as `db_time` stores it, so this value is the stored one.
            expires_at: connection_lifetime_hours.map(|hours| (now + chrono::Duration::hours(hours.into())).trunc_subsecs(6)),
            rate_limit,
            approval_perms: approval_perms.iter().filter(|p| grant.perms.contains(p)).cloned().collect(),
            identity_pubkey,
            relays: grant.relays.to_vec(),
            ask_ungranted,
        };
        tx.execute(
            &format!(
                "INSERT INTO nip46_connections ({}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, NULL, NULL, NULL, NULL, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                CONNECTION_COLUMNS
            ),
            params![
                connection.id, connection.client_pubkey, connection.token_id, connection.for_pubkey, join_perms(&connection.perms),
                connection.client_name, connection.client_url, now.to_rfc3339(), connection.expires_at.map(db_time),
                connection.rate_limit.map(|l| l.per_minute), connection.rate_limit.map(|l| l.burst), optional_perms(&connection.approval_perms),
                connection.identity_pubkey, optional_relays(&connection.relays), connection.ask_ungranted
            ],
        )?;
        audit::record(
            &tx,
            &Audit {
                actor: audit::actor(grant.made_by),
                member: Some(&connection.for_pubkey),
                connection_id: Some(&connection.id),
                token_id: Some(&connection.token_id),
                client_pubkey: Some(&connection.client_pubkey),
                identity: connection.identity_pubkey.as_deref(),
                detail: Some({
                    let mut detail = format!("perms={}", join_perms(&connection.perms));
                    if let Some(expires_at) = connection.expires_at {
                        detail.push_str(&format!(";expires_at={}", db_time(expires_at)));
                    }
                    if let Some(limit) = connection.rate_limit.filter(|l| *l != RateLimit::DEFAULT) {
                        detail.push_str(&format!(";rate_per_minute={};rate_burst={}", limit.per_minute, limit.burst));
                    }
                    if !connection.approval_perms.is_empty() {
                        detail.push_str(&format!(";approval={}", join_perms(&connection.approval_perms)));
                    }
                    if connection.ask_ungranted {
                        detail.push_str(";ask_ungranted=true");
                    }
                    detail.push_str(&format!(";via={};relays={}", NOSTRCONNECT_ORIGIN, connection.relays.len()));
                    detail
                }),
                ..Audit::new(action::CONNECTION_CREATED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(Ok(connection))
    }

    /// The app relays (#148) of every connection not revoked and not expired at `now`, by app key:
    /// the relays the bunker listens and answers on beside its own.
    pub fn nostrconnect_routes(&self, now: DateTime<Utc>) -> anyhow::Result<Vec<(String, Vec<String>)>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(&format!(
            "SELECT c.client_pubkey, c.relays FROM nip46_connections c WHERE c.revoked_at IS NULL AND c.relays IS NOT NULL {} ORDER BY c.connected_at",
            not_expired(1)
        ))?;
        let rows = stmt
            .query_map(params![db_time(now)], |row| Ok((row.get::<_, String>(0)?, split_relays(row.get::<_, Option<String>>(1)?.as_deref()))))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }
}

/// One of the bunker's own NIP-46 relays, as stored by the console (#78).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BunkerRelay {
    /// Normalised (`bunker_relays::normalise_relay_url`).
    pub url: String,
    /// Its place in the list, from 0: the order of the relays in a `bunker://` string.
    pub position: i64,
    /// The administrator who first added it (hex); empty when the router ran without the guard.
    pub added_by: String,
    pub added_at: DateTime<Utc>,
}

impl Database {
    /// The stored relay list, in the administrator's order (#78).
    pub fn list_bunker_relays(&self) -> anyhow::Result<Vec<BunkerRelay>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare("SELECT url, position, added_by, added_at FROM bunker_relays ORDER BY position ASC")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(BunkerRelay {
                    url: row.get(0)?,
                    position: row.get(1)?,
                    added_by: row.get(2)?,
                    added_at: parse_time(&row.get::<_, String>(3)?)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Replaces the stored list with `urls`, in that order, in one transaction, so the list is
    /// always saved whole (#78). A relay already listed keeps who added it and when; a new one is
    /// recorded as added by `by` at `now`. `urls` must already be validated and normalised
    /// (`bunker_relays::validate`): the table refuses a duplicate, which fails the whole save.
    pub fn replace_bunker_relays(&self, urls: &[String], by: &str, now: DateTime<Utc>) -> anyhow::Result<()> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let existing: std::collections::HashMap<String, (String, String)> = {
            let mut stmt = tx.prepare("SELECT url, added_by, added_at FROM bunker_relays")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, (row.get(1)?, row.get(2)?))))?;
            rows.collect::<Result<_, _>>()?
        };
        tx.execute("DELETE FROM bunker_relays", [])?;
        for (position, url) in urls.iter().enumerate() {
            let (added_by, added_at) = existing.get(url).cloned().unwrap_or_else(|| (by.to_string(), now.to_rfc3339()));
            tx.execute(
                "INSERT INTO bunker_relays (url, position, added_by, added_at) VALUES (?1, ?2, ?3, ?4)",
                params![url, position as i64, added_by, added_at],
            )?;
        }
        audit::record(
            &tx,
            &Audit { actor: audit::actor(by), detail: Some(format!("relays={}", urls.join(" "))), ..Audit::new(action::RELAYS_CHANGED) },
            now,
        )?;
        tx.commit()?;
        Ok(())
    }
}

// Identities (#103): the keys this bunker signs as, and who may use each. See migrations.rs,
// migration 13.

/// One identity, never its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Hex.
    pub pubkey: String,
    pub label: String,
    /// The primary's key is `bunker-key.enc`; every other identity's is in the database.
    pub is_primary: bool,
    pub added_at: DateTime<Utc>,
    /// When an administrator retired it (#146): its key is destroyed and it never signs again. Its
    /// row stays so the logs still name it and its key can never sign in.
    pub retired_at: Option<DateTime<Utc>>,
    /// Belongs to no department (#147): only administrators use it, and it refuses grants. The
    /// company root is one.
    pub admin_only: bool,
    /// The member whose own key it is (#138), by the key they sign in to the console with, hex.
    /// None for the bunker's own identities. Only its owner may use an owned identity.
    pub owner_pubkey: Option<String>,
}

impl Identity {
    /// How tokens, connections and grants refer to it: None for the primary.
    pub fn reference(&self) -> Option<&str> {
        (!self.is_primary).then_some(self.pubkey.as_str())
    }
}

/// An identity other than the primary, with its encrypted key, for unlocking at start.
#[derive(Debug, Clone)]
pub struct StoredIdentity {
    pub pubkey: String,
    pub label: String,
    /// The `bancwr-key v1` line, as `key_store::encrypt` writes it.
    pub key_file: String,
}

/// Why `add_identity` refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddIdentityRefusal {
    /// It is already one of this bunker's identities, the primary included.
    AlreadyAnIdentity,
    /// It is a team member's key, and an identity's key never signs in (T2).
    IsAMember,
    /// The lead who would lead it is no longer a member who may sign, or leads no department now
    /// (#147), read in the same transaction.
    NotALead,
    /// The member named as its owner (#138) is not a member who can sign.
    OwnerCannotSign,
}

/// What `add_team_member_with` did (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddMemberOutcome {
    Added(Uuid),
    /// A department it named is administrator only, so nothing was stored.
    AdminOnly,
    /// The acting lead named no department, or one they do not lead now, so nothing was stored.
    NotYourDepartment,
}

/// The departments a new member is registered into (#103, #147), once grants matter.
#[derive(Debug, Clone, Copy)]
pub enum Departments<'a> {
    /// None were named: the primary, for an administrator; refused for a lead.
    Default,
    /// These, by reference (None: the primary). Empty: none, for an administrator.
    Named(&'a [Option<String>]),
}

/// What `update_identity` did (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateIdentityOutcome {
    /// Changed as asked, or already so.
    Updated,
    NotFound,
    /// Marking it would take it from members who may use it now.
    HasMembers,
    /// The acting lead no longer leads its department.
    NotALead,
}

/// How an identity is added (#147): marked administrator only, and led by the member who created
/// it, if any.
#[derive(Debug, Clone, Copy, Default)]
pub struct NewIdentity<'a> {
    pub admin_only: bool,
    /// The lead who created it, granted `lead` on it in the same transaction, so it starts a
    /// department they lead.
    pub lead: Option<&'a str>,
    /// The member whose own key it is (#138), hex: `bunker import-key --add --owner`. Only they
    /// may use it. It is never administrator only and has no lead.
    pub owner: Option<&'a str>,
}

/// What `grant_identity` did (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantOutcome {
    /// A new grant, with this role.
    Granted,
    /// The member held the identity already; their role in its department changed.
    RoleChanged,
    /// The member held it already, with this role.
    Unchanged,
    /// The identity is administrator only, and refuses grants.
    AdminOnly,
    /// The acting lead no longer leads this department (#147).
    NotALead,
    /// The member is another lead, whom only an administrator changes (#147).
    AnotherLead,
}

/// What `remove_identity_grant_by` did (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveGrantOutcome {
    /// Removed, with how many connections and unused tokens it revoked.
    Removed { connections: usize, tokens: usize },
    /// The member held no grant of it.
    NotGranted,
    /// The acting lead no longer leads this department.
    NotALead,
    /// The member is another lead, whom only an administrator removes.
    AnotherLead,
}

/// What `set_identity_admin_only` did (#147).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminOnlyOutcome {
    Changed,
    Unchanged,
    NotFound,
    /// Marking it would take it from members who may use it now: their grants are removed first.
    HasMembers,
}

/// One member's grant of an identity (#147): their department membership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepartmentGrant {
    /// Hex.
    pub member_pubkey: String,
    /// `member` or `lead`; None for a stored value that is not recognised, which grants nothing.
    pub role: Option<crate::registry::DepartmentRole>,
}

/// The longest label an identity may have.
pub const MAX_IDENTITY_LABEL_CHARS: usize = 100;

fn identity_from_row(row: &rusqlite::Row) -> rusqlite::Result<Identity> {
    Ok(Identity {
        pubkey: row.get(0)?,
        label: row.get(1)?,
        is_primary: row.get::<_, i64>(2)? != 0,
        added_at: parse_time(&row.get::<_, String>(3)?)?,
        retired_at: parse_optional_time(row.get(4)?)?,
        admin_only: row.get::<_, i64>(5)? != 0,
        owner_pubkey: row.get(6)?,
    })
}

/// The columns `identity_from_row` reads.
const IDENTITY_COLUMNS: &str = "pubkey, label, is_primary, added_at, retired_at, admin_only, owner_pubkey";

/// What `retire_identity` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetireOutcome {
    /// Retired, revoking this many connections and unused tokens.
    Retired { connections: usize, tokens: usize },
    /// No identity has that key.
    NotFound,
    /// It is the primary, which is never retired (decided on #146).
    Primary,
    /// It was retired already.
    AlreadyRetired,
}

impl Database {
    /// Records the primary identity, whose key is `bunker-key.enc`, once it is unlocked: its row
    /// is added the first time, labelled "Primary", and its pubkey follows the key file (after a
    /// restore of another bunker, say). Grants to the primary are kept: they are to the primary,
    /// whichever key it is.
    pub fn ensure_primary_identity(&self, pubkey: &str, now: DateTime<Utc>) -> anyhow::Result<()> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let current: Option<String> = conn.query_row("SELECT pubkey FROM identities WHERE is_primary = 1", [], |row| row.get(0)).optional()?;
        match current {
            Some(current) if current == pubkey => {}
            Some(current) => {
                conn.execute("UPDATE identities SET pubkey = ?2 WHERE pubkey = ?1 AND is_primary = 1", params![current, pubkey])?;
            }
            None => {
                conn.execute(
                    "INSERT INTO identities (pubkey, label, key_file, is_primary, added_at) VALUES (?1, 'Primary', NULL, 1, ?2)",
                    params![pubkey, db_time(now)],
                )?;
            }
        }
        Ok(())
    }

    /// Every identity, retired ones included (#146): the primary first, then the others in the order
    /// they were added.
    pub fn list_identities(&self) -> anyhow::Result<Vec<Identity>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(&format!("SELECT {} FROM identities ORDER BY is_primary DESC, added_at, pubkey", IDENTITY_COLUMNS))?;
        let rows = stmt.query_map([], identity_from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The identities other than the primary, with their encrypted keys, for unlocking. Never a
    /// retired one (#146), whose key is destroyed.
    pub fn stored_identities(&self) -> anyhow::Result<Vec<StoredIdentity>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare("SELECT pubkey, label, key_file FROM identities WHERE is_primary = 0 AND key_file IS NOT NULL AND retired_at IS NULL ORDER BY added_at, pubkey")?;
        let rows = stmt
            .query_map([], |row| Ok(StoredIdentity { pubkey: row.get(0)?, label: row.get(1)?, key_file: row.get(2)? }))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Adds an identity whose key is `key_file` (encrypted, as `key_store::encrypt` writes it).
    /// The first identity added beside the primary grants the primary to every member who may
    /// sign, in the same transaction, so nobody loses access when grants start to matter. Recorded
    /// as `identity_added`, with no actor: it is done at the bunker's own command line.
    pub fn add_identity(&self, pubkey: &str, label: &str, key_file: &str, now: DateTime<Utc>) -> anyhow::Result<Result<(), AddIdentityRefusal>> {
        self.add_identity_as(pubkey, label, key_file, None, now)
    }

    /// `add_identity`, recording `actor` on `identity_added`: the administrator who created it in
    /// the console (#146).
    pub fn add_identity_as(&self, pubkey: &str, label: &str, key_file: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<Result<(), AddIdentityRefusal>> {
        self.add_identity_with(pubkey, label, key_file, actor, NewIdentity::default(), now)
    }

    /// `add_identity_as`, marked administrator only, or led by `new.lead`, in the same
    /// transaction (#147). The lead's grant is recorded as `identity_access_granted` and
    /// `department_lead_appointed`, the mark as `identity_admin_only_changed`.
    pub fn add_identity_with(
        &self,
        pubkey: &str,
        label: &str,
        key_file: &str,
        actor: Option<&str>,
        new: NewIdentity,
        now: DateTime<Utc>,
    ) -> anyhow::Result<Result<(), AddIdentityRefusal>> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM identities WHERE pubkey = ?1)", params![pubkey], |row| row.get(0))?;
        if exists {
            return Ok(Err(AddIdentityRefusal::AlreadyAnIdentity));
        }
        let member: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM team_members WHERE pubkey = ?1)", params![pubkey], |row| row.get(0))?;
        if member {
            return Ok(Err(AddIdentityRefusal::IsAMember));
        }
        if let Some(owner) = new.owner {
            anyhow::ensure!(!new.admin_only && new.lead.is_none(), "a member's own key is never administrator only and has no lead");
            let can_sign: bool =
                tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 {})", MEMBER_CAN_SIGN), params![owner], |row| row.get(0))?;
            if !can_sign {
                return Ok(Err(AddIdentityRefusal::OwnerCannotSign));
            }
        }
        if let Some(lead) = new.lead {
            if !leads_any(&tx, lead)? {
                return Ok(Err(AddIdentityRefusal::NotALead));
            }
        }
        // A member's own key (#138) changes nothing for anyone but its owner, so grants don't start
        // to matter with it.
        if new.owner.is_none() {
            grant_primary_before_grants_matter(&tx, now)?;
        }
        tx.execute(
            "INSERT INTO identities (pubkey, label, key_file, is_primary, added_at, admin_only, owner_pubkey) VALUES (?1, ?2, ?3, 0, ?4, ?5, ?6)",
            params![pubkey, label, key_file, db_time(now), new.admin_only as i64, new.owner],
        )?;
        let detail = match new.owner {
            Some(_) => format!("label={};owned=true", label),
            None => format!("label={}", label),
        };
        audit::record(&tx, &Audit { actor, member: new.owner, identity: Some(pubkey), detail: Some(detail), ..Audit::new(action::IDENTITY_ADDED) }, now)?;
        if new.admin_only {
            audit::record(&tx, &Audit { actor, identity: Some(pubkey), detail: Some("admin_only=true".to_string()), ..Audit::new(action::IDENTITY_ADMIN_ONLY_CHANGED) }, now)?;
        } else if let Some(lead) = new.lead {
            tx.execute(
                "INSERT INTO identity_access (identity_pubkey, member_pubkey, granted_by, granted_at, role) VALUES (?1, ?2, ?3, ?4, 'lead')",
                params![pubkey, lead, actor, db_time(now)],
            )?;
            let detail = Some("role=lead".to_string());
            audit::record(&tx, &Audit { actor, member: Some(lead), identity: Some(pubkey), detail: detail.clone(), ..Audit::new(action::IDENTITY_ACCESS_GRANTED) }, now)?;
            audit::record(&tx, &Audit { actor, member: Some(lead), identity: Some(pubkey), detail, ..Audit::new(action::DEPARTMENT_LEAD_APPOINTED) }, now)?;
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// The identity with this pubkey, primary and retired ones included.
    pub fn find_identity(&self, pubkey: &str) -> anyhow::Result<Option<Identity>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn
            .query_row(&format!("SELECT {} FROM identities WHERE pubkey = ?1", IDENTITY_COLUMNS), params![pubkey], identity_from_row)
            .optional()?)
    }

    /// Renames an identity, recorded as `identity_renamed` by `actor`. False when there is none.
    pub fn rename_identity(&self, pubkey: &str, label: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<bool> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let changed = rename_in(&tx, pubkey, label, actor, now)?;
        tx.commit()?;
        Ok(changed)
    }

    /// Marks or unmarks `identity` administrator only and renames it (#147), either or both, in one
    /// transaction with their audit events, so both change or neither does. `pubkey` is its hex,
    /// `identity` its reference (None: the primary). A refused mark changes nothing. With
    /// `acting_lead`, refused unless they lead its department, read in the same transaction; None:
    /// an administrator.
    #[allow(clippy::too_many_arguments)]
    pub fn update_identity(
        &self,
        pubkey: &str,
        identity: Option<&str>,
        label: Option<&str>,
        admin_only: Option<bool>,
        actor: Option<&str>,
        acting_lead: Option<&str>,
        now: DateTime<Utc>,
    ) -> anyhow::Result<UpdateIdentityOutcome> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        if let Some(lead) = acting_lead {
            if !may_lead(&tx, lead, identity)? {
                return Ok(UpdateIdentityOutcome::NotALead);
            }
        }
        if let Some(admin_only) = admin_only {
            match set_admin_only_in(&tx, identity, admin_only, actor, now)? {
                AdminOnlyOutcome::NotFound => return Ok(UpdateIdentityOutcome::NotFound),
                AdminOnlyOutcome::HasMembers => return Ok(UpdateIdentityOutcome::HasMembers),
                AdminOnlyOutcome::Changed | AdminOnlyOutcome::Unchanged => {}
            }
        }
        if let Some(label) = label {
            if !rename_in(&tx, pubkey, label, actor, now)? {
                return Ok(UpdateIdentityOutcome::NotFound);
            }
        }
        tx.commit()?;
        Ok(UpdateIdentityOutcome::Updated)
    }

    /// Whether this bunker has an identity of its own beside the primary. Members' own keys (#138)
    /// do not count.
    pub fn has_several_identities(&self) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.query_row(&format!("SELECT EXISTS(SELECT 1 FROM identities WHERE {})", SHARED_IDENTITY), [], |row| row.get(0))?)
    }

    /// The member whose own key `identity` is (#138), hex. None for the primary and the bunker's
    /// own identities, retired or not.
    pub fn identity_owner(&self, identity: Option<&str>) -> anyhow::Result<Option<String>> {
        let Some(identity) = identity else { return Ok(None) };
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn
            .query_row("SELECT owner_pubkey FROM identities WHERE pubkey = ?1", params![identity], |row| row.get::<_, Option<String>>(0))
            .optional()?
            .flatten())
    }

    /// The member whose own key (#138) the token `id` signs as, hex. None for an unknown token and
    /// for one on the primary or the bunker's own identities.
    pub fn token_identity_owner(&self, id: &str) -> anyhow::Result<Option<String>> {
        self.nip46_identity_owner("nip46_tokens", id)
    }

    /// The member whose own key (#138) the connection `id` signs as, hex. None for an unknown
    /// connection and for one on the primary or the bunker's own identities.
    pub fn connection_identity_owner(&self, id: &str) -> anyhow::Result<Option<String>> {
        self.nip46_identity_owner("nip46_connections", id)
    }

    fn nip46_identity_owner(&self, table: &str, id: &str) -> anyhow::Result<Option<String>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn
            .query_row(
                &format!("SELECT i.owner_pubkey FROM {table} t JOIN identities i ON i.pubkey = t.identity_pubkey WHERE t.id = ?1"),
                params![id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Whether grants decide who may use the primary (#103, #147): an identity beside it, a lead,
    /// or an administrator only primary. Until then everyone who may sign may use it.
    pub fn grants_matter(&self) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn.query_row(&format!("SELECT {}", GRANTS_MATTER), [], |row| row.get(0))?)
    }

    /// Whether `member` may use `identity` (None: the primary).
    pub fn may_use_identity(&self, member: &str, identity: Option<&str>) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(may_use_identity(&conn, member, identity)?)
    }

    /// Whether `member` leads the department of `identity` (None: the primary), #147. Read from the
    /// database on every request, never from a session. Administrators manage every department
    /// without a lead grant: callers check the role as well.
    pub fn may_lead(&self, member: &str, identity: Option<&str>) -> anyhow::Result<bool> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(may_lead(&conn, member, identity)?)
    }

    /// Whether `member` leads any department (#147).
    pub fn leads_any_department(&self, member: &str) -> anyhow::Result<bool> {
        Ok(!self.led_identities(member)?.is_empty())
    }

    /// The identities whose departments `member` leads (#147), as `identity_access` keys them:
    /// hex, or '' for the primary. Empty for a member whose team role is not recognised.
    pub fn led_identities(&self, member: &str) -> anyhow::Result<Vec<String>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare(&format!(
            "SELECT a.identity_pubkey FROM identity_access a
             WHERE a.member_pubkey = ?1 AND a.role = 'lead' AND {}
               AND EXISTS(SELECT 1 FROM team_members m WHERE m.pubkey = ?1 {})
             ORDER BY a.identity_pubkey",
            GRANT_COUNTS, MEMBER_CAN_SIGN
        ))?;
        let rows = stmt.query_map(params![member], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The members granted `identity` (None: the primary), hex. Administrators may use every
    /// identity without a grant, and are not listed unless granted.
    pub fn identity_members(&self, identity: Option<&str>) -> anyhow::Result<Vec<String>> {
        Ok(self.identity_grants(identity)?.into_iter().map(|grant| grant.member_pubkey).collect())
    }

    /// Every grant of `identity` (None: the primary), with its role (#147): the department's
    /// members and leads.
    pub fn identity_grants(&self, identity: Option<&str>) -> anyhow::Result<Vec<DepartmentGrant>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let mut stmt = conn.prepare("SELECT member_pubkey, role FROM identity_access WHERE identity_pubkey = ?1 ORDER BY member_pubkey")?;
        let rows = stmt
            .query_map(params![access_key(identity)], |row| {
                Ok(DepartmentGrant { member_pubkey: row.get(0)?, role: row.get::<_, String>(1)?.parse().ok() })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The grants of `identity` (None: the primary) and whether grants matter (#147), read under one
    /// lock, so a response never pairs one state's members with another's access mode.
    pub fn department_of(&self, identity: Option<&str>) -> anyhow::Result<(Vec<DepartmentGrant>, bool)> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.unchecked_transaction()?;
        let grants = tx
            .prepare("SELECT member_pubkey, role FROM identity_access WHERE identity_pubkey = ?1 ORDER BY member_pubkey")?
            .query_map(params![access_key(identity)], |row| {
                Ok(DepartmentGrant { member_pubkey: row.get(0)?, role: row.get::<_, String>(1)?.parse().ok() })
            })?
            .collect::<Result<_, _>>()?;
        let matter: bool = tx.query_row(&format!("SELECT {}", GRANTS_MATTER), [], |row| row.get(0))?;
        tx.commit()?;
        Ok((grants, matter))
    }

    /// `member`'s grant of `identity` (None: the primary), if any (#147).
    pub fn find_grant(&self, identity: Option<&str>, member: &str) -> anyhow::Result<Option<DepartmentGrant>> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        Ok(conn
            .query_row(
                "SELECT member_pubkey, role FROM identity_access WHERE identity_pubkey = ?1 AND member_pubkey = ?2",
                params![access_key(identity), member],
                |row| Ok(DepartmentGrant { member_pubkey: row.get(0)?, role: row.get::<_, String>(1)?.parse().ok() }),
            )
            .optional()?)
    }

    /// Grants `member` `identity` (None: the primary) as a `member`, recorded as
    /// `identity_access_granted` by `actor`. False when it was granted already.
    pub fn grant_identity(&self, identity: Option<&str>, member: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<bool> {
        Ok(self.grant_identity_as(identity, member, crate::registry::DepartmentRole::Member, actor, now)? == GrantOutcome::Granted)
    }

    /// Grants `member` `identity` (None: the primary) with `role` in its department (#147), in one
    /// transaction. A new grant is recorded as `identity_access_granted`; a lead appointed, by a new
    /// grant or a changed role, also as `department_lead_appointed`, and a lead made a member as
    /// `department_lead_removed`, all by `actor`. An administrator only identity refuses it.
    /// Appointing the first lead while grants don't matter yet first grants the primary to every
    /// member who may sign, as adding the first identity does. A lead made a member keeps their
    /// grant and their own connections; what they issued for other members of the department ends.
    pub fn grant_identity_as(
        &self,
        identity: Option<&str>,
        member: &str,
        role: crate::registry::DepartmentRole,
        actor: Option<&str>,
        now: DateTime<Utc>,
    ) -> anyhow::Result<GrantOutcome> {
        self.grant_identity_by(identity, member, role, actor, None, now)
    }

    /// `grant_identity_as`, for a lead acting on their department (#147): with `acting_lead`,
    /// refused unless they lead it, and when `member` is another lead, both read in the same
    /// transaction as the write. None: an administrator, who changes any grant.
    pub fn grant_identity_by(
        &self,
        identity: Option<&str>,
        member: &str,
        role: crate::registry::DepartmentRole,
        actor: Option<&str>,
        acting_lead: Option<&str>,
        now: DateTime<Utc>,
    ) -> anyhow::Result<GrantOutcome> {
        use crate::registry::DepartmentRole;
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        if is_admin_only(&tx, identity)? {
            return Ok(GrantOutcome::AdminOnly);
        }
        if let Some(lead) = acting_lead {
            if !may_lead(&tx, lead, identity)? {
                return Ok(GrantOutcome::NotALead);
            }
        }
        if role == DepartmentRole::Lead {
            grant_primary_before_grants_matter(&tx, now)?;
        }
        let current: Option<String> = tx
            .query_row(
                "SELECT role FROM identity_access WHERE identity_pubkey = ?1 AND member_pubkey = ?2",
                params![access_key(identity), member],
                |row| row.get(0),
            )
            .optional()?;
        if acting_lead.is_some_and(|lead| lead != member) && current.as_deref() == Some(DepartmentRole::Lead.as_str()) {
            return Ok(GrantOutcome::AnotherLead);
        }
        let detail = Some(format!("role={}", role));
        let outcome = match current {
            None => {
                tx.execute(
                    "INSERT INTO identity_access (identity_pubkey, member_pubkey, granted_by, granted_at, role) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![access_key(identity), member, actor, db_time(now), role.as_str()],
                )?;
                audit::record(&tx, &Audit { actor, member: Some(member), identity, detail: detail.clone(), ..Audit::new(action::IDENTITY_ACCESS_GRANTED) }, now)?;
                if role == DepartmentRole::Lead {
                    audit::record(&tx, &Audit { actor, member: Some(member), identity, detail, ..Audit::new(action::DEPARTMENT_LEAD_APPOINTED) }, now)?;
                }
                GrantOutcome::Granted
            }
            Some(current) if current == role.as_str() => GrantOutcome::Unchanged,
            Some(current) => {
                tx.execute(
                    "UPDATE identity_access SET role = ?3 WHERE identity_pubkey = ?1 AND member_pubkey = ?2",
                    params![access_key(identity), member, role.as_str()],
                )?;
                let change = if role == DepartmentRole::Lead { action::DEPARTMENT_LEAD_APPOINTED } else { action::DEPARTMENT_LEAD_REMOVED };
                audit::record(
                    &tx,
                    &Audit { actor, member: Some(member), identity, detail: Some(format!("from={};to={}", current, role)), ..Audit::new(change) },
                    now,
                )?;
                // A lead made a member no longer manages the department's connections.
                if role != DepartmentRole::Lead {
                    revoke_issued_for_others(&tx, member, now)?;
                }
                GrantOutcome::RoleChanged
            }
        };
        tx.commit()?;
        Ok(outcome)
    }

    /// Marks or unmarks `identity` (None: the primary) administrator only (#147), recorded as
    /// `identity_admin_only_changed` by `actor`. Marking is refused while anyone but an
    /// administrator may use it: while it has grants, or, for a primary whose grants don't matter
    /// yet, while any signer may sign. Their access is removed first, each removal recorded.
    pub fn set_identity_admin_only(&self, identity: Option<&str>, admin_only: bool, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<AdminOnlyOutcome> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let outcome = set_admin_only_in(&tx, identity, admin_only, actor, now)?;
        if outcome == AdminOnlyOutcome::Changed {
            tx.commit()?;
        }
        Ok(outcome)
    }

    /// Removes `member`'s grant of `identity` (None: the primary), and in the same transaction
    /// revokes their active connections and unused tokens for it (`access_removed`), each recorded,
    /// as a role change does (#77). Recorded as `identity_access_removed` by `actor`. Returns how
    /// many connections and tokens it revoked, or None when there was no grant.
    pub fn remove_identity_grant(&self, identity: Option<&str>, member: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<Option<(usize, usize)>> {
        match self.remove_identity_grant_by(identity, member, actor, None, now)? {
            RemoveGrantOutcome::Removed { connections, tokens } => Ok(Some((connections, tokens))),
            RemoveGrantOutcome::NotGranted => Ok(None),
            RemoveGrantOutcome::NotALead | RemoveGrantOutcome::AnotherLead => anyhow::bail!("no acting lead was named"),
        }
    }

    /// `remove_identity_grant`, for a lead acting on their department (#147): with `acting_lead`,
    /// refused unless they lead it, and when `member` is another lead, both read in the same
    /// transaction as the removal. None: an administrator, who removes any grant.
    pub fn remove_identity_grant_by(
        &self,
        identity: Option<&str>,
        member: &str,
        actor: Option<&str>,
        acting_lead: Option<&str>,
        now: DateTime<Utc>,
    ) -> anyhow::Result<RemoveGrantOutcome> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        if let Some(lead) = acting_lead {
            if !may_lead(&tx, lead, identity)? {
                return Ok(RemoveGrantOutcome::NotALead);
            }
            let current: Option<String> = tx
                .query_row(
                    "SELECT role FROM identity_access WHERE identity_pubkey = ?1 AND member_pubkey = ?2",
                    params![access_key(identity), member],
                    |row| row.get(0),
                )
                .optional()?;
            if lead != member && current.as_deref() == Some(crate::registry::DepartmentRole::Lead.as_str()) {
                return Ok(RemoveGrantOutcome::AnotherLead);
            }
        }
        let removed = tx.execute("DELETE FROM identity_access WHERE identity_pubkey = ?1 AND member_pubkey = ?2", params![access_key(identity), member])?;
        if removed == 0 {
            return Ok(RemoveGrantOutcome::NotGranted);
        }
        audit::record(&tx, &Audit { actor, member: Some(member), identity, ..Audit::new(action::IDENTITY_ACCESS_REMOVED) }, now)?;
        // An administrator may still use it, so only a member who no longer may loses anything.
        let (connections, tokens) = if may_use_identity(&tx, member, identity)? { (0, 0) } else { revoke_identity_access(&tx, member, identity, now)? };
        // A lead whose grant is removed no longer manages the department's connections.
        revoke_issued_for_others(&tx, member, now)?;
        tx.commit()?;
        Ok(RemoveGrantOutcome::Removed { connections, tokens })
    }

    /// Retires an identity other than the primary (#146), in one transaction: every active
    /// connection and unused token for it is revoked (`identity_retired`), each recorded; its grants
    /// are removed; its encrypted key is cleared, so the key is gone; and it is marked retired,
    /// recorded as `identity_retired` by `actor`. Its signing log and audit events are kept. The
    /// caller removes it from the running keyring.
    pub fn retire_identity(&self, pubkey: &str, actor: Option<&str>, now: DateTime<Utc>) -> anyhow::Result<RetireOutcome> {
        let mut conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let tx = conn.transaction()?;
        let found = tx
            .query_row(&format!("SELECT {} FROM identities WHERE pubkey = ?1", IDENTITY_COLUMNS), params![pubkey], identity_from_row)
            .optional()?;
        let identity = match found {
            None => return Ok(RetireOutcome::NotFound),
            Some(identity) if identity.is_primary => return Ok(RetireOutcome::Primary),
            Some(identity) if identity.retired_at.is_some() => return Ok(RetireOutcome::AlreadyRetired),
            Some(identity) => identity,
        };
        let (connections, tokens) = revoke_all_for_identity(&tx, pubkey, IDENTITY_RETIRED_REASON, now)?;
        tx.execute("DELETE FROM identity_access WHERE identity_pubkey = ?1", params![pubkey])?;
        tx.execute("UPDATE identities SET key_file = NULL, retired_at = ?2 WHERE pubkey = ?1", params![pubkey, db_time(now)])?;
        // A member's own key (#138) names its owner, and says it was theirs.
        let owned = if identity.owner_pubkey.is_some() { ";owned=true" } else { "" };
        audit::record(
            &tx,
            &Audit {
                actor,
                member: identity.owner_pubkey.as_deref(),
                identity: Some(pubkey),
                detail: Some(format!("label={} connections_revoked={} tokens_revoked={}{}", identity.label, connections, tokens, owned)),
                ..Audit::new(action::IDENTITY_RETIRED)
            },
            now,
        )?;
        tx.commit()?;
        Ok(RetireOutcome::Retired { connections, tokens })
    }

    /// How many active connections and unused tokens sign as `identity` (hex, never the primary):
    /// what retiring it would revoke, for the console's confirmation (#146).
    pub fn identity_usage(&self, identity: &str) -> anyhow::Result<(usize, usize)> {
        let conn = self.conn.lock().map_err(|e| anyhow::anyhow!("Lock error: {}", e))?;
        let connections: i64 = conn.query_row("SELECT count(*) FROM nip46_connections WHERE identity_pubkey = ?1 AND revoked_at IS NULL", params![identity], |row| row.get(0))?;
        let tokens: i64 =
            conn.query_row("SELECT count(*) FROM nip46_tokens WHERE identity_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL", params![identity], |row| row.get(0))?;
        Ok((connections as usize, tokens as usize))
    }
}

/// `set_identity_admin_only`, in the caller's transaction, which commits only on `Changed`.
fn set_admin_only_in(conn: &Connection, identity: Option<&str>, admin_only: bool, actor: Option<&str>, now: DateTime<Utc>) -> rusqlite::Result<AdminOnlyOutcome> {
    let target = "CASE WHEN ?1 = '' THEN is_primary = 1 ELSE pubkey = ?1 END";
    let current: Option<(String, bool)> = conn
        .query_row(
            &format!("SELECT pubkey, admin_only FROM identities WHERE retired_at IS NULL AND {}", target),
            params![access_key(identity)],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0)),
        )
        .optional()?;
    let Some((_, current)) = current else { return Ok(AdminOnlyOutcome::NotFound) };
    if current == admin_only {
        return Ok(AdminOnlyOutcome::Unchanged);
    }
    if admin_only {
        let granted: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM identity_access WHERE identity_pubkey = ?1)", params![access_key(identity)], |row| row.get(0))?;
        let implicit: bool = identity.is_none()
            && conn.query_row(
                &format!("SELECT NOT {} AND EXISTS(SELECT 1 FROM team_members WHERE role = 'signer')", GRANTS_MATTER),
                [],
                |row| row.get(0),
            )?;
        if granted || implicit {
            return Ok(AdminOnlyOutcome::HasMembers);
        }
    }
    conn.execute(&format!("UPDATE identities SET admin_only = ?2 WHERE retired_at IS NULL AND {}", target), params![access_key(identity), admin_only as i64])?;
    audit::record(conn, &Audit { actor, identity, detail: Some(format!("admin_only={}", admin_only)), ..Audit::new(action::IDENTITY_ADMIN_ONLY_CHANGED) }, now)?;
    Ok(AdminOnlyOutcome::Changed)
}

/// Renames an identity in the caller's transaction, recorded as `identity_renamed`. False when
/// there is none.
fn rename_in(conn: &Connection, pubkey: &str, label: &str, actor: Option<&str>, now: DateTime<Utc>) -> rusqlite::Result<bool> {
    let changed = conn.execute("UPDATE identities SET label = ?2 WHERE pubkey = ?1", params![pubkey, label])?;
    if changed > 0 {
        audit::record(conn, &Audit { actor, identity: Some(pubkey), detail: Some(format!("label={}", label)), ..Audit::new(action::IDENTITY_RENAMED) }, now)?;
    }
    Ok(changed > 0)
}

/// Why connections and tokens are revoked when their identity is retired (#146).
pub const IDENTITY_RETIRED_REASON: &str = "identity_retired";

/// Revokes every active connection and unused token that signs as `identity` (hex, never the
/// primary), whoever they are for, with `reason`, recording each, inside the caller's transaction.
fn revoke_all_for_identity(conn: &Connection, identity: &str, reason: &str, now: DateTime<Utc>) -> rusqlite::Result<(usize, usize)> {
    let connections: Vec<(String, String, String)> = {
        let mut stmt = conn.prepare("SELECT id, client_pubkey, for_pubkey FROM nip46_connections WHERE identity_pubkey = ?1 AND revoked_at IS NULL")?;
        let rows = stmt.query_map(params![identity], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let tokens: Vec<(String, String)> = {
        let mut stmt = conn.prepare("SELECT id, for_pubkey FROM nip46_tokens WHERE identity_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL")?;
        let rows = stmt.query_map(params![identity], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    conn.execute(
        "UPDATE nip46_tokens SET revoked_at = ?2 WHERE identity_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL",
        params![identity, now.to_rfc3339()],
    )?;
    conn.execute(
        "UPDATE nip46_connections SET revoked_at = ?2, revoked_reason = ?3 WHERE identity_pubkey = ?1 AND revoked_at IS NULL",
        params![identity, now.to_rfc3339(), reason],
    )?;
    let detail = format!("reason={}", reason);
    for (id, client, member) in &connections {
        audit::record(
            conn,
            &Audit {
                member: Some(member),
                connection_id: Some(id),
                client_pubkey: Some(client),
                identity: Some(identity),
                detail: Some(detail.clone()),
                ..Audit::new(action::CONNECTION_REVOKED)
            },
            now,
        )?;
    }
    for (id, member) in &tokens {
        audit::record(
            conn,
            &Audit { member: Some(member), token_id: Some(id), identity: Some(identity), detail: Some(detail.clone()), ..Audit::new(action::TOKEN_REVOKED) },
            now,
        )?;
    }
    Ok((connections.len(), tokens.len()))
}

/// Revokes `member`'s active connections and unused tokens for `identity` (None: the primary),
/// recording each, inside the caller's transaction.
fn revoke_identity_access(conn: &Connection, member: &str, identity: Option<&str>, now: DateTime<Utc>) -> rusqlite::Result<(usize, usize)> {
    const SAME_IDENTITY: &str = "COALESCE(identity_pubkey, '') = ?2";
    let key = access_key(identity);
    let connections: Vec<(String, String)> = {
        let mut stmt = conn.prepare(&format!("SELECT id, client_pubkey FROM nip46_connections WHERE for_pubkey = ?1 AND revoked_at IS NULL AND {}", SAME_IDENTITY))?;
        let rows = stmt.query_map(params![member, key], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    let tokens: Vec<String> = {
        let mut stmt = conn.prepare(&format!("SELECT id FROM nip46_tokens WHERE for_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL AND {}", SAME_IDENTITY))?;
        let rows = stmt.query_map(params![member, key], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    conn.execute(
        &format!("UPDATE nip46_tokens SET revoked_at = ?3 WHERE for_pubkey = ?1 AND revoked_at IS NULL AND used_at IS NULL AND {}", SAME_IDENTITY),
        params![member, key, now.to_rfc3339()],
    )?;
    conn.execute(
        &format!("UPDATE nip46_connections SET revoked_at = ?3, revoked_reason = 'access_removed' WHERE for_pubkey = ?1 AND revoked_at IS NULL AND {}", SAME_IDENTITY),
        params![member, key, now.to_rfc3339()],
    )?;
    for (id, client) in &connections {
        audit::record(
            conn,
            &Audit {
                member: Some(member),
                connection_id: Some(id),
                client_pubkey: Some(client),
                identity,
                detail: Some("reason=access_removed".to_string()),
                ..Audit::new(action::CONNECTION_REVOKED)
            },
            now,
        )?;
    }
    for id in &tokens {
        audit::record(
            conn,
            &Audit { member: Some(member), token_id: Some(id), identity, detail: Some("reason=access_removed".to_string()), ..Audit::new(action::TOKEN_REVOKED) },
            now,
        )?;
    }
    Ok((connections.len(), tokens.len()))
}
