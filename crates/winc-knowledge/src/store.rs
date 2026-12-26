//! SQLite owns the records. Markdown files are editable mirrors, never the only copy.
//! A write transaction serializes changes across Winc windows and processes.
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    error::Error,
    fmt, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tempfile::{NamedTempFile, tempdir_in};

use crate::{Draft, Id, State};

type DbResult<T> = Result<T, Box<dyn Error>>;

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    cache: Arc<Mutex<Option<Arc<State>>>>,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records(
    kind TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    payload BLOB NOT NULL,
    PRIMARY KEY(kind,ordinal)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS mirrors(
    article INTEGER PRIMARY KEY,
    original TEXT,
    body TEXT NOT NULL
);
PRAGMA user_version=1;";

fn init(db: &Connection) -> DbResult<()> {
    let version: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 1 {
        return Err("知识库版本过高，请升级 Winc".into());
    }
    if version == 0 {
        db.execute_batch(SCHEMA)?;
        db.execute(
            "INSERT OR IGNORE INTO records VALUES('state',0,?1)",
            [serde_json::to_vec(&State::default())?],
        )?;
    }
    Ok(())
}

fn read_rows<T: DeserializeOwned>(db: &Connection, kind: &str) -> DbResult<Vec<T>> {
    let mut stmt = db.prepare("SELECT payload FROM records WHERE kind=?1 ORDER BY ordinal")?;
    let mut rows = stmt.query([kind])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(serde_json::from_slice(row.get_ref(0)?.as_blob()?)?);
    }
    Ok(result)
}

fn metadata(db: &Connection) -> DbResult<State> {
    read_rows(db, "state")?
        .pop()
        .ok_or_else(|| "知识库状态缺失".into())
}

fn read(db: &Connection) -> DbResult<State> {
    read_records(db, metadata(db)?)
}

fn read_records(db: &Connection, mut state: State) -> DbResult<State> {
    if let Some(checkpoints) = read_rows(db, "checkpoints")?.pop() {
        state.checkpoints = checkpoints;
    }
    state.projects = read_rows(db, "project")?;
    state.articles = read_rows(db, "article")?;
    state.activities = read_rows(db, "activity")?;
    state.history = read_rows(db, "version")?;
    state.candidates = read_rows(db, "candidate")?;
    Ok(state)
}

// Rows with unchanged bodies never dirty a database page.
fn write_rows<T: Serialize + PartialEq>(
    db: &Connection,
    kind: &str,
    rows: &[T],
    previous: Option<&[T]>,
) -> DbResult<()> {
    let mut cmd = db.prepare(
        "INSERT INTO records(kind,ordinal,payload) VALUES(?1,?2,?3)
        ON CONFLICT(kind,ordinal) DO UPDATE SET payload=excluded.payload
        WHERE records.payload != excluded.payload",
    )?;
    for (i, row) in rows.iter().enumerate() {
        if previous.is_some_and(|old| old.get(i) == Some(row)) {
            continue;
        }
        cmd.execute(params![kind, i, serde_json::to_vec(row)?])?;
    }
    if previous.is_none_or(|old| old.len() > rows.len()) {
        db.execute(
            "DELETE FROM records WHERE kind=?1 AND ordinal>=?2",
            params![kind, rows.len()],
        )?;
    }
    Ok(())
}

fn write(db: &Connection, state: &State, previous: Option<&State>) -> DbResult<()> {
    // Imported workspaces can carry tens of thousands of per-stage checkpoints.
    // Isolate them from the frequently read revision and quick-note draft row.
    // Older snapshots stored checkpoints inline. Even unchanged rows need to
    // be moved out before replacing that legacy metadata record.
    let old_checkpoints = if previous.is_some()
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='checkpoints' AND ordinal=0)",
            [],
            |r| r.get::<_, bool>(0),
        )? {
        previous.map(|s| std::slice::from_ref(&s.checkpoints))
    } else {
        None
    };
    write_rows(
        db,
        "checkpoints",
        std::slice::from_ref(&state.checkpoints),
        old_checkpoints,
    )?;
    write_rows(
        db,
        "project",
        &state.projects,
        previous.map(|s| s.projects.as_slice()),
    )?;
    write_rows(
        db,
        "article",
        &state.articles,
        previous.map(|s| s.articles.as_slice()),
    )?;
    write_rows(
        db,
        "activity",
        &state.activities,
        previous.map(|s| s.activities.as_slice()),
    )?;
    write_rows(
        db,
        "version",
        &state.history,
        previous.map(|s| s.history.as_slice()),
    )?;
    write_rows(
        db,
        "candidate",
        &state.candidates,
        previous.map(|s| s.candidates.as_slice()),
    )?;
    let meta = State {
        revision: state.revision,
        sequence: state.sequence,
        bindings: state.bindings.clone(),
        drafts: state.drafts.clone(),
        settings: state.settings.clone(),
        smart_config: state.smart_config.clone(),
        smart_history: state.smart_history.clone(),
        projects: Vec::new(),
        articles: Vec::new(),
        activities: Vec::new(),
        history: Vec::new(),
        candidates: Vec::new(),
        checkpoints: BTreeMap::new(),
    };
    write_rows(db, "state", &[meta], None)
}

fn mirror(path: &Path) -> DbResult<Option<String>> {
    if path.is_symlink() {
        return Err("文章镜像不能是符号链接".into());
    }
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn replace(path: &Path, text: &str) -> DbResult<()> {
    let mut new = NamedTempFile::new_in(path.parent().ok_or("文件无父目录")?)?;
    new.write_all(text.as_bytes())?;
    new.as_file().sync_all()?;
    new.persist(path)?;
    Ok(())
}

impl Store {
    pub fn open(root: PathBuf) -> Result<Self, String> {
        let store = Self {
            root,
            cache: Default::default(),
        };
        store.initialize().map_err(|e| e.to_string())?;
        Ok(store)
    }

    fn initialize(&self) -> DbResult<()> {
        fs::create_dir_all(&self.root)?;
        for name in ["articles", "attachments", "backups"] {
            let path = self.root.join(name);
            if path.is_symlink() {
                return Err("知识库目录不能是符号链接".into());
            }
            fs::create_dir_all(path)?;
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        init(&tx)?;
        self.flush(&tx)?;
        for article in read_rows::<crate::Article>(&tx, "article")? {
            let path = self.article_path(article.id);
            if !path.try_exists()? && !path.is_symlink() {
                replace(&path, &article.body)?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn article_path(&self, id: Id) -> PathBuf {
        self.root.join("articles").join(format!("{id}.md"))
    }

    fn connect(&self) -> DbResult<Connection> {
        let db = Connection::open(self.root.join("knowledge.sqlite3"))?;
        db.busy_timeout(Duration::from_secs(5))?;
        Ok(db)
    }

    fn remember(&self, state: Arc<State>) {
        if let Ok(mut guard) = self.cache.lock() {
            *guard = Some(state);
        }
    }

    // The check and the read are in the same SQLite transaction. A different process
    // can invalidate a snapshot by committing any change, including backup restoration.
    fn current(&self, db: &Connection) -> DbResult<Arc<State>> {
        let meta = metadata(db)?;
        if let Ok(guard) = self.cache.lock()
            && let Some(cached) = guard.as_ref()
            && cached.revision == meta.revision
        {
            return Ok(Arc::clone(cached));
        }
        let state = Arc::new(read_records(db, meta)?);
        self.remember(Arc::clone(&state));
        Ok(state)
    }

    fn snapshot(&self) -> DbResult<State> {
        let mut db = self.connect()?;
        let tx = db.transaction()?;
        let state = self.current(&tx)?;
        tx.commit()?;
        Ok((*state).clone())
    }

    pub fn load(&self) -> Result<State, String> {
        self.snapshot().map_err(|e| e.to_string())
    }

    /// Compare across windows without decoding the entire knowledge history.
    pub fn revision(&self) -> Result<u64, String> {
        self.connect()
            .and_then(|db| metadata(&db))
            .map(|state| state.revision)
            .map_err(|e| e.to_string())
    }

    /// Draft input is frequent. Update just the metadata row under the same lock as update().
    pub fn save_draft(&self, key: &str, draft: Option<Draft>) -> Result<(), String> {
        let run = || -> DbResult<()> {
            let mut db = self.connect()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut state = metadata(&tx)?;
            if state.drafts.get(key) == draft.as_ref() {
                return Ok(());
            }
            if let Some(value) = draft {
                state.drafts.insert(key.to_string(), value);
            } else {
                state.drafts.remove(key);
            }
            let before = state.revision;
            state.revision = state.revision.checked_add(1).ok_or("版本号超出范围")?;
            write_rows(&tx, "state", std::slice::from_ref(&state), None)?;
            tx.commit()?;
            if let Ok(mut guard) = self.cache.lock()
                && let Some(cached) = guard.as_mut().and_then(Arc::get_mut)
                && cached.revision == before
            {
                cached.drafts = state.drafts;
                cached.revision = state.revision;
            }
            Ok(())
        };
        run().map_err(|e| e.to_string())
    }

    pub fn update<T>(&self, f: impl FnOnce(&mut State) -> Result<T, String>) -> Result<T, String> {
        self.change(f).map_err(|e| e.to_string())
    }

    fn change<T>(&self, f: impl FnOnce(&mut State) -> Result<T, String>) -> DbResult<T> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.flush(&tx)?;
        let original = self.current(&tx)?;
        let mut state = (*original).clone();
        let result = f(&mut state)?;
        state.revision = original.revision.checked_add(1).ok_or("版本号超出范围")?;
        let mut dirty = false;
        for a in &state.articles {
            let old = original.article(a.id).map(|a| &a.body);
            if old == Some(&a.body) {
                continue;
            }
            let actual = mirror(&self.article_path(a.id))?;
            if actual.as_ref() == Some(&a.body) {
                tx.execute("DELETE FROM mirrors WHERE article=?1", [a.id])?;
                continue;
            }
            if actual.is_some() && actual.as_ref() != old {
                return Err(format!("{} 的 Markdown 原文已改变，先导入手工编辑", a.title).into());
            }
            tx.execute(
                "INSERT INTO mirrors(article,original,body) VALUES(?1,?2,?3)
                ON CONFLICT(article) DO UPDATE SET original=excluded.original,body=excluded.body",
                params![a.id, actual, a.body],
            )?;
            dirty = true;
        }
        write(&tx, &state, Some(&original))?;
        tx.commit()?;
        self.remember(Arc::new(state));
        // A crash between commit and flush leaves durable pending rows. A retry never
        // reports an uncommitted business action to the user or overwrites newer edits.
        if dirty {
            let _ = self.sync_mirrors();
        }
        Ok(result)
    }

    fn flush(&self, db: &Connection) -> DbResult<()> {
        let mut stmt = db.prepare("SELECT article,original,body FROM mirrors")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Id>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (id, original, body) = row?;
            let path = self.article_path(id);
            let actual = mirror(&path)?;
            if actual != original && actual.as_ref() != Some(&body) && actual.is_some() {
                // A human edit appeared while Winc was closed. Keep both versions.
                continue;
            }
            if actual.as_ref() != Some(&body) {
                replace(&path, &body)?;
            }
            db.execute("DELETE FROM mirrors WHERE article=?1", [id])?;
        }
        Ok(())
    }

    pub fn sync_mirrors(&self) -> Result<(), String> {
        let run = || -> DbResult<()> {
            let mut db = self.connect()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            self.flush(&tx)?;
            tx.commit()?;
            Ok(())
        };
        run().map_err(|e| e.to_string())
    }

    pub fn import_article(&self, id: Id, expected: u64) -> Result<(), String> {
        self.update(|state| {
            let mut article = state.article(id).ok_or("文章不存在")?.clone();
            if article.version != expected {
                return Err("文章版本已变化，请先检查差异".into());
            }
            let body = mirror(&self.article_path(id))
                .map_err(|e| e.to_string())?
                .ok_or("文章镜像不存在")?;
            if article.body != body {
                article.body = body;
                article.verified = false;
                state.save_article(article, expected)?;
            }
            Ok(())
        })
    }

    /// The backup is a stand-alone SQLite file containing records, Markdown and attachments.
    /// The original is never replaced by an unchecked backup.
    pub fn backup(&self) -> Result<PathBuf, String> {
        let run = || -> DbResult<PathBuf> {
            let mut db = self.connect()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            self.flush(&tx)?;
            let path = self.backup_from(&tx)?;
            tx.commit()?;
            Ok(path)
        };
        run().map_err(|e| e.to_string())
    }

    fn backup_from(&self, source: &Connection) -> DbResult<PathBuf> {
        let backups = self.root.join("backups");
        let file = NamedTempFile::new_in(&backups)?;
        let state = read(source)?;
        let path = backups.join(format!(
            "knowledge-{}-{}-{}.sqlite3",
            chrono::Utc::now().timestamp(),
            state.revision,
            file.path()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        ));
        let mut db = Connection::open(file.path())?;
        let tx = db.transaction()?;
        init(&tx)?;
        write(&tx, &state, None)?;
        tx.execute(
            "CREATE TABLE files(path TEXT PRIMARY KEY,body BLOB NOT NULL)",
            [],
        )?;
        for name in ["articles", "attachments"] {
            backup_tree(&tx, &self.root, Path::new(name))?;
        }
        tx.commit()?;
        if read(&db)? != state {
            return Err("备份内容验证失败".into());
        }
        verify(&db)?;
        drop(db);
        file.persist_noclobber(&path)?;
        Ok(path)
    }

    pub fn restore(&self, path: &Path) -> Result<(), String> {
        self.restore_checked(path).map_err(|e| e.to_string())
    }

    fn restore_checked(&self, path: &Path) -> DbResult<()> {
        let backup = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        verify(&backup)?;
        let mut restored = read(&backup)?;
        // A backup may come from another machine or network. Never grant a
        // provider access (or resume a previous worker) merely by restoring it.
        restored.smart_config.enabled = false;
        restored.smart_config.scheduled = false;
        let staging = tempdir_in(&self.root)?;
        let dirs = ["articles", "attachments"];
        for name in dirs {
            fs::create_dir(staging.path().join(name))?;
        }
        let mut stmt = backup.prepare("SELECT path,body FROM files")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let relative = row.get::<_, String>(0)?;
            let path = Path::new(&relative);
            if !(path.starts_with("articles") || path.starts_with("attachments"))
                || !path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                || relative.contains(':')
            {
                return Err("备份包含无效文件路径".into());
            }
            let dest = staging.path().join(path);
            fs::create_dir_all(dest.parent().ok_or("文件路径无效")?)?;
            let mut file = fs::File::create_new(dest)?;
            file.write_all(row.get_ref(1)?.as_blob()?)?;
        }
        for article in &restored.articles {
            let path = staging
                .path()
                .join("articles")
                .join(format!("{}.md", article.id));
            if !path.try_exists()? {
                replace(&path, &article.body)?;
            }
        }
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous = read(&tx)?;
        restored.revision = previous.revision.checked_add(1).ok_or("版本号超出范围")?;
        restored.sequence = restored.sequence.max(previous.sequence);
        self.backup_from(&tx)?;
        tx.execute("DELETE FROM mirrors", [])?;
        write(&tx, &restored, None)?;
        let mut moved = Vec::new();
        let run = || -> DbResult<()> {
            for name in dirs {
                let live = self.root.join(name);
                let old = staging.path().join(format!("old-{name}"));
                let new = staging.path().join(name);
                fs::rename(&live, &old)?;
                moved.push((live.clone(), old, new.clone()));
                fs::rename(&new, &live)?;
            }
            tx.commit()?;
            Ok(())
        };
        if let Err(error) = run() {
            for (live, old, new) in moved.into_iter().rev() {
                if live.exists() {
                    fs::rename(&live, new)?;
                }
                fs::rename(old, live)?;
            }
            return Err(error);
        }
        Ok(())
    }
}

fn backup_tree(db: &Connection, root: &Path, relative: &Path) -> DbResult<()> {
    let path = root.join(relative);
    if path.is_symlink() {
        return Err("备份遇到符号链接，已取消".into());
    }
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            backup_tree(db, root, &relative.join(entry?.file_name()))?;
        }
    } else if path.is_file() {
        let key = relative
            .to_str()
            .ok_or("附件文件名无法编码")?
            .replace('\\', "/");
        db.execute(
            "INSERT INTO files VALUES(?1,?2)",
            params![key, fs::read(path)?],
        )?;
    }
    Ok(())
}

fn verify(db: &Connection) -> DbResult<()> {
    let version: u32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let check: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if version != 1 || check != "ok" {
        return Err("备份版本或完整性验证失败".into());
    }
    Ok(())
}
