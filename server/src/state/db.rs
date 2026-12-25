//! Durable backing store: the SQLite schema, per-mutation row writes, the
//! reload into memory, and the one-time import of the legacy JSON snapshot.

use super::*;

#[derive(Deserialize)]
pub(super) struct LegacyMember {
    pub(super) id: Uuid,
    pub(super) username: String,
    pub(super) fingerprint: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct LegacyChannel {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) kind: ChannelKind,
    pub(super) messages: Vec<Envelope>,
}

#[derive(Deserialize)]
pub(super) struct LegacyDmThread {
    pub(super) id: Uuid,
    pub(super) messages: Vec<Envelope>,
}

#[derive(Deserialize, Default)]
pub(super) struct LegacySnapshot {
    pub(super) members: Vec<LegacyMember>,
    pub(super) channels: Vec<LegacyChannel>,
    #[serde(default)]
    pub(super) dm_threads: Vec<LegacyDmThread>,
}

/// What a sender is told when their message could not be written.
pub(super) const STORE_FAILED: &str = "the server could not store the message; try again";

/// What a member is told when a change they made (a role, a channel, a file)
/// could not be written, and so was not made.
pub(super) const CHANGE_NOT_SAVED: &str = "the server could not save this change; try again";

impl PartyState {
    /// Run one logical mutation as one database transaction, so the rows it
    /// touches (refcount, file reference, message, audit entry) commit together
    /// or not at all. A failed statement is still only logged — memory has
    /// already moved on — but a crash can no longer leave half a mutation on
    /// disk. Nests safely: an inner call inside an open transaction just runs.
    ///
    /// For housekeeping nobody is waiting on. What a member asked for goes
    /// through [`Self::with_tx_or_undo`], which does not confirm a lost write.
    pub(super) fn with_tx<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let began = self.begin_tx().unwrap_or(false);
        let out = f(self);
        if began {
            self.commit_tx();
        }
        out
    }

    /// [`Self::with_tx`] for a change a member is told the outcome of: when any
    /// row, or the commit itself, cannot be written (a full disk usually fails
    /// at the commit), nothing is kept — the transaction is rolled back, memory
    /// is reloaded from the database — and the caller gets an `Err` instead of
    /// a confirmation for something the next restart would undo. For a role or
    /// a channel's privacy, that silent undo gives back access that was removed.
    pub(super) fn with_tx_or_undo<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let began = self.begin_tx().map_err(|()| CHANGE_NOT_SAVED.to_string())?;
        if !began {
            return f(self);
        }
        self.write_failed.set(false);
        // Taken before `f` changes them: a member whose own row was never
        // written cannot be read back, and must not keep what is undone here.
        let before = self.members.clone();
        let out = f(self);
        // A refusal is committed as before: its own bookkeeping is balanced.
        if out.is_ok() && self.write_failed.get() {
            self.rollback_tx();
        } else if self.commit_tx() || out.is_err() {
            return out;
        }
        self.reload_after_rollback(before);
        Err(CHANGE_NOT_SAVED.to_string())
    }

    pub(super) fn in_tx(&self) -> bool {
        self.db.as_ref().is_some_and(|conn| !conn.is_autocommit())
    }

    /// Open a transaction. `Ok(false)` when there is no database or one is
    /// already open; `Err` when the database refused.
    fn begin_tx(&self) -> Result<bool, ()> {
        match &self.db {
            Some(conn) if conn.is_autocommit() => match conn.execute_batch("BEGIN") {
                Ok(()) => Ok(true),
                Err(e) => {
                    tracing::error!(error = %e, "could not begin a party.db transaction");
                    Err(())
                }
            },
            _ => Ok(false),
        }
    }

    /// Commit, then delete the bytes of the blobs released on the way. Returns
    /// whether the rows are on disk; if not, the transaction is rolled back.
    fn commit_tx(&mut self) -> bool {
        if let Some(conn) = &self.db {
            if let Err(e) = conn.execute_batch("COMMIT") {
                tracing::error!(error = %e, "could not commit a party.db transaction");
                self.rollback_tx();
                return false;
            }
        }
        for hash in std::mem::take(&mut self.released_blobs) {
            if !self.blobs.contains_key(&hash) {
                self.delete_blob_bytes(&hash);
            }
        }
        true
    }

    /// Undo the open transaction. Blobs it released are still referenced by
    /// the rows that survive, so their bytes stay.
    fn rollback_tx(&mut self) {
        self.released_blobs.clear();
        if let Some(conn) = &self.db {
            // SQLite may have rolled back by itself (a full disk does that).
            if !conn.is_autocommit() {
                if let Err(e) = conn.execute_batch("ROLLBACK") {
                    tracing::error!(error = %e, "could not roll back a party.db transaction");
                }
            }
        }
    }

    /// Make memory match the database again after a rollback. Who is online is
    /// known only in memory, so it is carried over, as is any member whose own
    /// row was never written: they are connected, and must stay a member.
    ///
    /// When even that fails, `out_of_step` is set and nobody is served until
    /// [`Self::back_in_step`] succeeds: memory still holds the undone change.
    fn reload_after_rollback(&mut self, before: Members) {
        self.out_of_step = false;
        if let Err(e) = self.reload_from_db() {
            tracing::error!(error = %e, "could not reload party.db after a failed write");
            self.members = before;
            self.out_of_step = true;
            return;
        }
        for (id, old) in before {
            match self.members.get_mut(&id) {
                Some(m) => m.online = old.online,
                None => {
                    self.members.insert(id, old);
                }
            }
        }
    }

    /// Whether memory matches the database, after trying again if it did not.
    pub fn back_in_step(&mut self) -> bool {
        if self.out_of_step {
            let before = self.members.clone();
            self.reload_after_rollback(before);
        }
        !self.out_of_step
    }

    /// Mirror one mutation to the database, when there is one. A failure is
    /// logged and noted, for [`Self::with_tx_or_undo`] to act on.
    fn mirror<T>(&self, what: &str, write: impl FnOnce(&Connection) -> rusqlite::Result<T>) {
        if let Some(conn) = &self.db {
            if let Err(e) = write(conn) {
                tracing::error!(error = %e, "failed to {what}");
                self.write_failed.set(true);
            }
        }
    }

    pub(super) fn persist_member(&self, m: &Member) {
        self.mirror("persist party member", |conn| {
            insert_member_row(conn, m.id, &m.username, m.fingerprint.as_deref(), m.role)
        });
    }

    pub(super) fn persist_file_ref(&self, r: &FileRef) {
        self.mirror("persist file reference", |conn| {
            execute_cached(
                conn,
                "INSERT OR REPLACE INTO file_refs
                    (id, hash, name, uploader, location, is_dm, shared_at, default_perms, grants)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    r.id.to_string(),
                    r.hash,
                    r.name,
                    r.uploader.to_string(),
                    r.location.to_string(),
                    r.is_dm as i64,
                    r.shared_at as i64,
                    serde_json::to_string(&r.default_perms).expect("FilePermissions serializes"),
                    serde_json::to_string(
                        &r.grants
                            .iter()
                            .map(|(k, v)| (k.to_string(), *v))
                            .collect::<HashMap<String, FilePermissions>>()
                    )
                    .expect("grants serialize")
                ],
            )
        });
    }

    /// Delete exactly one share. Deleting by `(hash, location)` would drop every
    /// share of that content in that place while only one refcount was released.
    pub(super) fn delete_file_ref_row(&self, id: Uuid) {
        self.mirror("delete file reference", |conn| {
            execute_cached(
                conn,
                "DELETE FROM file_refs WHERE id = ?1",
                params![id.to_string()],
            )
        });
    }

    pub(super) fn delete_blob_row(&self, hash: &str) {
        self.mirror("delete blob row", |conn| {
            execute_cached(conn, "DELETE FROM blobs WHERE hash = ?1", params![hash])
        });
    }

    /// Remove a channel's rows — its messages, its file references and the
    /// channel itself — as one transaction.
    pub(super) fn delete_channel_rows(&self, channel: Uuid) {
        let id = channel.to_string();
        self.mirror("delete channel rows", |conn| {
            atomically(conn, |conn| {
                for sql in [
                    "DELETE FROM messages WHERE channel_id = ?1",
                    "DELETE FROM file_refs WHERE location = ?1",
                    "DELETE FROM channels WHERE id = ?1",
                ] {
                    execute_cached(conn, sql, params![id])?;
                }
                Ok(())
            })
        });
    }

    pub(super) fn persist_audit(&self, r: &AuditRecord) {
        self.mirror("persist audit entry", |conn| {
            execute_cached(
                conn,
                "INSERT INTO audit (at, actor, action, detail) VALUES (?1, ?2, ?3, ?4)",
                params![r.at as i64, r.actor.to_string(), r.action, r.detail],
            )?;
            execute_cached(
                conn,
                "DELETE FROM audit WHERE id <= ?1",
                params![conn.last_insert_rowid() - MAX_AUDIT_ROWS],
            )
        });
    }

    /// Store a member who was removed, or banned.
    pub(super) fn persist_removed(&self, m: &Member, banned: bool) {
        self.mirror("persist removed party member", |conn| {
            atomically(conn, |conn| {
                insert_member_row(conn, m.id, &m.username, m.fingerprint.as_deref(), m.role)?;
                execute_cached(
                    conn,
                    "UPDATE members SET removed = ?1 WHERE id = ?2",
                    params![if banned { "banned" } else { "removed" }, m.id.to_string()],
                )
            })
        });
    }

    pub(super) fn persist_channel(&self, c: &Channel, position: usize) {
        self.mirror("persist party channel", |conn| {
            insert_channel_row(conn, c.id, &c.name, c.kind, &c.members, position)
        });
    }

    /// Write a channel message's row. An `Err` means it is not stored, and
    /// the caller must not confirm it (QUAL-05): unlike the bookkeeping rows,
    /// a message is the thing a sender is told was kept.
    pub(super) fn persist_message(&self, e: &Envelope) -> Result<(), String> {
        let Some(conn) = &self.db else { return Ok(()) };
        insert_message_row(conn, e).map_err(|e| {
            tracing::error!(error = %e, "failed to persist party message");
            STORE_FAILED.to_string()
        })
    }

    /// The DM twin of [`Self::persist_message`].
    pub(super) fn persist_dm(&self, thread_id: Uuid, e: &Envelope) -> Result<(), String> {
        let Some(conn) = &self.db else { return Ok(()) };
        insert_dm_message_row(conn, thread_id, e).map_err(|e| {
            tracing::error!(error = %e, "failed to persist party direct message");
            STORE_FAILED.to_string()
        })
    }

    pub(super) fn persist_blob_row(&self, hash: &str, size: u64, mime: &str, refcount: u32) {
        self.mirror("persist file blob row", |conn| {
            insert_blob_row(conn, hash, size, mime, refcount)
        });
    }

    pub(super) fn persist_blob_refcount(&self, hash: &str, refcount: u32) {
        self.mirror("update file blob refcount", |conn| {
            execute_cached(
                conn,
                "UPDATE blobs SET refcount = ?1 WHERE hash = ?2",
                params![refcount, hash],
            )
        });
    }

    /// Rebuild the in-memory model from the database. Presence resets to offline.
    pub(super) fn reload_from_db(&mut self) -> anyhow::Result<()> {
        let conn = self
            .db
            .as_ref()
            .expect("reload_from_db requires an open database");
        let resident = self.resident_history;

        let blob_dir = self
            .blob_dir
            .as_ref()
            .expect("reload_from_db requires a blob directory");

        let (members, removed) = load_members(conn)?;
        let channels = load_channels(conn, resident)?;
        let dm_threads = load_dm_threads(conn, resident)?;
        let blobs = load_blobs(conn, blob_dir)?;
        let file_refs = load_file_refs(conn, &blobs, &members, &removed)?;
        let audit = load_audit(conn)?;

        self.members = members;
        self.removed = removed;
        self.channels = channels;
        self.dm_threads = dm_threads;
        self.blobs = blobs;
        self.file_refs = file_refs;
        self.audit = audit;
        Ok(())
    }
}

// --- Free-standing SQLite helpers ----------------------------------------------

type Members = HashMap<Uuid, Member>;
type Removed = HashMap<Uuid, RemovedMember>;

/// Everyone who joined: the current members, and those removed or banned.
fn load_members(conn: &Connection) -> anyhow::Result<(Members, Removed)> {
    let mut members = HashMap::new();
    let mut removed = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, username, fingerprint, role, removed FROM members")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    for row in rows {
        let (id, username, fingerprint, role, state) = row?;
        let id = Uuid::parse_str(&id)?;
        let member = Member {
            id,
            username,
            fingerprint,
            online: false,
            // An unparseable role falls back to the least
            // privileged value: a damaged row must not grant authority.
            role: serde_json::from_str(&role).unwrap_or(Role::Guest),
        };
        if state.is_empty() {
            members.insert(id, member);
        } else {
            // Any other value than "removed" is a ban (fail closed).
            let banned = state != "removed";
            removed.insert(id, RemovedMember { member, banned });
        }
    }
    Ok((members, removed))
}

fn load_channels(conn: &Connection, resident: usize) -> anyhow::Result<Vec<Channel>> {
    let mut channels = Vec::new();
    let mut stmt =
        conn.prepare("SELECT id, name, kind, members FROM channels ORDER BY position ASC")?;
    let raw: Vec<(String, String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    for (id, name, kind, members) in raw {
        let id = Uuid::parse_str(&id)?;
        let kind: ChannelKind = serde_json::from_str(&kind)?;
        let members: Vec<Uuid> = serde_json::from_str::<Vec<String>>(&members)
            .unwrap_or_default()
            .iter()
            .filter_map(|s| Uuid::parse_str(s).ok())
            .collect();
        let history = load_history(conn, ThreadTable::Channel(id), resident)?;
        channels.push(Channel {
            id,
            name,
            kind,
            members,
            history,
        });
    }
    Ok(channels)
}

fn load_dm_threads(conn: &Connection, resident: usize) -> anyhow::Result<HashMap<Uuid, DmThread>> {
    let mut dm_threads = HashMap::new();
    let mut stmt = conn.prepare("SELECT id FROM dm_threads")?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<_, _>>()?;
    for id in ids {
        let id = Uuid::parse_str(&id)?;
        let history = load_history(conn, ThreadTable::Dm(id), resident)?;
        dm_threads.insert(id, DmThread { id, history });
    }
    Ok(dm_threads)
}

fn load_blobs(conn: &Connection, blob_dir: &Path) -> anyhow::Result<HashMap<String, BlobRecord>> {
    let mut blobs = HashMap::new();
    let mut stmt = conn.prepare("SELECT hash, size, mime, refcount FROM blobs")?;
    let raw: Vec<(String, i64, String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    for (hash, size, mime, refcount) in raw {
        // Presence check only: bytes are read on demand.
        if !blob_dir.join(&hash).is_file() {
            tracing::error!(hash = %hash, "blob bytes missing on disk; skipping");
            continue;
        }
        blobs.insert(
            hash,
            BlobRecord {
                size: size as u64,
                // An older server stored whatever it was sent.
                mime: normalize_mime(&mime),
                data: None,
                refcount: refcount as u32,
            },
        );
    }
    Ok(blobs)
}

fn load_file_refs(
    conn: &Connection,
    blobs: &HashMap<String, BlobRecord>,
    members: &Members,
    removed: &Removed,
) -> anyhow::Result<Vec<FileRef>> {
    let mut file_refs = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT id, hash, name, uploader, location, is_dm, shared_at,
                default_perms, grants
         FROM file_refs ORDER BY shared_at ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    for row in rows {
        let (id, hash, name, uploader, location, is_dm, shared_at, default_perms, grants) = row?;
        // A reference to a vanished blob grants nothing; drop it.
        if !blobs.contains_key(&hash) {
            continue;
        }
        let uploader = Uuid::parse_str(&uploader)?;
        let location = Uuid::parse_str(&location)?;
        // Not a column: the thread id is derived from its two members.
        let dm_peer = (is_dm != 0)
            .then(|| {
                members
                    .keys()
                    .chain(removed.keys())
                    .copied()
                    .find(|m| messenger_core::party::dm_thread_id(uploader, *m) == location)
            })
            .flatten();
        file_refs.push(FileRef {
            id: Uuid::parse_str(&id)?,
            // An unparseable grant falls back to the default.
            default_perms: serde_json::from_str(&default_perms).unwrap_or_default(),
            grants: serde_json::from_str::<HashMap<String, FilePermissions>>(&grants)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(k, v)| Uuid::parse_str(&k).ok().map(|id| (id, v)))
                .collect(),
            hash,
            name,
            uploader,
            location,
            is_dm: is_dm != 0,
            dm_peer,
            shared_at: shared_at as u64,
        });
    }
    Ok(file_refs)
}

fn load_audit(conn: &Connection) -> anyhow::Result<Vec<AuditRecord>> {
    let mut audit = Vec::new();
    let mut stmt =
        conn.prepare("SELECT at, actor, action, detail FROM audit ORDER BY id DESC LIMIT ?1")?;
    let rows = stmt.query_map(params![MAX_AUDIT_ENTRIES as i64], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
    })?;
    for row in rows {
        let (at, actor, action, detail): (i64, String, String, String) = row?;
        audit.push(AuditRecord {
            at: at as u64,
            actor: Uuid::parse_str(&actor)?,
            action,
            detail,
        });
    }
    // Read newest-first for the LIMIT; stored oldest-first.
    audit.reverse();
    Ok(audit)
}

/// Create the schema if it does not yet exist.
pub(super) fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS members (
             id          TEXT PRIMARY KEY,
             username    TEXT NOT NULL,
             fingerprint TEXT
         );
         CREATE TABLE IF NOT EXISTS channels (
             id       TEXT PRIMARY KEY,
             name     TEXT NOT NULL,
             kind     TEXT NOT NULL,
             position INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS messages (
             channel_id TEXT NOT NULL,
             seq        INTEGER NOT NULL,
             envelope   TEXT NOT NULL,
             PRIMARY KEY (channel_id, seq)
         );
         CREATE TABLE IF NOT EXISTS dm_threads (
             id TEXT PRIMARY KEY
         );
         CREATE TABLE IF NOT EXISTS dm_messages (
             thread_id TEXT NOT NULL,
             seq       INTEGER NOT NULL,
             envelope  TEXT NOT NULL,
             PRIMARY KEY (thread_id, seq)
         );
         CREATE TABLE IF NOT EXISTS blobs (
             hash     TEXT PRIMARY KEY,
             size     INTEGER NOT NULL,
             mime     TEXT NOT NULL,
             refcount INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS file_refs (
             id            TEXT PRIMARY KEY,
             hash          TEXT NOT NULL,
             name          TEXT NOT NULL,
             uploader      TEXT NOT NULL,
             location      TEXT NOT NULL,
             is_dm         INTEGER NOT NULL,
             shared_at     INTEGER NOT NULL,
             -- No DEFAULT needed here: every insert writes both. The ALTER
             -- below carries one, because that is what existing rows need.
             default_perms TEXT NOT NULL,
             grants        TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS audit (
             id     INTEGER PRIMARY KEY AUTOINCREMENT,
             at     INTEGER NOT NULL,
             actor  TEXT NOT NULL,
             action TEXT NOT NULL,
             detail TEXT NOT NULL
         );",
    )?;
    // Columns added after the first release; "duplicate column" is the expected
    // answer on a database that already has them.
    for sql in [
        "ALTER TABLE members ADD COLUMN role TEXT NOT NULL DEFAULT '\"Member\"'",
        // Empty for a member; "removed" or "banned" for someone who is not.
        "ALTER TABLE members ADD COLUMN removed TEXT NOT NULL DEFAULT ''",
        "ALTER TABLE channels ADD COLUMN members TEXT NOT NULL DEFAULT '[]'",
        // Give legacy (hash, location)-keyed rows a per-share id (`randomblob`
        // is per row; 32 undashed hex characters parse as a UUID).
        "ALTER TABLE file_refs ADD COLUMN id TEXT",
        // Per-file permissions; existing shares keep `FilePermissions::default()`.
        "ALTER TABLE file_refs ADD COLUMN default_perms TEXT NOT NULL          DEFAULT '{\"view\":true,\"download\":true,\"delete\":false,\"share\":false}'",
        "ALTER TABLE file_refs ADD COLUMN grants TEXT NOT NULL DEFAULT '{}'",
    ] {
        if let Err(e) = conn.execute(sql, []) {
            if !e.to_string().contains("duplicate column name") {
                return Err(e);
            }
        }
    }
    conn.execute_batch(
        "UPDATE file_refs SET id = lower(hex(randomblob(16))) WHERE id IS NULL OR id = '';
         CREATE UNIQUE INDEX IF NOT EXISTS file_refs_id ON file_refs (id);
         -- Channel deletion removes references by location.
         CREATE INDEX IF NOT EXISTS file_refs_location ON file_refs (location);",
    )
}

/// Tune a freshly opened database for a server that writes on every request
/// under the global state lock (SQLite's defaults cost several fsyncs per
/// statement):
///
/// - **WAL** appends to a log and lets readers proceed alongside the writer.
/// - **`synchronous=NORMAL`** syncs at checkpoints: safe against an app crash; a
///   power cut can lose the last few commits, never corrupt the database.
/// - **`secure_delete`** overwrites deleted rows, so a deleted message is not
///   left readable in the file's free space.
/// - **`busy_timeout`** waits out an external reader's lock (a backup, a shell).
/// - The statement cache holds every statement this module issues.
pub(super) fn configure_connection(conn: &Connection) -> rusqlite::Result<()> {
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        // Some filesystems cannot hold a WAL; SQLite's fallback still works.
        tracing::warn!(journal_mode = %mode, "party.db could not switch to WAL mode");
    }
    conn.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA secure_delete = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE_CAPACITY);
    Ok(())
}

/// Comfortably more than the distinct statements this module prepares.
const STATEMENT_CACHE_CAPACITY: usize = 64;

/// Run one statement through the connection's prepared-statement cache.
pub(super) fn execute_cached<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> rusqlite::Result<usize> {
    conn.prepare_cached(sql)?.execute(params)
}

/// Run `f` inside a transaction, unless one is already open (SQLite refuses a
/// nested `BEGIN`; the outer transaction then provides the atomicity).
pub(super) fn atomically<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    if !conn.is_autocommit() {
        return f(conn);
    }
    let tx = conn.unchecked_transaction()?;
    let out = f(&tx)?;
    tx.commit()?;
    Ok(out)
}

pub(super) fn insert_blob_row(
    conn: &Connection,
    hash: &str,
    size: u64,
    mime: &str,
    refcount: u32,
) -> rusqlite::Result<()> {
    execute_cached(
        conn,
        "INSERT OR REPLACE INTO blobs (hash, size, mime, refcount) VALUES (?1, ?2, ?3, ?4)",
        params![hash, size as i64, mime, refcount],
    )?;
    Ok(())
}

/// True when no members, channels, or DM threads exist yet (a pristine database).
pub(super) fn db_is_empty(conn: &Connection) -> rusqlite::Result<bool> {
    Ok(table_count(conn, CountedTable::Members)? == 0
        && table_count(conn, CountedTable::Channels)? == 0
        && table_count(conn, CountedTable::DmThreads)? == 0)
}

/// The tables `table_count` will count. A table name cannot be bound as a
/// parameter, so it is interpolated — from this closed set only.
#[derive(Debug, Clone, Copy)]
pub(super) enum CountedTable {
    Members,
    Channels,
    DmThreads,
}

impl CountedTable {
    /// The literal that goes into the SQL. Every arm is a fixed string.
    pub(super) fn as_sql(self) -> &'static str {
        match self {
            CountedTable::Members => "members",
            CountedTable::Channels => "channels",
            CountedTable::DmThreads => "dm_threads",
        }
    }
}

pub(super) fn table_count(conn: &Connection, table: CountedTable) -> rusqlite::Result<i64> {
    conn.query_row(
        &format!("SELECT COUNT(*) FROM {}", table.as_sql()),
        [],
        |r| r.get(0),
    )
}

pub(super) fn insert_member_row(
    conn: &Connection,
    id: Uuid,
    username: &str,
    fingerprint: Option<&str>,
    role: Role,
) -> rusqlite::Result<()> {
    let role = serde_json::to_string(&role).expect("Role serializes");
    execute_cached(
        conn,
        "INSERT OR REPLACE INTO members (id, username, fingerprint, role) VALUES (?1, ?2, ?3, ?4)",
        params![id.to_string(), username, fingerprint, role],
    )?;
    Ok(())
}

pub(super) fn insert_channel_row(
    conn: &Connection,
    id: Uuid,
    name: &str,
    kind: ChannelKind,
    members: &[Uuid],
    position: usize,
) -> rusqlite::Result<()> {
    let kind = serde_json::to_string(&kind).expect("ChannelKind serializes");
    let members = serde_json::to_string(&members.iter().map(|m| m.to_string()).collect::<Vec<_>>())
        .expect("member list serializes");
    execute_cached(
        conn,
        "INSERT OR REPLACE INTO channels (id, name, kind, members, position)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id.to_string(), name, kind, members, position as i64],
    )?;
    Ok(())
}

/// Delete channel and DM messages older than `cutoff_ms`, keeping each
/// thread's newest row (it is where the next sequence number comes from on a
/// restart). Returns how many rows went.
pub(super) fn prune_messages_before(conn: &Connection, cutoff_ms: u64) -> rusqlite::Result<usize> {
    let cutoff = cutoff_ms.min(i64::MAX as u64) as i64;
    let channels = execute_cached(
        conn,
        "DELETE FROM messages
          WHERE json_extract(envelope, '$.timestamp') < ?1
            AND seq < (SELECT MAX(m.seq) FROM messages m WHERE m.channel_id = messages.channel_id)",
        params![cutoff],
    )?;
    let dms = execute_cached(
        conn,
        "DELETE FROM dm_messages
          WHERE json_extract(envelope, '$.timestamp') < ?1
            AND seq < (SELECT MAX(d.seq) FROM dm_messages d WHERE d.thread_id = dm_messages.thread_id)",
        params![cutoff],
    )?;
    Ok(channels + dms)
}

pub(super) fn insert_message_row(conn: &Connection, e: &Envelope) -> rusqlite::Result<()> {
    let json = serde_json::to_string(e).expect("Envelope serializes");
    execute_cached(
        conn,
        "INSERT OR REPLACE INTO messages (channel_id, seq, envelope) VALUES (?1, ?2, ?3)",
        params![e.channel.to_string(), e.seq as i64, json],
    )?;
    Ok(())
}

pub(super) fn insert_dm_message_row(
    conn: &Connection,
    thread_id: Uuid,
    e: &Envelope,
) -> rusqlite::Result<()> {
    let json = serde_json::to_string(e).expect("Envelope serializes");
    // One transaction for the thread row and its message.
    atomically(conn, |conn| {
        execute_cached(
            conn,
            "INSERT OR IGNORE INTO dm_threads (id) VALUES (?1)",
            params![thread_id.to_string()],
        )?;
        execute_cached(
            conn,
            "INSERT OR REPLACE INTO dm_messages (thread_id, seq, envelope) VALUES (?1, ?2, ?3)",
            params![thread_id.to_string(), e.seq as i64, json],
        )?;
        Ok(())
    })
}

/// Remove staging files a previous run left behind. Best effort: one orphaned
/// temporary is not worth failing a server start over.
pub(super) fn sweep_staging_files(blob_dir: &Path) {
    let entries = match std::fs::read_dir(blob_dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!(error = %e, dir = %blob_dir.display(), "could not scan for staging files");
            return;
        }
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(STAGING_PREFIX) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Ok(()) => removed += 1,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    path = %entry.path().display(),
                    "could not remove an orphaned staging file"
                );
            }
        }
    }
    if removed > 0 {
        tracing::info!(
            count = removed,
            "removed staging files left by a previous run"
        );
    }
}

/// The two tables history lives in, with the thread each row is keyed by (a
/// closed set, interpolated like [`CountedTable`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum ThreadTable {
    Channel(Uuid),
    Dm(Uuid),
}

impl ThreadTable {
    fn sql(self) -> (&'static str, &'static str, Uuid) {
        match self {
            ThreadTable::Channel(id) => ("messages", "channel_id", id),
            ThreadTable::Dm(id) => ("dm_messages", "thread_id", id),
        }
    }
}

/// Decode stored envelope rows, skipping (and logging) any that will not parse,
/// so one damaged row cannot stop the server starting. Numbering comes from the
/// highest stored seq, so it is unaffected.
fn decode_rows(rows: Vec<(i64, String)>) -> Vec<Envelope> {
    rows.into_iter()
        .filter_map(|(seq, json)| match serde_json::from_str(&json) {
            Ok(env) => Some(repair_envelope(env)),
            Err(e) => {
                tracing::error!(seq, error = %e, "skipping an undecodable stored message");
                None
            }
        })
        .collect()
}

/// Load a thread for memory: its newest `resident` envelopes, and the highest
/// seq it has ever stored (only the tail is read, so startup does not scale
/// with history).
pub(super) fn load_history(
    conn: &Connection,
    table: ThreadTable,
    resident: usize,
) -> anyhow::Result<History> {
    let (table, key_col, key) = table.sql();
    let key = key.to_string();
    let last_seq: Option<i64> = conn
        .prepare_cached(&format!(
            "SELECT MAX(seq) FROM {table} WHERE {key_col} = ?1"
        ))?
        .query_row(params![key], |r| r.get(0))?;
    let rows: Vec<(i64, String)> = conn
        .prepare_cached(&format!(
            "SELECT seq, envelope FROM {table} WHERE {key_col} = ?1 ORDER BY seq DESC LIMIT ?2"
        ))?
        .query_map(params![key, resident as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    let complete = rows.len() < resident;
    let mut tail = decode_rows(rows);
    tail.reverse();
    Ok(History::from_tail(
        tail,
        last_seq.unwrap_or(0).max(0) as u64,
        complete,
    ))
}

/// One page of a thread's envelopes after `since_seq` (at most
/// [`MAX_HISTORY_BATCH`] rows; the caller applies the byte budget).
pub(super) fn load_page(
    conn: &Connection,
    table: ThreadTable,
    since_seq: u64,
) -> anyhow::Result<Vec<Envelope>> {
    let (table, key_col, key) = table.sql();
    let rows: Vec<(i64, String)> = conn
        .prepare_cached(&format!(
            "SELECT seq, envelope FROM {table} WHERE {key_col} = ?1 AND seq > ?2 \
             ORDER BY seq ASC LIMIT ?3"
        ))?
        .query_map(
            params![
                key.to_string(),
                i64::try_from(since_seq).unwrap_or(i64::MAX),
                messenger_core::party::MAX_HISTORY_BATCH as i64
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .collect::<Result<_, _>>()?;
    Ok(decode_rows(rows))
}

/// Bound the member-supplied strings of a stored file message: an older server
/// stored them as sent, and oversized metadata made every page carrying it
/// unsendable.
pub(super) fn repair_envelope(mut env: Envelope) -> Envelope {
    if let MessagePayload::File(meta) = &mut env.payload {
        meta.name = sanitize_filename(&meta.name);
        meta.mime = normalize_mime(&meta.mime);
    }
    env
}

/// One-time import of a legacy JSON snapshot into the (empty) database, in a single
/// transaction so it is all-or-nothing.
pub(super) fn import_legacy_snapshot(conn: &Connection, path: &Path) -> anyhow::Result<()> {
    let json = std::fs::read_to_string(path)?;
    let snap: LegacySnapshot = serde_json::from_str(&json)?;

    let tx = conn.unchecked_transaction()?;
    for m in &snap.members {
        insert_member_row(
            &tx,
            m.id,
            &m.username,
            m.fingerprint.as_deref(),
            Role::Member,
        )?;
    }
    for (position, c) in snap.channels.iter().enumerate() {
        insert_channel_row(&tx, c.id, &c.name, c.kind, &[], position)?;
        for e in &c.messages {
            insert_message_row(&tx, e)?;
        }
    }
    for t in &snap.dm_threads {
        for e in &t.messages {
            insert_dm_message_row(&tx, t.id, e)?;
        }
    }
    tx.commit()?;
    Ok(())
}
