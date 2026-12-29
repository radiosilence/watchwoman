//! notify-backed filesystem watcher.  One watcher per root; coalesces
//! events into tick batches before the tree sees them.
//!
//! We intentionally do not stream every event individually — that's
//! watchman's most common source of "too many inotify watches" and
//! "recrawl" noise.  Batching at 5 ms matches watchman's default
//! settle period well enough for CLI tools.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::event::{AccessKind, AccessMode, ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use super::jj_scope::JjScope;
use super::root::{PathChange, Root, WatchIgnores, WatcherCommand};

const SETTLE: Duration = Duration::from_millis(5);
const MAX_BATCH: usize = 1024;

/// A live kernel-side watch and the events it has delivered so far.
///
/// Dropping it is what unregisters the watch.
pub struct Registration {
    watcher: RecommendedWatcher,
    events: mpsc::UnboundedReceiver<notify::Result<Event>>,
}

/// Register the kernel-side watch for `path`.
///
/// Blocks until the inotify / fsevents registration is in place, which
/// on Linux means walking the whole tree, so call it from a thread that
/// may block.  Anything that touches the tree once this returns produces
/// an event, buffered until [`spawn`] starts applying them.  Crawling
/// after this and before `spawn` therefore leaves no window in which a
/// write is missed by both.
pub fn register(path: &Path) -> anyhow::Result<Registration> {
    let (event_tx, events) = mpsc::unbounded_channel::<notify::Result<Event>>();
    let mut watcher = RecommendedWatcher::new(
        move |res: notify::Result<Event>| {
            // inotify reports every directory the initial crawl opens;
            // discarded here so they are never buffered.
            if !res.as_ref().is_ok_and(is_read_access) {
                let _ = event_tx.send(res);
            }
        },
        notify::Config::default().with_follow_symlinks(false),
    )
    .inspect_err(|e| tracing::warn!(?e, "failed to create watcher"))
    .map_err(anyhow::Error::msg)?;
    watcher
        .watch(path, RecursiveMode::Recursive)
        .inspect_err(|e| tracing::warn!(?e, "failed to watch root"))
        .map_err(anyhow::Error::msg)?;
    Ok(Registration { watcher, events })
}

/// Opening or reading a file changes nothing; a close after writing is
/// the one access event that marks new contents.
fn is_read_access(event: &Event) -> bool {
    matches!(event.kind, EventKind::Access(kind) if kind != AccessKind::Close(AccessMode::Write))
}

/// Apply `registration`'s events to `root`, buffered ones first, until
/// the root is dropped.
///
/// Takes `&Arc` rather than an owned one on purpose: nothing spawned
/// here may hold a strong reference.  `Root`'s `Drop` is what tells
/// this task to stop, so a strong `Arc` in the event loop would keep
/// the root — and its entire file tree arena — alive for the life of
/// the daemon, waiting for a shutdown that can't be sent until it lets
/// go.  Every root watched would leak its full index.
pub fn spawn(
    root: &Arc<Root>,
    registration: Registration,
    mut cmd_rx: mpsc::UnboundedReceiver<WatcherCommand>,
) {
    let Registration {
        watcher,
        events: mut event_rx,
    } = registration;
    let root_for_events = Arc::downgrade(root);
    tokio::spawn(async move {
        let mut jj_scope = JjScope::default();
        loop {
            tokio::select! {
                biased;
                cmd = cmd_rx.recv() => match cmd {
                    Some(WatcherCommand::Shutdown) | None => break,
                },
                first = event_rx.recv() => {
                    let Some(first) = first else { break };
                    // Unregistered between the event firing and us
                    // waking up — nothing left to apply it to.
                    let Some(root) = root_for_events.upgrade() else { break };
                    let mut events = vec![first];
                    let deadline = tokio::time::Instant::now() + SETTLE;
                    while events.len() < MAX_BATCH {
                        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                        if remaining.is_zero() { break; }
                        match tokio::time::timeout(remaining, event_rx.recv()).await {
                            Ok(Some(next)) => events.push(next),
                            Ok(None) | Err(_) => break,
                        }
                    }
                    let _mode_guard = root.mode_transition.read();
                    let jj_mode = root.is_jj_events();
                    let mut batch = Vec::with_capacity(events.len());
                    for event in events {
                        collect_event(&root, event, &mut batch, &mut jj_scope, jj_mode);
                    }
                    if !batch.is_empty() {
                        root.apply_changes(batch);
                    }
                }
            }
        }
        // This task owns the watcher, so the kernel watch ends with the
        // loop.  Parking a `spawn_blocking` thread on it instead would
        // take a slot per root from the pool commands run on, and leak
        // thread and watch unless told to stop, because a blocking task
        // that has started never observes cancellation.  Unregistering
        // can join notify's own thread, so that step alone runs there.
        tokio::task::spawn_blocking(move || drop(watcher));
    });
}

fn collect_event(
    root: &Root,
    event: notify::Result<Event>,
    out: &mut Vec<PathChange>,
    jj_scope: &mut JjScope,
    jj_mode: bool,
) {
    let event = match event {
        Ok(ev) => ev,
        Err(e) => {
            tracing::debug!(?e, "notify error");
            if root.invalidate_jj_events() {
                jj_scope.clear();
                out.clear();
            }
            return;
        }
    };
    if event.need_rescan() && root.invalidate_jj_events() {
        jj_scope.clear();
        out.clear();
        return;
    }
    // A directory that moves is reported alone, without what it contains.
    // `Both` repeats a source and destination already reported.
    let moved = matches!(
        event.kind,
        EventKind::Modify(ModifyKind::Name(mode)) if mode != RenameMode::Both
    );
    for abs in &event.paths {
        let Some(rel) = abs.strip_prefix(&root.path).ok().map(PathBuf::from) else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        if (jj_mode && is_jj_internal(&rel)) || (!jj_mode && should_ignore(&rel, &root.ignores)) {
            continue;
        }
        if jj_mode {
            if moved {
                jj_scope.forget(abs);
            }
            let is_dir = std::fs::symlink_metadata(abs).is_ok_and(|metadata| metadata.is_dir())
                || matches!(event.kind, EventKind::Remove(_));
            if let Some(ignored) = jj_scope.ignored_directory(&root.path, &rel, is_dir) {
                if ignored == rel && matches!(event.kind, EventKind::Remove(_)) {
                    out.push(PathChange::Remove { rel: rel.clone() });
                }
                out.push(PathChange::Signal {
                    rel: ignored.join(".gitignore"),
                });
                continue;
            }
        }
        // Checked after the ignored-directory collapse: a .gitignore inside
        // an ignored directory, such as a package in node_modules, has no
        // effect on what jj tracks.
        if jj_mode && rel.file_name().is_some_and(|name| name == ".gitignore") {
            jj_scope.clear();
            root.invalidate_jj_events();
            out.clear();
            continue;
        }
        // The disk decides, whatever the event says: a removal may be
        // older than the crawl, or merged with the path's recreation.
        let metadata = std::fs::symlink_metadata(abs);
        if moved && jj_mode {
            // jj looks inside a directory only when told that its ignore
            // rules changed, and keeps its record of the files in one
            // that is gone until it looks.  The event index can't tell
            // whether this path was a directory.
            out.push(PathChange::Signal {
                rel: rel.join(".gitignore"),
            });
        } else if moved {
            out.push(PathChange::Moved { rel: rel.clone() });
            if metadata.as_ref().is_ok_and(|m| m.is_dir()) {
                // The directory can be any size, and this runs on a
                // thread that other connections share.
                let contents =
                    tokio::task::block_in_place(|| scan_within(&root.path, &rel, &root.ignores));
                out.extend(contents.into_iter().map(|(rel, metadata, symlink_target)| {
                    PathChange::Upsert {
                        rel,
                        metadata,
                        symlink_target,
                    }
                }));
            }
        }
        let Ok(metadata) = metadata else {
            out.push(PathChange::Remove { rel });
            continue;
        };
        let symlink_target = if metadata.is_symlink() {
            std::fs::read_link(abs)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        out.push(PathChange::Upsert {
            rel,
            metadata,
            symlink_target,
        });
    }
}

fn is_jj_internal(rel: &Path) -> bool {
    rel.components()
        .next()
        .is_some_and(|component| component.as_os_str() == ".git" || component.as_os_str() == ".jj")
}

pub(crate) fn initial_scan(
    root: &Path,
    ignores: &WatchIgnores,
) -> Vec<(PathBuf, std::fs::Metadata, Option<String>)> {
    // Manual recursive walk so we can prune at the directory level —
    // descending into `node_modules` before filtering was dominating
    // the initial scan on any large JS project.
    let mut out = Vec::new();
    walk(root, Path::new(""), ignores, &mut out, false);
    out
}

/// What [`initial_scan`] finds beneath the directory `rel`.
fn scan_within(
    root: &Path,
    rel: &Path,
    ignores: &WatchIgnores,
) -> Vec<(PathBuf, std::fs::Metadata, Option<String>)> {
    let mut out = Vec::new();
    let vcs_depth = rel
        .components()
        .rev()
        .position(|c| ignores.vcs.iter().any(|d| c.as_os_str() == d.as_str()));
    // A directory inside a VCS directory is reported without its contents.
    if vcs_depth.is_none_or(|depth| depth == 0) {
        walk(&root.join(rel), rel, ignores, &mut out, vcs_depth.is_some());
    }
    out
}

/// `shallow` is true once we've descended into a configured VCS directory.
/// Its immediate contents are reported, but deeper entries are skipped.
/// `ignore_dirs` prunes the entire subtree.
fn walk(
    abs_dir: &std::path::Path,
    rel_dir: &std::path::Path,
    ignores: &WatchIgnores,
    out: &mut Vec<(PathBuf, std::fs::Metadata, Option<String>)>,
    shallow: bool,
) {
    let Ok(read) = std::fs::read_dir(abs_dir) else {
        return;
    };
    for entry in read.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let rel = rel_dir.join(&name);
        if ignores.dirs.iter().any(|d| d == name_str.as_ref()) {
            continue;
        }
        let abs = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&abs) else {
            continue;
        };
        let symlink_target = if metadata.is_symlink() {
            std::fs::read_link(&abs)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        let is_real_dir = metadata.is_dir() && !metadata.file_type().is_symlink();
        let is_vcs = ignores.vcs.iter().any(|d| d == name_str.as_ref());
        out.push((rel.clone(), metadata, symlink_target));
        if is_real_dir && !shallow {
            walk(&abs, &rel, ignores, out, is_vcs);
        }
    }
}

fn should_ignore(rel: &std::path::Path, ignores: &WatchIgnores) -> bool {
    let names: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    if names
        .iter()
        .any(|s| ignores.dirs.iter().any(|d| d == s.as_ref()))
    {
        return true;
    }
    for (i, s) in names.iter().enumerate() {
        if ignores.vcs.iter().any(|d| d == s.as_ref()) {
            // Include the VCS directory and its direct children.
            return i + 2 < names.len();
        }
    }
    false
}

pub(crate) struct WatchConfig {
    pub ignores: WatchIgnores,
    pub jj_events: bool,
}

pub(crate) fn load_watchman_config(root: &std::path::Path) -> WatchConfig {
    let jj_events = root.join(".jj").is_dir();
    let path = root.join(".watchmanconfig");
    let Ok(bytes) = std::fs::read(&path) else {
        return WatchConfig {
            ignores: WatchIgnores::default(),
            jj_events,
        };
    };
    let parsed: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(?e, path = ?path, "ignoring malformed .watchmanconfig");
            return WatchConfig {
                ignores: WatchIgnores::default(),
                jj_events,
            };
        }
    };
    let mut ignores = WatchIgnores::default();
    if let Some(dirs) = parsed.get("ignore_dirs").and_then(|v| v.as_array()) {
        ignores.dirs = dirs
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    if let Some(vcs) = parsed.get("ignore_vcs").and_then(|v| v.as_array()) {
        ignores.vcs = vcs
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
    }
    WatchConfig { ignores, jj_events }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use notify::event::{CreateKind, DataChange, RemoveKind};
    use watchwoman_tests::Scratch;

    use super::*;

    const RENAMED: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::Any));

    fn root_of(scratch: &Scratch) -> Root {
        Root::new(
            scratch.path().to_path_buf(),
            1,
            Arc::new(AtomicU64::new(1)),
            mpsc::unbounded_channel().0,
            None,
            WatchIgnores::default(),
            false,
        )
    }

    #[test]
    fn removal_of_a_path_that_exists_keeps_it() {
        let scratch = Scratch::new().unwrap();
        let recreated = scratch.write("recreated.txt", b"x").unwrap();
        let gone = scratch.path().join("gone.txt");
        let root = root_of(&scratch);
        let event = Event::new(EventKind::Remove(RemoveKind::File))
            .add_path(recreated)
            .add_path(gone);
        let mut batch = Vec::new();
        collect_event(&root, Ok(event), &mut batch, &mut JjScope::default(), false);
        assert!(
            matches!(
                batch.as_slice(),
                [PathChange::Upsert { rel: kept, .. }, PathChange::Remove { rel: removed }]
                    if kept == Path::new("recreated.txt") && removed == Path::new("gone.txt")
            ),
            "{batch:?}"
        );
    }

    /// FSEvents can merge both halves of the swap into one record, which
    /// arrives as a creation and then a rename.  A write from just before
    /// it is read through the link.
    #[test]
    fn a_directory_replaced_by_a_symlink_loses_its_contents() {
        let scratch = Scratch::new().unwrap();
        for file in ["dist/a.txt", "dist/deep/b.txt", "elsewhere/a.txt"] {
            scratch.write(file, b"x").unwrap();
        }
        let root = root_of(&scratch);
        root.seed(initial_scan(scratch.path(), &root.ignores));
        let dist = scratch.path().join("dist");
        std::fs::rename(&dist, scratch.path().join("old")).unwrap();
        std::os::unix::fs::symlink("elsewhere", &dist).unwrap();

        let mut batch = Vec::new();
        for (kind, path) in [
            (
                EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                dist.join("a.txt"),
            ),
            (EventKind::Create(CreateKind::Other), dist.clone()),
            (RENAMED, dist.clone()),
        ] {
            let event = Event::new(kind).add_path(path);
            collect_event(&root, Ok(event), &mut batch, &mut JjScope::default(), false);
        }
        root.apply_changes(batch);

        let tree = root.tree.read();
        let exists = |rel: &str| tree.get(Path::new(rel)).unwrap().exists;
        assert!(exists("dist"));
        let kept: Vec<_> = ["dist/a.txt", "dist/deep", "dist/deep/b.txt"]
            .into_iter()
            .filter(|rel| exists(rel))
            .collect();
        assert!(kept.is_empty(), "still listed: {kept:?}");
    }

    /// The file may have replaced a directory, whose files jj forgets
    /// only if it is told to look.
    #[test]
    fn jj_is_told_to_look_beneath_a_file_that_was_renamed() {
        let scratch = Scratch::new().unwrap();
        let dist = scratch.write("dist", b"x").unwrap();
        let mut batch = Vec::new();
        collect_event(
            &root_of(&scratch),
            Ok(Event::new(RENAMED).add_path(dist)),
            &mut batch,
            &mut JjScope::default(),
            true,
        );
        assert!(
            matches!(
                batch.as_slice(),
                [PathChange::Signal { rel: signal }, PathChange::Upsert { rel, .. }]
                    if signal == Path::new("dist/.gitignore") && rel == Path::new("dist")
            ),
            "{batch:?}"
        );
    }
}
