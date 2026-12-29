//! Per-root state: file tree, clock, asserted states, subscriptions.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Mutex, RwLock};
use tokio::sync::{broadcast, mpsc};

use super::clock::Clock;
use super::tree::{FileKind, Tree};

/// Information published on every tick — used by subscriptions.
#[derive(Debug, Clone)]
pub struct TickEvent {
    pub tick: u64,
    pub changed: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SubscriptionSpec {
    pub name: String,
    pub query: watchwoman_protocol::Value,
}

/// Installed trigger: fork+exec command on each tick where the query
/// matches any changed file.
#[derive(Debug, Clone)]
pub struct Trigger {
    pub name: String,
    pub command: Vec<String>,
    pub expression: watchwoman_protocol::Value,
    pub append_files: bool,
    pub stdin: Option<TriggerStdin>,
    pub max_files_stdin: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
pub enum TriggerStdin {
    /// Filenames, one per line, newline-terminated.
    NamePerLine,
    /// A JSON array of `{"name": "..."}` objects.
    JsonName,
}

#[derive(Clone)]
pub struct WatchIgnores {
    pub dirs: Vec<String>,
    pub vcs: Vec<String>,
}

impl Default for WatchIgnores {
    fn default() -> Self {
        Self {
            dirs: Vec::new(),
            vcs: [".git", ".hg", ".svn"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }
}

impl Trigger {
    /// Build the watchman-style query spec this trigger should run on
    /// every tick. `since_clock` fences the query so the trigger only
    /// fires for newly changed files.
    pub fn query_spec(
        &self,
        since_clock: &str,
    ) -> Result<watchwoman_protocol::Value, crate::commands::CommandError> {
        use watchwoman_protocol::Value;
        let mut spec = indexmap::IndexMap::new();
        spec.insert("expression".into(), self.expression.clone());
        spec.insert(
            "fields".into(),
            Value::Array(vec![Value::String("name".into())]),
        );
        spec.insert("since".into(), Value::String(since_clock.to_owned()));
        Ok(Value::Object(spec))
    }
}

pub struct Root {
    pub path: PathBuf,
    pub root_number: u64,
    pub clock: Clock,
    pub tree: RwLock<Tree>,
    pub asserted_states: RwLock<HashSet<String>>,
    pub tick_tx: broadcast::Sender<TickEvent>,
    /// Channel the watcher thread uses to push raw notify events. Dropped
    /// (and thus closed) when the root is removed, which tears the
    /// watcher down automatically.
    pub watcher_cmd_tx: mpsc::UnboundedSender<WatcherCommand>,
    /// Directory the daemon persists per-root state into (triggers).
    /// `None` means "no durability" (tests, ephemeral daemons).
    state_dir: Option<PathBuf>,
    pub ignores: WatchIgnores,
    jj_events: AtomicBool,
    pub mode_transition: RwLock<()>,
    oldest_available_tick: AtomicU64,
    /// When each tombstone sweep ran and the tick it saw, oldest first.
    /// Dates a deletion to the nearest sweep without a timestamp on
    /// every entry in the tree.
    sweeps: Mutex<VecDeque<(Instant, u64)>>,
    root_number_pool: Arc<AtomicU64>,
    subscriptions: RwLock<HashMap<String, SubscriptionSpec>>,
    triggers: RwLock<HashMap<String, Trigger>>,
    cursors: RwLock<HashMap<String, u64>>,
    /// Unix timestamp the root was registered, for uptime and
    /// "has this watch ever been used" signals.
    registered_at: u64,
    /// Unix timestamp of the last command that touched this root.
    /// Advanced on every `DaemonState::root()` lookup; drives the
    /// stale-watch GC.
    last_used: AtomicU64,
    /// Consecutive GC ticks that saw the root missing from disk.
    /// Two in a row earns a reap; any successful stat resets to zero.
    missing_ticks: AtomicU32,
}

pub enum WatcherCommand {
    Shutdown,
}

const JJ_EVENT_INDEX_MAX_ENTRIES: usize = 65_536;
const JJ_EVENT_INDEX_MAX_ARENA_BYTES: usize = 64 * 1024 * 1024;

impl Root {
    pub fn new(
        path: PathBuf,
        root_number: u64,
        root_number_pool: Arc<AtomicU64>,
        watcher_cmd_tx: mpsc::UnboundedSender<WatcherCommand>,
        state_dir: Option<PathBuf>,
        ignores: WatchIgnores,
        jj_events: bool,
    ) -> Self {
        let (tx, _rx) = broadcast::channel(256);
        let now = unix_now();
        Self {
            path,
            root_number,
            clock: Clock::new(root_number),
            tree: RwLock::new(Tree::new()),
            asserted_states: RwLock::new(HashSet::new()),
            tick_tx: tx,
            watcher_cmd_tx,
            state_dir,
            ignores,
            jj_events: AtomicBool::new(jj_events),
            mode_transition: RwLock::new(()),
            oldest_available_tick: AtomicU64::new(0),
            sweeps: Mutex::new(VecDeque::new()),
            root_number_pool,
            subscriptions: RwLock::new(HashMap::new()),
            triggers: RwLock::new(HashMap::new()),
            cursors: RwLock::new(HashMap::new()),
            registered_at: now,
            last_used: AtomicU64::new(now),
            missing_ticks: AtomicU32::new(0),
        }
    }

    /// Mark this root as just-used.  Called from the hot path on every
    /// command that resolves a root, so the GC can tell idle watches
    /// from active ones without bookkeeping at every call site.
    pub fn touch(&self) {
        self.last_used.store(unix_now(), Ordering::Relaxed);
    }

    pub fn registered_at(&self) -> u64 {
        self.registered_at
    }

    pub fn last_used(&self) -> u64 {
        self.last_used.load(Ordering::Relaxed)
    }

    /// Seconds since the last command touched this root (>=0).
    pub fn idle_seconds(&self) -> u64 {
        unix_now().saturating_sub(self.last_used())
    }

    /// Record a GC tick that saw the root missing from disk.  Returns
    /// the new consecutive-miss count.
    pub fn mark_missing(&self) -> u32 {
        self.missing_ticks.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// Clear the consecutive-miss counter: the root is back.
    pub fn mark_present(&self) {
        self.missing_ticks.store(0, Ordering::Release);
    }

    pub fn missing_ticks(&self) -> u32 {
        self.missing_ticks.load(Ordering::Acquire)
    }

    pub fn subscription_count(&self) -> usize {
        self.subscriptions.read().len()
    }

    pub fn trigger_count(&self) -> usize {
        self.triggers.read().len()
    }

    pub fn is_jj_events(&self) -> bool {
        self.jj_events.load(Ordering::Acquire)
    }

    pub fn promote_to_full(&self) {
        let _transition = self.mode_transition.write();
        if !self.is_jj_events() {
            return;
        }
        let mut tree = self.tree.write();
        let entries = super::watcher::initial_scan(&self.path, &self.ignores);
        let tick = self.clock.bump();
        let mut fresh = Tree::with_capacity(entries.len());
        for (rel, metadata, symlink_target) in entries {
            fresh.upsert(
                &rel,
                &metadata,
                symlink_target.as_deref(),
                tick,
                false,
                tick,
            );
        }
        *tree = fresh;
        // Deletions recorded by the event index are gone with it, so a
        // clock from before the crawl can only be answered afresh.
        self.oldest_available_tick.store(tick, Ordering::Release);
        self.jj_events.store(false, Ordering::Release);
    }

    /// Drop the tombstones that a sweep at least `min_age` before `now`
    /// already saw, and return how many went.
    ///
    /// Clients hold clocks the daemon has no record of, so nothing says
    /// whether a deletion has been read by everyone.  Clocks older than
    /// a dropped one are answered as a fresh instance instead.
    pub fn prune_tombstones(&self, now: Instant, min_age: Duration) -> usize {
        // The event index is bounded by its own caps, and a fresh
        // instance would force jj into a full scan.
        if self.is_jj_events() {
            return 0;
        }
        let mut tree = self.tree.write();
        let mut sweeps = self.sweeps.lock();
        let tick = self.clock.current_tick();
        if sweeps.back().is_none_or(|&(_, seen)| seen < tick) {
            sweeps.push_back((now, tick));
        }
        let mut watermark = 0;
        while let Some(&(at, seen)) = sweeps.front()
            && now.saturating_duration_since(at) >= min_age
        {
            watermark = seen;
            sweeps.pop_front();
        }
        let (removed, newest) = tree.prune_tombstones_before(watermark);
        // Raised to the newest deletion dropped and no further: the clock
        // also advances without a change, and a subscription or trigger
        // that has missed nothing can be behind it.  Under the tree lock,
        // so no query sees one without the other.
        self.oldest_available_tick
            .fetch_max(newest, Ordering::AcqRel);
        removed
    }

    pub fn oldest_available_tick(&self) -> u64 {
        self.oldest_available_tick.load(Ordering::Acquire)
    }

    pub fn invalidate_jj_events(&self) -> bool {
        let mut tree = self.tree.write();
        if !self.is_jj_events() {
            return false;
        }
        let tick = self.clock.bump();
        *tree = Tree::new();
        self.oldest_available_tick.store(tick, Ordering::Release);
        drop(tree);
        let _ = self.tick_tx.send(TickEvent {
            tick,
            changed: Vec::new(),
        });
        true
    }

    /// Return the tick a named cursor points at, or 0 if it's new.
    /// Watchman's `n:cursor` clocks are "file-scoped tick memories": a
    /// query with `since: "n:foo"` filters to files observed after the
    /// cursor's last tick, and the query's completion advances the
    /// cursor.
    pub fn cursor_tick(&self, name: &str) -> u64 {
        self.cursors.read().get(name).copied().unwrap_or(0)
    }

    pub fn set_cursor(&self, name: &str, tick: u64) {
        self.cursors.write().insert(name.to_owned(), tick);
    }

    pub fn cursors(&self) -> Vec<(String, u64)> {
        self.cursors
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect()
    }

    pub fn install_trigger(&self, t: Trigger) {
        self.triggers.write().insert(t.name.clone(), t);
        self.persist_triggers();
    }

    pub fn remove_trigger(&self, name: &str) -> bool {
        let removed = self.triggers.write().remove(name).is_some();
        if removed {
            self.persist_triggers();
        }
        removed
    }

    pub fn list_triggers(&self) -> Vec<Trigger> {
        self.triggers.read().values().cloned().collect()
    }

    pub fn has_trigger(&self, name: &str) -> bool {
        self.triggers.read().contains_key(name)
    }

    /// Serialise the installed triggers to
    /// `<state_dir>/roots/<root-slug>/triggers.json`.  Errors are
    /// logged and ignored — durability is an optimisation, not a
    /// correctness requirement.
    fn persist_triggers(&self) {
        let Some(dir) = self.trigger_persist_dir() else {
            return;
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!(?e, path = ?dir, "can't create trigger state dir");
            return;
        }
        let items: Vec<_> = self
            .triggers
            .read()
            .values()
            .map(persisted::PersistedTrigger::from_trigger)
            .collect();
        let path = dir.join("triggers.json");
        let tmp = dir.join("triggers.json.tmp");
        let bytes = match serde_json::to_vec_pretty(&items) {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(?e, "can't serialise triggers");
                return;
            }
        };
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    /// Load persisted triggers from disk on root register.
    pub fn load_persisted_triggers(&self) {
        let Some(dir) = self.trigger_persist_dir() else {
            return;
        };
        let path = dir.join("triggers.json");
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let items: Vec<persisted::PersistedTrigger> = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(?e, path = ?path, "ignoring malformed triggers.json");
                return;
            }
        };
        let mut triggers = self.triggers.write();
        for pt in items {
            let t = pt.into_trigger();
            triggers.insert(t.name.clone(), t);
        }
    }

    fn trigger_persist_dir(&self) -> Option<PathBuf> {
        let state = self.state_dir.as_ref()?;
        let slug = path_slug(&self.path);
        Some(state.join("roots").join(slug))
    }

    /// Apply a batch of path changes to the tree and bump the clock once.
    /// Returns the tick that covers this batch.
    pub fn apply_changes(&self, changes: Vec<PathChange>) -> u64 {
        let mut tree = self.tree.write();
        let tick = self.clock.bump();
        if self.is_jj_events()
            && (tree.len() >= JJ_EVENT_INDEX_MAX_ENTRIES
                || tree.arena_bytes() >= JJ_EVENT_INDEX_MAX_ARENA_BYTES)
        {
            *tree = Tree::new();
            self.oldest_available_tick.store(tick, Ordering::Release);
        }
        let mut changed_paths = Vec::with_capacity(changes.len());
        let mut moved = HashSet::new();
        for change in changes {
            match change {
                PathChange::Upsert {
                    rel,
                    metadata,
                    symlink_target,
                } => {
                    // Capture (fresh, cclock) before mutating: the
                    // tree.upsert call below borrows `tree` mutably,
                    // so we can't hold a `tree.get(&rel)` reference
                    // across it.  Both values are Copy so the borrow
                    // ends with the match.
                    let (fresh, cclock) = match tree.get(&rel) {
                        None => (true, tick),
                        Some(e) => {
                            // Every event reads the disk as it is now, so
                            // another can show the replacement before the
                            // rename does.
                            if e.kind == FileKind::Dir && !metadata.is_dir() {
                                moved.insert(rel.clone());
                            }
                            (false, e.cclock)
                        }
                    };
                    tree.upsert(
                        &rel,
                        &metadata,
                        symlink_target.as_deref(),
                        tick,
                        fresh,
                        cclock,
                    );
                    changed_paths.push(rel);
                }
                PathChange::Remove { rel } => {
                    if self.is_jj_events() {
                        tree.record_gone(&rel, tick);
                    } else {
                        tree.mark_gone(&rel, tick);
                    }
                    changed_paths.push(rel);
                }
                PathChange::Signal { rel } => {
                    tree.record_signal(&rel, tick);
                    changed_paths.push(rel);
                }
                PathChange::Moved { rel } => {
                    if tree.get(&rel).is_some_and(|e| e.kind == FileKind::Dir) {
                        moved.insert(rel);
                    }
                }
            }
        }
        if !moved.is_empty() {
            changed_paths.extend(tree.mark_contents_gone(&moved, tick));
        }
        drop(tree);
        let _ = self.tick_tx.send(TickEvent {
            tick,
            changed: changed_paths,
        });
        tick
    }

    /// Seed the tree from an initial full scan.  Same bookkeeping as
    /// [`Self::apply_changes`] but marks entries as non-new so the
    /// first subscription payload doesn't spam the client with
    /// "fresh" files.
    ///
    /// The fresh tree is replaced atomically: we build it pre-sized
    /// to `entries.len()` so the arena allocates one large chunk
    /// instead of growing geometrically through 22 reallocations on
    /// a 5 M-file scan.
    pub fn seed(&self, entries: Vec<(PathBuf, std::fs::Metadata, Option<String>)>) -> u64 {
        let mut tree = self.tree.write();
        let tick = self.clock.bump();
        let mut fresh = Tree::with_capacity(entries.len());
        for (rel, metadata, symlink_target) in entries {
            fresh.upsert(
                &rel,
                &metadata,
                symlink_target.as_deref(),
                tick,
                false,
                tick,
            );
        }
        *tree = fresh;
        tick
    }

    pub fn clock_string(&self) -> String {
        self.clock.current_string()
    }

    pub fn add_subscription(&self, spec: SubscriptionSpec) {
        self.subscriptions.write().insert(spec.name.clone(), spec);
    }

    pub fn remove_subscription(&self, name: &str) -> bool {
        self.subscriptions.write().remove(name).is_some()
    }

    pub fn subscriptions(&self) -> Vec<SubscriptionSpec> {
        self.subscriptions.read().values().cloned().collect()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = self.watcher_cmd_tx.send(WatcherCommand::Shutdown);
        // Return the root number so later watches can reuse it. Not
        // load-bearing; keeps `clock.root_number` stable across tests.
        let _ = self
            .root_number_pool
            .fetch_max(self.root_number, Ordering::AcqRel);
    }
}

#[derive(Debug)]
pub enum PathChange {
    Upsert {
        rel: PathBuf,
        metadata: std::fs::Metadata,
        symlink_target: Option<String>,
    },
    Remove {
        rel: PathBuf,
    },
    Signal {
        rel: PathBuf,
    },
    /// Something moved to or from `rel`.  Comes before the change to
    /// `rel` itself; whatever the index holds beneath it is gone unless
    /// the same batch also reports it.
    Moved {
        rel: PathBuf,
    },
}

/// Current unix epoch seconds, clamped to 0 on the (impossible)
/// branch where the system clock is before the epoch.
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Stable directory slug for a root path — ASCII-safe, no slashes.
pub(super) fn path_slug(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

mod persisted {
    use super::{Trigger, TriggerStdin};
    use serde::{Deserialize, Serialize};

    #[derive(Debug, Serialize, Deserialize)]
    pub(super) struct PersistedTrigger {
        pub name: String,
        pub command: Vec<String>,
        pub expression: serde_json::Value,
        #[serde(default)]
        pub append_files: bool,
        pub stdin: Option<String>,
        pub max_files_stdin: Option<usize>,
    }

    impl PersistedTrigger {
        pub fn from_trigger(t: &Trigger) -> Self {
            Self {
                name: t.name.clone(),
                command: t.command.clone(),
                expression: value_to_json(&t.expression),
                append_files: t.append_files,
                stdin: t.stdin.map(|s| match s {
                    TriggerStdin::NamePerLine => "NAME_PER_LINE".into(),
                    TriggerStdin::JsonName => "json".into(),
                }),
                max_files_stdin: t.max_files_stdin,
            }
        }

        pub fn into_trigger(self) -> Trigger {
            Trigger {
                name: self.name,
                command: self.command,
                expression: json_to_value(self.expression),
                append_files: self.append_files,
                stdin: match self.stdin.as_deref() {
                    Some("NAME_PER_LINE") => Some(TriggerStdin::NamePerLine),
                    Some("json") | Some("JSON") => Some(TriggerStdin::JsonName),
                    _ => None,
                },
                max_files_stdin: self.max_files_stdin,
            }
        }
    }

    fn value_to_json(v: &watchwoman_protocol::Value) -> serde_json::Value {
        use serde_json::{Number, Value as J};
        use watchwoman_protocol::Value;
        match v {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Int(i) => J::Number(Number::from(*i)),
            Value::Real(f) => Number::from_f64(*f).map(J::Number).unwrap_or(J::Null),
            Value::String(s) => J::String(s.clone()),
            Value::Bytes(b) => J::String(String::from_utf8_lossy(b).into_owned()),
            Value::Array(a) => J::Array(a.iter().map(value_to_json).collect()),
            Value::Object(o) => {
                let mut m = serde_json::Map::new();
                for (k, val) in o {
                    m.insert(k.clone(), value_to_json(val));
                }
                J::Object(m)
            }
            Value::Template { keys, rows } => {
                let mut out = Vec::with_capacity(rows.len());
                for row in rows {
                    let mut m = serde_json::Map::new();
                    for (k, val) in keys.iter().zip(row.iter()) {
                        m.insert(k.clone(), value_to_json(val));
                    }
                    out.push(J::Object(m));
                }
                J::Array(out)
            }
        }
    }

    fn json_to_value(v: serde_json::Value) -> watchwoman_protocol::Value {
        use indexmap::IndexMap;
        use serde_json::Value as J;
        use watchwoman_protocol::Value;
        match v {
            J::Null => Value::Null,
            J::Bool(b) => Value::Bool(b),
            J::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Int(i)
                } else if let Some(f) = n.as_f64() {
                    Value::Real(f)
                } else {
                    Value::Null
                }
            }
            J::String(s) => Value::String(s),
            J::Array(a) => Value::Array(a.into_iter().map(json_to_value).collect()),
            J::Object(o) => {
                let mut m = IndexMap::with_capacity(o.len());
                for (k, val) in o {
                    m.insert(k, json_to_value(val));
                }
                Value::Object(m)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use watchwoman_tests::Scratch;

    use super::*;

    #[test]
    fn deletions_are_dropped_by_age() {
        const HOUR: Duration = Duration::from_secs(60 * 60);
        let scratch = Scratch::new().unwrap();
        let (cmd_tx, _cmd_rx) = mpsc::unbounded_channel();
        let root = Root::new(
            scratch.path().to_path_buf(),
            1,
            Arc::new(AtomicU64::new(1)),
            cmd_tx,
            None,
            WatchIgnores::default(),
            false,
        );
        let delete = |name: &str| {
            let metadata = std::fs::metadata(scratch.path()).unwrap();
            root.apply_changes(vec![PathChange::Upsert {
                rel: name.into(),
                metadata,
                symlink_target: None,
            }]);
            root.apply_changes(vec![PathChange::Remove { rel: name.into() }])
        };
        let start = Instant::now();

        let first = delete("first");
        // `clock` moves on without a change, and no client hears of it.
        root.clock.bump();
        assert_eq!(root.prune_tombstones(start, 12 * HOUR), 0);
        delete("second");
        assert_eq!(root.prune_tombstones(start + 6 * HOUR, 12 * HOUR), 0);
        assert_eq!(root.oldest_available_tick(), 0);

        assert_eq!(root.prune_tombstones(start + 12 * HOUR, 12 * HOUR), 1);
        assert!(!root.tree.read().contains(Path::new("first")));
        assert!(root.tree.read().contains(Path::new("second")));
        assert_eq!(root.oldest_available_tick(), first);

        // A sweep that drops nothing leaves every clock answerable.
        assert_eq!(root.prune_tombstones(start + 13 * HOUR, 12 * HOUR), 0);
        assert_eq!(root.oldest_available_tick(), first);
    }
}
