//! Instances, local accounts and settings persisted in SQLite; migrations via `PRAGMA user_version`.
use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::{path::Path, sync::Mutex};

use crate::{
    authz::{Access, Role},
    crypto::Cipher,
    hub::{Batch, Sample},
    i18n::msg,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Sabnzbd,
    Qbittorrent,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Sabnzbd => "sabnzbd",
            Kind::Qbittorrent => "qbittorrent",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Sabnzbd => "SABnzbd",
            Kind::Qbittorrent => "qBittorrent",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "sabnzbd" => Ok(Kind::Sabnzbd),
            "qbittorrent" => Ok(Kind::Qbittorrent),
            _ => bail!(msg!("unknown instance type: {0}", s)),
        }
    }
}

// No `Debug`: the secret would end up in the logs.
#[derive(Clone)]
pub struct Instance {
    pub id: i64,
    pub kind: Kind,
    pub name: String,
    pub base_url: String,
    pub username: Option<String>,
    /// Empty if it can't be decrypted (another `OXYDECK_SECRET_KEY`): one is never saved empty.
    pub secret: String,
    pub enabled: bool,
    /// Disk size, typed by hand for qBittorrent, which does not report it. Always empty for SABnzbd.
    pub disk_bytes: Option<u64>,
}

impl Instance {
    /// Saved secret for a form that left it blank. Only for the same software at the same address:
    /// otherwise typing another one would be enough to get the secret sent there.
    pub fn secret_for(&self, kind: Kind, base_url: &str) -> Result<&str> {
        if (self.kind, self.base_url.as_str()) != (kind, base_url) {
            bail!(msg!("the address or the type has changed: enter the API key / password again"));
        }
        if self.secret.is_empty() {
            bail!(msg!("can't decrypt the secret (did OXYDECK_SECRET_KEY change?)"));
        }
        Ok(&self.secret)
    }
}

/// Data from an add/edit form. `secret: None` = keep the old one (edit).
// No `Debug`: the secret would end up in the logs.
#[derive(Clone)]
pub struct NewInstance {
    pub kind: Kind,
    pub name: String,
    pub base_url: String,
    pub username: Option<String>,
    pub secret: Option<String>,
    pub enabled: bool,
    pub disk_bytes: Option<u64>,
}

impl NewInstance {
    /// `disk_bytes` column: SQLite only has signed integers.
    fn disk(&self) -> Option<i64> {
        self.disk_bytes.filter(|_| self.kind == Kind::Qbittorrent).and_then(|b| i64::try_from(b).ok())
    }
}

/// Marks the file as a database of Oxydeck 0.1.0 or later ("OXYD"). The builds before it also counted from 1, with
/// other tables.
const APPLICATION_ID: i64 = 0x4F58_5944;

/// Never change an entry already released: add one at the end.
const MIGRATIONS: &[&str] = &[
    "PRAGMA application_id = 0x4F585944;
    CREATE TABLE instances (
        id          INTEGER PRIMARY KEY,
        kind        TEXT NOT NULL CHECK (kind IN ('sabnzbd','qbittorrent')),
        name        TEXT NOT NULL UNIQUE,
        base_url    TEXT NOT NULL,
        username    TEXT,
        secret_enc  BLOB NOT NULL,
        enabled     INTEGER NOT NULL DEFAULT 1,
        disk_bytes  INTEGER,
        created_at  TEXT NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE settings (key TEXT PRIMARY KEY, value_enc BLOB NOT NULL);
    CREATE TABLE users (
        id            INTEGER PRIMARY KEY,
        username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
        password_hash TEXT NOT NULL,
        role          TEXT NOT NULL DEFAULT 'viewer' CHECK (role IN ('viewer','instance_admin','admin')),
        created_at    TEXT NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE sso_users (
        id           INTEGER PRIMARY KEY,
        subject      TEXT NOT NULL UNIQUE,
        username     TEXT NOT NULL,
        name         TEXT NOT NULL,
        role         TEXT NOT NULL DEFAULT 'viewer' CHECK (role IN ('viewer','instance_admin','admin')),
        admin_group  TEXT,
        created_at   TEXT NOT NULL DEFAULT (datetime('now'))
    );
    CREATE TABLE user_instances (
        user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
        instance_id  INTEGER NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
        PRIMARY KEY (user_id, instance_id)
    ) WITHOUT ROWID;
    CREATE TABLE sso_user_instances (
        user_id      INTEGER NOT NULL REFERENCES sso_users (id) ON DELETE CASCADE,
        instance_id  INTEGER NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
        PRIMARY KEY (user_id, instance_id)
    ) WITHOUT ROWID;",
    "CREATE TABLE samples (
        instance_id  INTEGER NOT NULL REFERENCES instances (id) ON DELETE CASCADE,
        ts           INTEGER NOT NULL,
        speed_bps    INTEGER NOT NULL,
        up_bps       INTEGER,
        every        INTEGER NOT NULL,
        PRIMARY KEY (instance_id, ts)
    ) WITHOUT ROWID;",
];

/// An account kept in the database, local or OpenID Connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Account {
    Local(i64),
    Sso(i64),
}

impl Account {
    /// ID, accounts table and the table of their instances.
    fn tables(self) -> (i64, &'static str, &'static str) {
        match self {
            Account::Local(id) => (id, "users", "user_instances"),
            Account::Sso(id) => (id, "sso_users", "sso_user_instances"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub created_at: String,
    pub access: Access,
}

/// OpenID Connect account, recorded at its first sign-in.
#[derive(Clone, Debug)]
pub struct SsoUser {
    pub id: i64,
    /// Digest of the issuer and the account ID: it never changes.
    pub subject: String,
    pub username: String,
    pub name: String,
    pub created_at: String,
    /// Admin group the person belonged to at their last sign-in.
    pub admin_group: Option<String>,
    /// Rights granted in Oxydeck, ignoring the group.
    pub access: Access,
}

/// Local account username: 1 to 64 characters, with no space or control character.
pub fn check_username(raw: &str) -> Result<String> {
    let u = raw.trim();
    if u.is_empty() || u.chars().count() > 64 {
        bail!(msg!("the username must be 1 to 64 characters long"));
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control() || c == '|') {
        bail!(msg!("the username can't contain spaces or “|”"));
    }
    Ok(u.to_string())
}

pub fn normalize_url(raw: &str) -> Result<String> {
    let url = raw.trim().trim_end_matches('/');
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() <= "https://".len() {
        bail!(msg!("the URL must start with http:// or https://"));
    }
    Ok(url.to_string())
}

pub struct Store {
    conn: Mutex<Connection>,
    cipher: Cipher,
}

impl Store {
    /// The database answers: for the health probe.
    pub fn ping(&self) -> Result<()> {
        self.conn.lock().unwrap().query_row("SELECT 1", [], |_| Ok(()))?;
        Ok(())
    }

    pub fn open(path: &Path, key: &[u8; 32]) -> Result<Self> {
        Self::init(Connection::open(path)?, key)
    }

    pub fn in_memory(key: &[u8; 32]) -> Result<Self> {
        Self::init(Connection::open_in_memory()?, key)
    }

    fn init(mut conn: Connection, key: &[u8; 32]) -> Result<Self> {
        // Deleting an account or an instance takes its linked rights with it: SQLite reuses freed IDs.
        conn.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let app: i64 = conn.query_row("PRAGMA application_id", [], |r| r.get(0))?;
        anyhow::ensure!(
            version == 0 || app == APPLICATION_ID,
            "the database comes from a development build older than Oxydeck 0.1.0, or from another program: \
             move it away to start with a new one"
        );
        // An older Oxydeck would misread it, or damage it.
        anyhow::ensure!(
            version <= MIGRATIONS.len() as i64,
            "the database was written by a newer version of Oxydeck (schema {version}, this one knows up to {}): \
             start that version, or restore the copy made before the upgrade",
            MIGRATIONS.len()
        );
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
        }
        Ok(Store { conn: Mutex::new(conn), cipher: Cipher::new(key) })
    }

    fn row(&self, r: &rusqlite::Row) -> rusqlite::Result<(Instance, Vec<u8>)> {
        let kind: String = r.get(1)?;
        Ok((
            Instance {
                id: r.get(0)?,
                kind: Kind::parse(&kind).unwrap_or(Kind::Sabnzbd),
                name: r.get(2)?,
                base_url: r.get(3)?,
                username: r.get(4)?,
                secret: String::new(),
                enabled: r.get(6)?,
                disk_bytes: r.get::<_, Option<i64>>(7)?.and_then(|b| u64::try_from(b).ok()),
            },
            r.get(5)?,
        ))
    }

    /// With another key the instance stays listed, without its secret: it can then be typed again, or the instance deleted.
    fn decrypt(&self, (mut inst, enc): (Instance, Vec<u8>)) -> Instance {
        inst.secret = self.cipher.open(&enc).unwrap_or_default();
        inst
    }

    const COLS: &str = "id, kind, name, base_url, username, secret_enc, enabled, disk_bytes";

    pub fn list(&self) -> Result<Vec<Instance>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {} FROM instances ORDER BY name", Self::COLS))?;
        let rows = stmt.query_map([], |r| self.row(r))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().map(|r| self.decrypt(r)).collect())
    }

    pub fn get(&self, id: i64) -> Result<Option<Instance>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(&format!("SELECT {} FROM instances WHERE id = ?1", Self::COLS), [id], |r| self.row(r))
            .optional()?;
        Ok(row.map(|r| self.decrypt(r)))
    }

    fn check(new: &NewInstance) -> Result<String> {
        if new.name.trim().is_empty() {
            bail!(msg!("the name is required"));
        }
        if new.kind == Kind::Qbittorrent && new.username.as_deref().is_none_or(|u| u.trim().is_empty()) {
            bail!(msg!("the WebUI username is required for qBittorrent"));
        }
        normalize_url(&new.base_url)
    }

    fn map_unique(e: rusqlite::Error) -> anyhow::Error {
        if e.to_string().contains("UNIQUE") { anyhow!(msg!("an instance already has this name")) } else { e.into() }
    }

    pub fn create(&self, new: NewInstance) -> Result<i64> {
        let (url, disk) = (Self::check(&new)?, new.disk());
        let secret =
            new.secret.filter(|s| !s.is_empty()).ok_or_else(|| anyhow!(msg!("the API key / password is required")))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO instances (kind, name, base_url, username, secret_enc, enabled, disk_bytes) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![new.kind.as_str(), new.name.trim(), url, new.username, self.cipher.seal(&secret), new.enabled, disk],
        )
        .map_err(Self::map_unique)?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update(&self, id: i64, new: NewInstance) -> Result<()> {
        let (url, disk) = (Self::check(&new)?, new.disk());
        let typed = new.secret.filter(|s| !s.is_empty());
        if typed.is_none() {
            self.get(id)?.ok_or_else(|| anyhow!(msg!("instance not found")))?.secret_for(new.kind, &url)?;
        }
        let conn = self.conn.lock().unwrap();
        let n = match typed {
            Some(secret) => conn.execute(
                "UPDATE instances SET kind=?1, name=?2, base_url=?3, username=?4, enabled=?5, disk_bytes=?6, secret_enc=?7 WHERE id=?8",
                params![new.kind.as_str(), new.name.trim(), url, new.username, new.enabled, disk, self.cipher.seal(&secret), id],
            ),
            None => conn.execute(
                "UPDATE instances SET kind=?1, name=?2, base_url=?3, username=?4, enabled=?5, disk_bytes=?6 WHERE id=?7",
                params![new.kind.as_str(), new.name.trim(), url, new.username, new.enabled, disk, id],
            ),
        }
        .map_err(Self::map_unique)?;
        if n == 0 {
            bail!(msg!("instance not found"));
        }
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM instances WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- Readings of the charts, so that they survive a restart ----

    /// Writes what is new, and drops what is older than `oldest` (ms). An instance deleted in the meantime is ignored.
    pub fn save_samples(&self, batches: &[Batch], oldest: i64) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        for b in batches {
            // `i64::MAX`: everything, for an instance that starts again from nothing.
            let before = if b.afresh { i64::MAX } else { oldest };
            tx.prepare_cached("DELETE FROM samples WHERE instance_id = ?1 AND ts < ?2")?
                .execute([b.instance, before])?;
            // The same moment twice: only if the clock went back.
            let mut insert = tx.prepare_cached(
                "INSERT OR REPLACE INTO samples (instance_id, ts, speed_bps, up_bps, every)
                 SELECT id, ?2, ?3, ?4, ?5 FROM instances WHERE id = ?1",
            )?;
            for s in &b.new {
                let up = s.up_bps.map(|v| v as i64);
                insert.execute(params![b.instance, s.ts, s.speed_bps as i64, up, s.every])?;
            }
        }
        Ok(tx.commit()?)
    }

    /// Readings of an instance from `oldest` to `now` (ms), in order: none from the future, if the clock went back.
    pub fn samples(&self, instance: i64, oldest: i64, now: i64) -> Result<Vec<Sample>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare_cached(
            "SELECT ts, speed_bps, up_bps, every FROM samples
             WHERE instance_id = ?1 AND ts BETWEEN ?2 AND ?3 ORDER BY ts",
        )?;
        let rows = stmt.query_map([instance, oldest, now], |r| {
            Ok(Sample {
                ts: r.get(0)?,
                speed_bps: r.get::<_, i64>(1)? as u64,
                up_bps: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                every: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- Settings (all encrypted, like instance secrets) ----

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let enc: Option<Vec<u8>> =
            conn.query_row("SELECT value_enc FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
        enc.map(|e| self.cipher.open(&e)).transpose()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO settings (key, value_enc) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value_enc = excluded.value_enc",
            params![key, self.cipher.seal(value)],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    // ---- Local accounts (password hashed with argon2 by the caller) ----

    const USER_COLS: &str = "id, username, created_at, role, password_hash";

    /// Account without its access, its role and its password hash.
    fn user_row(r: &rusqlite::Row) -> rusqlite::Result<(User, String, String)> {
        let user = User { id: r.get(0)?, username: r.get(1)?, created_at: r.get(2)?, access: Access::default() };
        Ok((user, r.get(3)?, r.get(4)?))
    }

    pub fn list_users(&self) -> Result<Vec<User>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare(&format!("SELECT {} FROM users ORDER BY username COLLATE NOCASE", Self::USER_COLS))?;
        let rows = stmt.query_map([], Self::user_row)?;
        rows.map(|row| {
            let (mut user, role, _) = row?;
            user.access = read_access(&conn, Account::Local(user.id), &role)?;
            Ok(user)
        })
        .collect()
    }

    pub fn count_users(&self) -> Result<i64> {
        Ok(self.conn.lock().unwrap().query_row("SELECT count(*) FROM users", [], |r| r.get(0))?)
    }

    /// Account and its password hash, looked up by login username.
    pub fn find_user(&self, username: &str) -> Result<Option<(User, String)>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                &format!("SELECT {} FROM users WHERE username = ?1", Self::USER_COLS),
                [username.trim()],
                Self::user_row,
            )
            .optional()?;
        let Some((mut user, role, hash)) = row else { return Ok(None) };
        user.access = read_access(&conn, Account::Local(user.id), &role)?;
        Ok(Some((user, hash)))
    }

    pub fn create_user(&self, username: &str, password_hash: &str, access: &Access) -> Result<i64> {
        let username = check_username(username)?;
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO users (username, password_hash) VALUES (?1, ?2)", params![username, password_hash])
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                    anyhow!(msg!("the account “{0}” already exists", username))
                }
                e => e.into(),
            })?;
        let id = tx.last_insert_rowid();
        write_access(&tx, Account::Local(id), access)?;
        tx.commit()?;
        Ok(id)
    }

    /// Creates the very first account, a global admin. The condition is in the query: impossible once an account exists.
    pub fn create_first_user(&self, username: &str, password_hash: &str) -> Result<String> {
        let username = check_username(username)?;
        let n = self.conn.lock().unwrap().execute(
            "INSERT INTO users (username, password_hash, role) SELECT ?1, ?2, 'admin' WHERE NOT EXISTS (SELECT 1 FROM users)",
            params![username, password_hash],
        )?;
        if n == 0 {
            bail!(msg!("an account already exists"));
        }
        Ok(username)
    }

    pub fn set_user_password(&self, id: i64, password_hash: &str) -> Result<()> {
        let n = self
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE users SET password_hash = ?2 WHERE id = ?1", params![id, password_hash])?;
        if n == 0 {
            bail!(msg!("account not found"));
        }
        Ok(())
    }

    // ---- OpenID Connect accounts ----

    const SSO_COLS: &str = "id, subject, username, name, created_at, admin_group, role";

    fn sso_row(r: &rusqlite::Row) -> rusqlite::Result<(SsoUser, String)> {
        let user = SsoUser {
            id: r.get(0)?,
            subject: r.get(1)?,
            username: r.get(2)?,
            name: r.get(3)?,
            created_at: r.get(4)?,
            admin_group: r.get(5)?,
            access: Access::default(),
        };
        Ok((user, r.get(6)?))
    }

    pub fn list_sso_users(&self) -> Result<Vec<SsoUser>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare(&format!("SELECT {} FROM sso_users ORDER BY username COLLATE NOCASE, id", Self::SSO_COLS))?;
        let rows = stmt.query_map([], Self::sso_row)?;
        rows.map(|row| {
            let (mut user, role) = row?;
            user.access = read_access(&conn, Account::Sso(user.id), &role)?;
            Ok(user)
        })
        .collect()
    }

    pub fn find_sso_user(&self, subject: &str) -> Result<Option<SsoUser>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                &format!("SELECT {} FROM sso_users WHERE subject = ?1", Self::SSO_COLS),
                [subject],
                Self::sso_row,
            )
            .optional()?;
        let Some((mut user, role)) = row else { return Ok(None) };
        user.access = read_access(&conn, Account::Sso(user.id), &role)?;
        Ok(Some(user))
    }

    /// Records a sign-in: an unknown account is created as Viewer, with no instance; a known account keeps its rights.
    pub fn save_sso_login(&self, subject: &str, username: &str, name: &str, admin_group: Option<&str>) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "INSERT INTO sso_users (subject, username, name, admin_group) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (subject) DO UPDATE SET username = excluded.username, name = excluded.name, admin_group = excluded.admin_group",
            params![subject, username, name, admin_group],
        )?;
        Ok(())
    }

    // ---- Rights and deletion, for both kinds of accounts ----

    /// `env_admin`: the environment sets an account, which stays a global admin no matter what.
    pub fn set_access(&self, account: Account, access: &Access, env_admin: bool) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        write_access(&tx, account, access)?;
        if !env_admin {
            keep_an_admin(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Also refuses to delete the last local account: the first-run wizard would reopen to everyone.
    pub fn delete_account(&self, account: Account, env_admin: bool) -> Result<()> {
        let (id, table, _) = account.tables();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id])?;
        if matches!(account, Account::Local(_)) {
            if tx.query_row("SELECT count(*) = 0 FROM users", [], |r| r.get(0))? {
                bail!(msg!("can't delete the last local account"));
            }
            if !env_admin {
                keep_an_admin(&tx)?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// At least one local account must remain a global admin. OpenID Connect accounts don't count:
/// with a provider that is down or misconfigured, nobody could fix things.
fn keep_an_admin(tx: &Transaction) -> Result<()> {
    if tx.query_row("SELECT NOT EXISTS (SELECT 1 FROM users WHERE role = 'admin')", [], |r| r.get(0))? {
        bail!(msg!("at least one local account must remain Global admin"));
    }
    Ok(())
}

fn read_access(conn: &Connection, account: Account, role: &str) -> Result<Access> {
    let (id, _, links) = account.tables();
    let mut stmt = conn.prepare_cached(&format!("SELECT instance_id FROM {links} WHERE user_id = ?1"))?;
    let instances = stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(Access { role: Role::parse(role).unwrap_or_default(), instances })
}

/// An instance deleted in the meantime is ignored.
fn write_access(tx: &Transaction, account: Account, access: &Access) -> Result<()> {
    let (id, table, links) = account.tables();
    if tx.execute(&format!("UPDATE {table} SET role = ?2 WHERE id = ?1"), params![id, access.role.code()])? == 0 {
        bail!(msg!("account not found"));
    }
    tx.execute(&format!("DELETE FROM {links} WHERE user_id = ?1"), [id])?;
    for instance in &access.instances {
        tx.execute(
            &format!("INSERT INTO {links} (user_id, instance_id) SELECT ?1, id FROM instances WHERE id = ?2"),
            [id, *instance],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sab(name: &str, secret: Option<&str>) -> NewInstance {
        NewInstance {
            kind: Kind::Sabnzbd,
            name: name.into(),
            base_url: "https://sab.example/".into(),
            username: None,
            secret: secret.map(Into::into),
            enabled: true,
            disk_bytes: None,
        }
    }

    #[test]
    fn the_disk_size_belongs_to_qbittorrent() {
        let s = Store::in_memory(&[0; 32]).unwrap();
        let qbit = || NewInstance {
            kind: Kind::Qbittorrent,
            username: Some("u".into()),
            disk_bytes: Some(2 << 40),
            ..sab("q", Some("k"))
        };
        let id = s.create(qbit()).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().disk_bytes, Some(2 << 40));
        // With or without a new password, and cleared.
        s.update(id, NewInstance { secret: None, disk_bytes: Some(3 << 40), ..qbit() }).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().disk_bytes, Some(3 << 40));
        s.update(id, NewInstance { disk_bytes: None, ..qbit() }).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().disk_bytes, None);
        // Now SABnzbd, which reports its own: nothing is kept.
        s.update(id, NewInstance { kind: Kind::Sabnzbd, ..qbit() }).unwrap();
        assert_eq!(s.list().unwrap()[0].disk_bytes, None);
    }

    #[test]
    fn readings_are_kept_per_instance_and_forgotten_with_it() {
        let s = Store::in_memory(&[0; 32]).unwrap();
        let id = s.create(sab("a", Some("k"))).unwrap();
        let at = |ts| Sample { ts, speed_bps: ts as u64, up_bps: (ts > 2).then_some(7), every: 5000 };
        let save = |instance, afresh, ts: &[i64], oldest| {
            let new = ts.iter().map(|t| at(*t)).collect();
            s.save_samples(&[Batch { instance, afresh, new }], oldest).unwrap();
        };
        let kept = || s.samples(id, 0, 100).unwrap().iter().map(|s| s.ts).collect::<Vec<_>>();
        save(id, true, &[1, 2, 3], 0);
        save(id, false, &[3, 4, 200], 2);
        assert_eq!(kept(), [2, 3, 4], "neither too old nor from the future");
        assert_eq!(s.samples(id, 3, 3).unwrap(), [at(3)]);
        save(id, true, &[9], 0);
        assert_eq!(kept(), [9], "started again from nothing");
        // An instance that no longer exists stops nothing, and takes its readings with it.
        save(id + 1, true, &[5], 0);
        assert!(s.samples(id + 1, 0, 100).unwrap().is_empty());
        s.delete(id).unwrap();
        assert!(kept().is_empty());
    }

    #[test]
    fn a_database_of_the_first_version_is_upgraded_with_its_content() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let secret = Cipher::new(&[0; 32]).seal("k");
        conn.execute(
            "INSERT INTO instances (kind, name, base_url, secret_enc) VALUES ('sabnzbd', 'a', 'https://x', ?1)",
            [secret],
        )
        .unwrap();
        let s = Store::init(conn, &[0; 32]).unwrap();
        let list = s.list().unwrap();
        assert_eq!((list.len(), list[0].secret.as_str()), (1, "k"));
        assert!(s.samples(list[0].id, 0, i64::MAX).unwrap().is_empty());
    }

    #[test]
    fn normalize_url_rules() {
        assert_eq!(normalize_url(" https://x/ ").unwrap(), "https://x");
        assert!(normalize_url("x").is_err());
        assert!(normalize_url("https://").is_err());
    }

    #[test]
    fn a_kept_secret_never_follows_a_new_address() {
        let s = Store::in_memory(&[7; 32]).unwrap();
        let id = s.create(sab("nas", Some("k1"))).unwrap();
        let elsewhere =
            |secret: Option<&str>| NewInstance { base_url: "https://evil.example".into(), ..sab("nas", secret) };
        assert!(s.update(id, elsewhere(None)).unwrap_err().to_string().contains("the address or the type has changed"));
        assert!(s.update(id, NewInstance { kind: Kind::Qbittorrent, ..sab("nas", None) }).is_err());
        assert_eq!(s.get(id).unwrap().unwrap().base_url, "https://sab.example");
        s.update(id, elsewhere(Some("k2"))).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().secret, "k2");
        // The same address, typed with a trailing slash.
        s.update(id, NewInstance { base_url: "https://evil.example/".into(), ..sab("nas", None) }).unwrap();
        assert!(s.update(id + 1, sab("other", None)).unwrap_err().to_string().contains("instance not found"));
    }

    #[test]
    fn a_database_from_a_newer_version_is_refused() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "application_id", APPLICATION_ID).unwrap();
        conn.pragma_update(None, "user_version", MIGRATIONS.len() as i64 + 1).unwrap();
        let err = Store::init(conn, &[7; 32]).err().unwrap().to_string();
        assert!(err.contains("newer version of Oxydeck"), "{err}");
    }

    #[test]
    fn a_database_from_a_development_build_is_refused_untouched() {
        for version in 1..=5 {
            let conn = Connection::open_in_memory().unwrap();
            conn.pragma_update(None, "user_version", version).unwrap();
            let err = Store::init(conn, &[7; 32]).err().unwrap().to_string();
            assert!(err.contains("development build older than Oxydeck 0.1.0"), "{version}: {err}");
        }
    }

    #[test]
    fn a_new_database_is_marked_and_opens_again() {
        let path = std::env::temp_dir().join(format!("oxydeck-store-{}.db", std::process::id()));
        let id = Store::open(&path, &[7; 32]).unwrap().create(sab("nas", Some("k1"))).unwrap();
        let s = Store::open(&path, &[7; 32]).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().secret, "k1");
        let pragma = |name: &str| -> i64 {
            s.conn.lock().unwrap().query_row(&format!("PRAGMA {name}"), [], |r| r.get(0)).unwrap()
        };
        assert_eq!((pragma("application_id"), pragma("user_version")), (APPLICATION_ID, MIGRATIONS.len() as i64));
        drop(s);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn another_key_leaves_the_instances_listed_without_their_secret() {
        let path = std::env::temp_dir().join(format!("oxydeck-key-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let id = Store::open(&path, &[7; 32]).unwrap().create(sab("nas", Some("k1"))).unwrap();
        let s = Store::open(&path, &[8; 32]).unwrap();
        let listed = s.list().unwrap();
        assert_eq!((listed.len(), listed[0].name.as_str(), listed[0].secret.as_str()), (1, "nas", ""));
        // Nothing left to keep: the secret has to be typed again.
        assert!(s.update(id, sab("nas", None)).is_err());
        s.update(id, sab("nas", Some("k2"))).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().secret, "k2");
        drop(s);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn crud_and_secret_kept() {
        let s = Store::in_memory(&[1; 32]).unwrap();
        let id = s.create(sab("nas", Some("k1"))).unwrap();
        let got = s.get(id).unwrap().unwrap();
        assert_eq!((got.base_url.as_str(), got.secret.as_str()), ("https://sab.example", "k1"));

        s.update(id, sab("ygg2", None)).unwrap();
        let got = s.get(id).unwrap().unwrap();
        assert_eq!((got.name.as_str(), got.secret.as_str()), ("ygg2", "k1"));

        s.update(id, sab("ygg2", Some("k2"))).unwrap();
        assert_eq!(s.get(id).unwrap().unwrap().secret, "k2");

        assert!(s.create(sab("ygg2", Some("x"))).is_err(), "duplicate name");
        assert!(s.create(sab("other", None)).is_err(), "secret required");
        let mut qb = sab("qb", Some("pw"));
        qb.kind = Kind::Qbittorrent;
        assert!(s.create(qb.clone()).is_err(), "username required for qBittorrent");
        qb.username = Some("admin".into());
        assert!(s.create(qb).is_ok());

        s.delete(id).unwrap();
        assert_eq!(s.list().unwrap().len(), 1, "only the qBittorrent instance remains");
    }

    #[test]
    fn users_crud() {
        let s = Store::in_memory(&[1; 32]).unwrap();
        assert_eq!(s.count_users().unwrap(), 0);
        let admin = Access::admin();
        let hash = |name: &str| s.find_user(name).unwrap().map(|(u, hash)| (u.username, hash));
        let id = s.create_user(" alice ", "h1", &admin).unwrap();
        assert!(s.create_user("ALICE", "h2", &admin).is_err(), "unique username, case ignored");
        assert!(s.create_user("a b", "h", &admin).is_err());
        assert!(s.create_user("", "h", &admin).is_err());
        assert_eq!(hash("Alice"), Some(("alice".into(), "h1".into())));
        s.set_user_password(id, "h3").unwrap();
        assert_eq!(hash("alice").unwrap().1, "h3");
        assert_eq!(s.list_users().unwrap()[0].username, "alice");
        for env_admin in [false, true] {
            assert!(s.delete_account(Account::Local(id), env_admin).is_err(), "last account");
        }
        assert!(s.create_first_user("eve", "h").is_err(), "an account already exists");
        s.create_user("bob", "h", &admin).unwrap();
        s.delete_account(Account::Local(id), false).unwrap();
        assert!(hash("alice").is_none());
        assert!(s.set_user_password(id, "h").is_err());
        assert!(s.set_access(Account::Local(id), &admin, false).is_err(), "deleted account");
    }

    #[test]
    fn rights_disappear_with_the_instance_or_the_account() {
        let s = Store::in_memory(&[1; 32]).unwrap();
        s.create_first_user("dave", "h").unwrap();
        let (a, b) = (s.create(sab("a", Some("k"))).unwrap(), s.create(sab("b", Some("k"))).unwrap());
        // 99 doesn't exist: ignored.
        let both = Access { role: Role::InstanceAdmin, instances: [a, b, 99].into() };
        let bob = s.create_user("bob", "h", &both).unwrap();
        s.save_sso_login("sub", "eve", "Eve", None).unwrap();
        let eve = s.find_sso_user("sub").unwrap().unwrap().id;
        s.set_access(Account::Sso(eve), &both, false).unwrap();
        let seen = || {
            (
                s.find_user("bob").unwrap().unwrap().0.access.instances,
                s.find_sso_user("sub").unwrap().unwrap().access.instances,
            )
        };
        assert_eq!(seen(), ([a, b].into(), [a, b].into()));

        // SQLite hands back the ID of the last deleted instance: the new one must belong to nobody.
        s.delete(b).unwrap();
        assert_eq!(s.create(sab("c", Some("k"))).unwrap(), b);
        assert_eq!(seen(), ([a].into(), [a].into()));

        // Same for an account, local or not.
        s.delete_account(Account::Local(bob), false).unwrap();
        assert_eq!(s.create_user("carl", "h", &Access::default()).unwrap(), bob);
        assert!(s.find_user("carl").unwrap().unwrap().0.access.instances.is_empty());
        s.delete_account(Account::Sso(eve), false).unwrap();
        s.save_sso_login("sub", "eve", "Eve", None).unwrap();
        assert_eq!(s.find_sso_user("sub").unwrap().unwrap().access, Access::default());
    }

    #[test]
    fn a_local_admin_always_remains() {
        let s = Store::in_memory(&[1; 32]).unwrap();
        s.create_first_user("dave", "h").unwrap();
        let dave = Account::Local(s.list_users().unwrap()[0].id);
        s.create_user("bob", "h", &Access::default()).unwrap();
        s.save_sso_login("sub", "eve", "Eve", Some("Admins")).unwrap();
        s.set_access(Account::Sso(s.find_sso_user("sub").unwrap().unwrap().id), &Access::admin(), false).unwrap();
        assert!(s.set_access(dave, &Access::default(), false).is_err(), "an OpenID Connect admin is not enough");
        assert!(s.delete_account(dave, false).is_err());
        assert_eq!(s.find_user("dave").unwrap().unwrap().0.access, Access::admin(), "nothing changed");
        // The environment account, however, is enough.
        s.set_access(dave, &Access::default(), true).unwrap();
        s.set_access(dave, &Access::admin(), false).unwrap();
        s.delete_account(dave, true).unwrap();
    }

    #[test]
    fn settings_are_encrypted() {
        let s = Store::in_memory(&[7; 32]).unwrap();
        s.set_setting("oidc", "ancien").unwrap();
        s.set_setting("oidc", "TOPSECRET").unwrap();
        assert_eq!(s.setting("oidc").unwrap().as_deref(), Some("TOPSECRET"));
        let raw: Vec<u8> =
            s.conn.lock().unwrap().query_row("SELECT value_enc FROM settings", [], |r| r.get(0)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("TOPSECRET"));
        s.delete_setting("oidc").unwrap();
        assert!(s.setting("oidc").unwrap().is_none());
    }
}
