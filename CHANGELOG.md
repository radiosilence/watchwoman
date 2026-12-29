# Changelog

## 0.8.8

### Fixed

- **Watching one directory from two clients at once no longer drops subscriptions.** Each call set up its own watch and the last to finish replaced the other, so anything already subscribed to the first stopped receiving changes. The second call now waits for the first and shares its watch.
- **Deleted files are no longer missing from `since` queries.** A sweep every minute dropped each deletion that no named cursor was waiting for, so a client holding an ordinary clock was never told the file had gone. Deletions are now kept for 12 hours, as in watchman, and a clock older than one that has been dropped is answered as a fresh instance. Until then each one uses about as much memory as a live file.
- **Clocks and named cursors from before a daemon restart get a fresh instance.** They were answered with every file but `is_fresh_instance: false`, so a client had no way to tell that files deleted during the restart were gone. A fresh instance now lists only files that exist.
- **Moving a directory updates what is in it.** The operating system reports a moved directory without its contents, so files that had moved away were still listed and files that had moved in were missing until something touched them. Both are now reported, whether a directory leaves the root, enters it, is renamed, or is replaced by another directory, a file or a symlink. In a jj worktree, jj is told to look inside it.

### Internal

- **Dependencies are updated.** Every crate moves to its newest compatible release that is at least three days old. `cargo audit` now runs on every push to `main`, and a release waits for it.
- **Git hooks shared from repo-tools.** `hk.pkl` replaces `lefthook.yml` and amends the hooks every Rust repository uses, so a fix to them reaches this one without a pull request. Commits now set unstaged changes aside while formatting, and check staged workflows and scripts with actionlint and shellcheck. Run `mise run setup:hooks` to install them.
- **One formatting check before a push.** The Claude Code hook that ran before a push is gone, because hk's pre-push hook checks the formatting whoever pushes.
- **Only `main` can publish to crates.io.** The publish job runs in a GitHub environment that no other branch may use.
- **jemalloc 5.4.** `tikv-jemallocator` and `tikv-jemalloc-sys` move to 0.8 together, since only one crate can link jemalloc.
- **Cargo dependencies updated.** `tokio`.
- **Cargo dependencies updated.** Every crate in the lockfile moves to its newest compatible release.
- **Cargo dependencies updated.** `nix`.
- **Cargo dependencies updated.** `notify`.
- **Cargo dependencies updated.** `parking_lot`.

## 0.8.7

### Fixed

- **Watching several hundred roots no longer hangs the daemon.** Each root kept one of the 512 threads that commands run on for as long as it was watched, so once they were used up the next `watch-project`, and every request after it, waited forever.
- **Changes made while a root is being registered are no longer lost.** The OS watch is in place before the initial crawl, and the events it delivers meanwhile are applied once the index is seeded. Previously a file saved between the two kept its old metadata and was missing from later `since` queries.

### Internal

- **Shared release tasks.** `changelog`, `release` and a new `unreleased` (what is waiting to be released; exit 1 when nothing is) come from radiosilence/repo-tools at a pinned commit, in place of copies that had drifted.
- **Shared tasks from repo-tools' main.** `changelog`, `unreleased`, `release`, `fmt`, `audit` and `setup:hooks` come from radiosilence/repo-tools as a whole directory, so new shared tasks arrive without a change here; a task of the same name here still wins.
- **Pull requests run the checks on Linux and build nothing.** The macOS checks and the release tarballs run on main for any Rust change, and the rules that decided which pull requests took a macOS or arm64 runner are gone.

## 0.8.6

### Internal

- **Cargo dependencies updated.** `cargo update` moves 8 crate(s) to their newest releases: `block-buffer`, `borsh`, `borsh-derive`, `getrandom`, `memchr`, `r-efi`, `serde_json`, `signal-hook-registry`.

## 0.8.5

### Changed

- **mimalloc on musl and Windows.** Builds that do not use jemalloc (musl and Windows) now use mimalloc as the global allocator instead of the system allocator, which is faster under concurrent load and returns freed memory to the system. macOS and Linux glibc keep jemalloc, whose purge and statistics the daemon relies on.

### Internal

- **Cargo dependencies updated.** `cargo update` moves 43 crate(s) to their newest releases: `allocator-api2`, `anstream`, `anstyle`, `anstyle-parse`, `anstyle-query`, `anstyle-wincon`, `anyhow`, `bit-vec`, `bstr`, `bumpalo`, `bytes`, `cc`, `clap`, `clap_builder`, `clap_complete`, `clap_derive`, `clap_lex`, `colorchoice`, `const-oid`, `errno`, `find-msvc-tools`, `globset`, `hashbrown`, `ignore`, `itoa`, `mio`, `nix`, `notify`, `notify-types`, `pin-project-lite`, `rand`, `regex`, `regex-automata`, `regex-syntax`, `smallvec`, `syn`, `toml_datetime`, `toml_edit`, `toml_parser`, `walkdir`, `windows-link`, `windows-sys`, `winnow`.

## 0.8.4

### Changed

- **One Homebrew tap.** Install from `radiosilence/tap`, which holds every radiosilence formula and cask; `brew update` moves installs from the old per-project tap.

### Fixed

- **Linux watches no longer follow symlinks.** The recursive inotify watch followed symlinked directories, unlike the initial crawl and watchman. pnpm's `node_modules` symlinks made registration walk an exploding number of paths, which left jj hanging, and symlinks pointing outside the root, such as Nix `result` links, failed with `PermissionDenied`. Changes beneath a symlinked directory are no longer reported through the link. Thanks to Bas ([@brw](https://github.com/brw)) for the fix.

### Internal

- **Releases publish to crates.io through trusted publishing.** The publish job exchanges its OIDC identity for a short-lived crates.io token, so no registry credential is stored in the repository.
- **Builds use the latest stable Rust.** `rust-version` is removed from the manifests, so dependency resolution targets the toolchain in use instead of holding crates back for an old compiler; mise installs `rust` at `latest`; the MSRV CI job is removed, since there is no longer a minimum version to check.

## 0.8.3

### Security

- Update tokio and other packages for security

### Internal

- **Workflow lint.** CI runs actionlint, with shellcheck, over `.github/workflows/` and `.github/actions/` when they change; `just check` runs it locally.

## 0.8.2

### Removed

- **No Intel macOS build.** Releases ship `aarch64-apple-darwin` only, and the Homebrew formula requires Apple silicon on macOS; Intel Macs can build from source with `cargo install watchwoman`. CI runs macOS in a single job, and only for pull requests that touch Apple-specific code, manifests or workflows, and for releases, since the account's few macOS runners are shared across repositories.

### Internal

- **Release script recuts a stale branch.** `scripts/release.sh` deletes a release branch whose PR was closed or merged, locally and on origin, and cuts it again from origin/main; a branch with an open PR still stops it.
- **The pre-push hook only checks formatting.** Clippy no longer runs before every push; CI runs it on every pull request, so a push is not held up running it locally.
- **One CI/CD pipeline gated by `Checks`.** `ci.yml` becomes `ci-cd.yml`: jobs run only for the domains a change touches, the macOS and arm64 runners only for what x86_64 Linux cannot check, `Checks` is the single required status, and the release publishes the tarballs CI built only after it passes.
- **Dependencies updated to their latest releases.** Includes tikv-jemallocator 0.6 → 0.7 and tikv-jemalloc-sys 0.6 → 0.7.

## 0.8.1

### Internal

- **Releases are cut by a release pull request.** `just release` or the Release workflow bumps the version and opens the PR, and merging it publishes the crates, the GitHub release and the Homebrew formula from the CI run that built and tested the commit. The changelog is generated from fragments in `changelog.d/`, so pull requests no longer conflict in it, and a release's notes are its changelog section.
- **The Homebrew tap is updated with `RELEASE_TOKEN`.** One token now covers the release and the tap, as in koan and sift, in place of a separate `HOMEBREW_TAP_TOKEN`.

## 0.8.0

This release is largely Nikita's work: trigger child processes are reaped, which stops a long-running daemon exhausting the process table, and jj worktrees get an event index instead of a full crawl.

### Added

- **jj worktrees get an event index instead of a full crawl.** A root containing `.jj` starts with an index of only the paths that change, discovering nested `.gitignore` files along those paths. Changes inside an ignored directory collapse into one rescan signal for that directory, so jj checks its tracked files there against its own working-copy state. A `.gitignore` edit, lost events or an exhausted index make the next query ask jj for a fresh scan. If another client issues a general query, subscription or trigger in the same root, the root is promoted to a full index for everyone. `status` reports which mode each root uses. Thanks to Nikita ([@erictheswift](https://github.com/erictheswift)) for the feature.

### Fixed

- **Trigger commands are reaped.** The daemon dropped each trigger's child process without waiting for it, so every run left a zombie behind. A long-running daemon with a busy trigger, such as jj's snapshot trigger, eventually exhausted the process table and starved the machine. Each trigger now waits for its command to exit before running again, which is also what watchman does. Thanks to Nikita ([@erictheswift](https://github.com/erictheswift)) for the fix.
- **`ignore_vcs` in `.watchmanconfig` is honoured.** The VCS directories that are reported but not recursed into were fixed at `.git`, `.hg` and `.svn`, so a `.jj` directory was indexed in full. The list now comes from the root's `ignore_vcs` when set, replacing the defaults as it does in watchman, and applies to the initial scan, recrawls and filesystem events alike. Thanks to Nikita ([@erictheswift](https://github.com/erictheswift)) for the fix.
- **`trigger-del` returns a boolean `deleted`**, as watchman does and the watchman client jj uses requires. Thanks to Nikita ([@erictheswift](https://github.com/erictheswift)) for the fix.

## 0.7.2

### Fixed

- **The CLI honours `--output-encoding=bser-v2` (and `bser`/`bser2`).** Watchman clients such as jj discover the daemon socket by running `get-sockname` with `--output-encoding=bser-v2`; the CLI rejected that spelling and the other BSER values still printed JSON, so discovery failed. `bser-v2` is accepted as an alias and stdout now uses the protocol codec for commands, stdin PDUs, errors, status and persistent responses. Thanks to Nikita ([@erictheswift](https://github.com/erictheswift)) for the fix.

## 0.7.1

### Changed

- **macOS release binaries are signed with a Developer ID and notarised.** Downloaded through a browser, the ad-hoc signed binaries were quarantined and Gatekeeper refused to run them until the quarantine attribute was cleared.

## 0.7.0

0.6.0 claimed memory tracked the daemon's live working set.  It did
not.  Every root ever watched leaked its whole file index, and the two
things that should have caught it were themselves broken: `status`
reported RSS, which goes down when the kernel compresses a leak away,
and the allocator purge had never once executed.  A daemon up for
thirteen days with zero roots watched held 4.4 GB.

The fix is three unrelated bugs deep, so the release also adds the
reporting that would have surfaced it on day one — footprint instead
of RSS, and allocator live-versus-mapped.

### Fixed

- **Every watched root leaked its entire file index for the life of
  the daemon** ([#23](https://github.com/radiosilence/watchwoman/pull/23)).
  The watcher, trigger and subscription tasks each held
  a strong `Arc<Root>` while awaiting a channel whose sender lived
  inside that same `Root`.  `Root::drop` is what sends the shutdown
  signal, so the tasks waited for a message that could not be sent
  until they let go: a reference cycle.  `watch-del`, `watch-del-all`
  and GC reaping all removed the root from the registry and freed
  nothing.  A daemon that had watched and released a few dozen large
  worktrees sat on multiple GB.  All three now hold `Weak<Root>` and
  upgrade per event.
- The watcher's blocking thread is now released through a channel
  instead of `JoinHandle::abort`.  A `spawn_blocking` task that has
  already started never observes cancellation, so every root also
  leaked one parked OS thread and one live fsevents/inotify
  registration.
- `arena.<all>.purge` never ran.  jemalloc spells "every arena" as
  `4096`; the sentinel was `u32::MAX - 1`, so `mallctl` returned
  `ENOENT` and the purge silently did nothing on every platform since
  the day it was added in 0.5.2.  A unit test now asserts the key
  resolves, because a wrong value fails silently rather than loudly.
- The known-gaps list claimed the microsecond/fractional time fields
  and the capability-advertisement sync were still outstanding; both
  shipped in 0.5.2
  ([#28](https://github.com/radiosilence/watchwoman/pull/28)).  The
  two real gaps are now tracked as
  [#26](https://github.com/radiosilence/watchwoman/issues/26) and
  [#27](https://github.com/radiosilence/watchwoman/issues/27).

### Changed

- `status` reports **physical footprint** as its headline memory
  number, with RSS in brackets.  RSS counts only what is resident, so
  an idle daemon holding gigabytes of compressed or swapped heap
  reported single-digit MB while Activity Monitor showed GB — the
  reporting that let the leak above hide.  `footprint_bytes` is new on
  both the top-level status object and its `memory` breakdown;
  `rss_bytes` is unchanged for existing clients.  macOS reads
  `phys_footprint` from `TASK_VM_INFO`, Linux sums `VmRSS` + `VmSwap`.
- `status` reports allocator accounting: `allocator`,
  `allocator_allocated_bytes`, `allocator_active_bytes` and
  `allocator_mapped_bytes`.  Live-versus-mapped is what separates "we
  are still using this" from "the allocator has not handed it back" —
  the distinction that made the leak diagnosable, and it needed
  `tikv-jemalloc-sys`' `stats` feature turned on.
- `unaccounted_bytes` is now measured against footprint rather than
  RSS, so compressed pages count against it.
- Declared MSRV corrected 1.82 → **1.88**
  ([#25](https://github.com/radiosilence/watchwoman/pull/25)).  1.82
  hadn't built since the `hashbrown` 0.17 bump — its cargo can't even
  parse hashbrown's manifest — so the number was a promise nothing
  kept.  The floor is `ignore` 0.4.32; the rest of the tree needs
  1.85.  CI now checks it on every run, alongside refreshed action
  pins (`checkout` v7, `sccache-action` v0.0.11, `action-gh-release`
  v3).

### Dependencies

- Bumped several dependencies past semver
  ([#21](https://github.com/radiosilence/watchwoman/pull/21)):
  `notify` 7 → 8, `nix`
  0.29 → 0.31, `directories` 5 → 6, `hashbrown` 0.15 → 0.17,
  `allocator-api2` 0.2 → 0.4, `sha1` 0.10 → 0.11.  Pulls in the
  refreshed `digest`/`crypto-common` stack (now `hybrid-array`-based,
  with `generic-array` dropped from the closure), `notify-types` 2.x,
  and `dirs-sys` 0.5.  No source changes were required: the arena
  file-index in `Tree` keeps working with `hashbrown` 0.17 unchanged
  because we hand it a `&Bump` allocator via bumpalo's
  `allocator-api2` shim (which still pins the v0.2 line), and the
  `nix`/`directories`/`notify` surface we touch is API-stable across
  these bumps.  `allocator-api2` and `directories` are still declared
  workspace pins for forward-compat but neither is imported in
  watchwoman sources today — they're inert leftovers from the 0.6.0
  arena refactor, kept in lockstep so a future use site doesn't
  silently regress them.
- Two in-semver refreshes via `cargo update` (Cargo.lock-only,
  [#20](https://github.com/radiosilence/watchwoman/pull/20),
  [#24](https://github.com/radiosilence/watchwoman/pull/24)).  The
  second drops 17 crates from the tree: `getrandom` no longer pulls
  the `wit-bindgen` / `wasm-encoder` / `wasmparser` WASI toolchain,
  which was never reachable from a build targeting unix.

## 0.6.0

The headline is structural memory reclaim: per-root file index moves
from a globally-allocated `BTreeMap` to a per-root bumpalo arena.
Dropping a root now `munmap`s a single contiguous range instead of
hoping the allocator cooperates with a purge.  Together with 0.5.2's
jemalloc work, RSS now tracks the daemon's actual working set
through arbitrary watch churn.

### Changed

- Per-root file index now lives in a [bumpalo](https://docs.rs/bumpalo)
  arena: path keys, symlink targets, the HashMap's backing array, and
  every `FileEntry` payload all allocate from one contiguous range
  per root.  Drop the root → drop the arena → bumpalo `munmap`s the
  range as a single block, returning memory to the OS without depending
  on the global allocator's cooperation.  This is the architectural
  follow-up to 0.5.2's jemalloc purge: the purge cleaned freed pages,
  but couldn't help when allocations from one root were interleaved
  on the same page with allocations from a still-live root —
  fragmentation defeated the reclaim.  An arena ensures the per-root
  pages are unshared and therefore actually returnable.  Closes #13.
- `BTreeMap` in the tree replaced with `hashbrown::HashMap` so we can
  store every entry inside the arena via the `allocator-api2`
  allocator interface.  Iteration order is no longer guaranteed —
  callers that need a stable order must sort the result themselves.
- `status` now reports the exact arena-allocated bytes per root
  (`tree_bytes_est`); the previous estimator (entry-count × const +
  string-length tally + BTreeMap fudge factor) is gone.

### Added

- `status` emits `version` (real watchwoman semver) and
  `compat_version` (the watchman date-stamp we hand back to client
  compat probes) alongside the existing fields.  The CLI render's
  `watchwoman {version}  (pid …)` slot was reading this already; the
  daemon just hadn't been populating it.  Output now reads
  `watchwoman 0.6.0  (pid …, up …)` instead of a blank slot.

## 0.5.2

### Fixed

- `status` lied about memory usage.  The reported `rss_bytes` came
  from `getrusage(RUSAGE_SELF).ru_maxrss`, which is the **peak** RSS
  the process has ever reached — monotonic, never decreases.  After
  the daemon's initial scan briefly hit 8 GB on a monorepo, every
  subsequent `status` reported 8 GB rss even after `watch-del-all`
  freed everything; ops saw a number that didn't match `ps` and
  assumed a leak.  We now read live RSS via `task_info` on macOS and
  `/proc/self/statm` on Linux; CPU times still come from `getrusage`
  where the cumulative-counter semantics are exactly what we want.
- `list-capabilities` now advertises every command the dispatcher
  actually handles — previously `get-log`, `global-log-level`, the
  `debug-*` slew, and `field-content.sha1hex` were implemented but
  not listed.  Clients doing `required` capability probes would
  spuriously miss.
- Also advertises the active watcher backend (`watcher-fsevents` on
  macOS, `watcher-inotify` on Linux).
- `watch-project` now blocks until the kernel-side
  inotify/fsevents registration is actually live before acking the
  client.  Previously it returned as soon as the watcher task was
  spawned, which left a small window where a fast `write()` from
  the same caller could land before the watch was attached and
  generate no event — surfaced as a 10–15 % flake on the trigger
  integration test under load.

### Build

- jemalloc is now gated to macOS and Linux/glibc only, dropping
  Linux/musl from the dependency.  `tikv-jemalloc-sys`' bundled
  jemalloc fails to compile under `musl-gcc` on aarch64 (C11
  stdatomic identifiers go missing through the wrapper), and
  amd64-musl was building only by GCC-default luck.  musl's own
  malloc returns pages aggressively enough that the loss is
  acceptable; the daemon falls back to the system allocator with
  `daemon::alloc::purge` no-op'd cleanly.

### Added

- Field support for `mtime_us`, `mtime_f`, `ctime_us`, `ctime_f` —
  microsecond and fractional-second variants of the time fields we
  already carry at nanosecond precision.  Pure derivations; no
  memory growth.

### Changed

- Stale-watch reaper threshold: 14 days → **1 hour**, with a new
  `WATCHWOMAN_STALE_IDLE_SECS` env knob to override (`0` disables the
  stale path entirely; dead reaping always runs).  Watches are
  ephemeral — when `jest --watch`, `watchman-wait`, or a metro server
  exits without `watch-del`, the root sat around for two weeks; an
  hour gives a long lunch's grace before reclaiming.  Active roots
  (any subscription or trigger) are still immune regardless of idle
  time.
- jemalloc is now the global allocator on macOS and Linux.  After
  every `watch-del`, `watch-del-all`, and GC reap we call
  `arena.<MALLCTL_ARENAS_ALL>.purge` so jemalloc actually
  `madvise(MADV_DONTNEED)`s the freed file-tree pages back to the
  kernel.  The system allocator on macOS hangs onto freed pages
  indefinitely, which is why dropping 1.7 M file entries didn't move
  RSS even slightly; with this change, RSS now tracks the daemon's
  live working set.
- Follow-up: arena-per-root is tracked in #13 — the larger
  architectural change for guaranteed reclaim under fragmentation.

## 0.5.1

### Added

- Tombstone pruning.  Deleted files left `exists: false` entries in
  the per-root tree forever so `since` queries could still surface
  the deletion — fine for small repos, catastrophic on a long-lived
  daemon against a monorepo with heavy branch churn (RSS of 8 GB+
  observed on a 3.6 M-file tree after 5 h).  The GC sweep now prunes
  tombstones whose `oclock` no longer matters to any named cursor on
  every 60 s tick; subscribers consume deletions live via tick events
  and don't block the watermark.  `debug-ageout` now actually runs a
  sweep instead of being a shape-only no-op.
- `status` grows a memory breakdown: per-root `live_files` /
  `tombstones` / `tree_bytes_est` columns, plus a top-level
  `memory` object reporting RSS, estimated tracked-data bytes, and
  the unaccounted remainder (allocator fragmentation / OS-held pages)
  so the 8 GB mystery becomes "1 GB data + 7 GB fragmentation" at a
  glance.

### Changed

- Build / release profile tightening.  Tokio is pulled with the six
  features we actually use (`rt-multi-thread`, `macros`, `sync`,
  `net`, `io-util`, `time`) instead of `full`; release binaries are
  now `strip = "symbols"` instead of `debuginfo`-only.  Clean release
  build goes 18.20 s → 17.14 s locally; the shipped six-binary
  payload drops from **9.7 MB → 8.3 MB** (`watchwoman`: 3.2 → 2.8 MB).
  No behaviour change; CI / test / clippy pass identically.
- CI layers `mozilla-actions/sccache-action` on top of Swatinem's
  target cache (with `CARGO_INCREMENTAL=0` as upstream recommends).
  Per-crate hits survive across test / lint / build jobs that
  previously recompiled the same tokio / futures graph three times.

## 0.5.0

### Added

- `watchman status` — human-readable daemon report: uptime, RSS, CPU,
  per-root file counts, idle time, subscription/trigger counts, health
  (`active` / `idle` / `stale` / `dead`), and the last 64 garbage-
  collected watches.  `--json` for scripting; the server response
  always is JSON and the CLI only formats it.  Added
  `cmd-status` to `list-capabilities`.
- Watch garbage collector.  A background sweep, zero-conf, runs every
  60 s and reaps:
    - **dead** roots — directory missing from disk on two consecutive
      ticks (~60-120 s grace); usually a git worktree that was
      removed or a volume that unmounted.
    - **stale** roots — no subscriptions, no installed triggers, and no
      commands for 14 days.  Active roots are never stale-reaped
      regardless of idle time.

  Reaps log at `WARN` so the long-running LaunchAgent can't silently
  throw away a watch you cared about, and they surface in
  `watchman status` for post-mortem.

## 0.4.1

### Fixed

- `install-agent` used `current_exe()` verbatim, which baked
  version-pinned paths like
  `~/.local/share/mise/installs/github-.../0.4.0/watchman` into the
  plist.  Next `mise upgrade` silently orphaned the agent.  The
  resolver now prefers (in order): the mise shim path, the brew
  prefix, `~/.cargo/bin`, and only falls back to `current_exe` with
  a warning if all stable locations are missing.  Re-run
  `watchwoman install-agent` to regenerate a plist with the new path.

## 0.4.0

Parity polish: every CLI flag and command in upstream watchman's
help output is now accepted by watchwoman.  47 commands and ~15
flags audited against `watchman --help` from 2026.03.30.00.

### Added

- CLI flag aliases so tools that hard-code the upstream spelling work
  without adjustment: `-U`/`-u`/`--unix-listener-path` alias for
  `--sockname`, `--foreground` alias for the internal
  `--foreground-daemon`.
- `-o`/`--logfile PATH` — redirects tracing output to the given file
  (append mode); `-` restores stderr.
- `--log-level 0|1|2|3` — maps to `off`/`warn`/`debug`/`trace`.
- `--pidfile PATH` — written on foreground-daemon start, for init
  scripts and process monitors that grep it.
- CLI subcommands added to match `watchman --help`: `find`, `since`,
  `trigger`, `trigger-list`, `trigger-del`, `get-log`,
  `global-log-level`, `debug-status`, `debug-root-status`,
  `debug-watcher-info`, `debug-watcher-info-clear`,
  `debug-get-asserted-states`, `debug-get-subscriptions`,
  `debug-contenthash`, `debug-kqueue-and-fsevents-recrawl`,
  `debug-fsevents-inject-drop`, `debug-set-parallel-crawl`,
  `debug-set-subscriptions-paused`, `debug-symlink-target-cache`.

### Removed

- Accept-and-ignore-only CLI compat flags that no real tool in the
  ecosystem actually passes: `--inetd`, `-S`/`--no-site-spawner`,
  `-n`/`--no-save-state`, `--statefile`, `--no-local`,
  `--named-pipe-path`, `--pretty`.  Parity is carried by the flags
  that do something; the rest were cargo-cult.

### Verified

End-to-end tested 49 subcommand + flag scenarios against a live
daemon; each returns a shape-compatible JSON object.  Parity with
watchman 2026.03.30.00 for everything a real tool uses.

## 0.3.1

### Added

- `watchwoman install-agent` / `uninstall-agent` on macOS — drops a
  LaunchAgent plist at `~/Library/LaunchAgents/cc.blit.watchwoman.plist`
  and bootstraps it with `launchctl`, so the daemon auto-starts at
  login and restarts on crash.  Not run automatically; opt in.

## 0.3.0

Battle-test release: parity against real watchman 2026.03.30.00
verified on Vite / Next / Expo projects + a 10k-file stress tree.
File counts match exactly, all volatile-masked command outputs
match, and watchwoman is faster on every dimension measured.

### Fixed

- Every response now includes `"version"` at the top level. Upstream
  always emits it; jest/pywatchman warn or outright refuse without.
- `fields:["name"]` returns a flat array of strings — upstream's
  documented shortcut — instead of an array of `{"name": ...}`.
- `.watchman-cookie-*` files (watchman's sync cookies) filtered out
  of query results.
- `always_include_directories` defaults to `true`, matching real
  watchman's actual behaviour regardless of what its docs say.
- `.watchmanconfig` parsed on `register_root`; `ignore_dirs` is
  respected at every depth, and VCS dirs (`.git`/`.hg`/`.svn`) are
  reported along with their immediate children but not recursed
  deeper — matching upstream's `ignore_vcs` quirk.
- `get-config` returns the actual `.watchmanconfig` contents when the
  caller supplies a watched root that has one.
- Orphan socket recovery (from 0.2.2) confirmed working under
  SIGKILL chaos: CLI auto-cleans and respawns.

### Added

- `watchman-diag` and `watchmanctl` companion binaries.
- Debug stubs so upstream-compatible clients don't crash on
  `debug-status` / `debug-watcher-info` / `debug-get-asserted-states` /
  `debug-get-subscriptions` / `debug-root-status` / `debug-contenthash`.
- `get-log` and `global-log-level` for shape-compatible parity.

### Changed

- Replaced `ignore::WalkBuilder` with a manual directory walker that
  prunes at the dir level.  WalkBuilder descended into `node_modules`
  before the filter applied; the new walker skips the subtree
  entirely, taking cold scans from ~110 ms to ~26 ms on real JS
  projects (4.2× faster) and stress scans from 124 ms to 48 ms (2.5×).
- Help / `--version` cleaned up.  No misleading "symlink `watchman`
  next to the binary" copy — we already ship both bins.

### Benchmarks

Against watchman 2026.03.30.00, macOS arm64, three scaffolded
projects (Vite / Next / Expo) and a 10 k-file stress directory:

| metric                     | watchwoman | watchman  | ratio   |
|----------------------------|-----------:|----------:|:-------:|
| cold scan (median)         |    ~26 ms  |   ~112 ms | 4.2×    |
| query 10-iter median       |    3.7 ms  |   100 ms  | 27×     |
| 10 k-file scan             |     48 ms  |   120 ms  | 2.5×    |
| RSS after 3 roots          |   9.6 MB   |  26.5 MB  | 2.8×    |
| RSS after 10 k stress      |  16.1 MB   |  29.1 MB  | 1.8×    |

## 0.2.2

### Fixed

- Orphan-socket wedge: CLI auto-spawn only triggered when the socket
  file was missing. After a `shutdown-server` or a daemon crash, the
  socket file could linger with nobody listening, and every
  subsequent call errored with "Connection refused" until someone
  manually removed it. Now we attempt to connect first; on
  `ConnectionRefused`, we clean the orphan and respawn.

### Added

- Durable triggers. `trigger` / `trigger-del` now persist to
  `<state-dir>/roots/<root-slug>/triggers.json` on write, and
  `register_root` rehydrates them on daemon start, re-spawning each
  trigger's tick loop. Daemon restarts are invisible to tools that
  installed triggers earlier.
- `watchman-diag` companion binary — dumps version, capabilities,
  sockname, pid, watched roots, per-root cursors / config / triggers
  as one JSON document. Pipe into a gist when opening an issue.
- `watchmanctl` companion binary — thin control wrapper:
  `watchmanctl status | shutdown | log-level [level] | recrawl`.
- CLI subcommands: `debug-recrawl`, `debug-ageout`, `debug-show-cursors`,
  `debug-poll-for-settle` (were accessible only via `-j` before).

## 0.2.1

### Fixed

- Release tarballs now ship every binary the crate builds — the 0.2.0
  tarball only contained `watchwoman` and `watchman`, so `brew
  install` / `mise install` put `watchman-wait` and `watchman-make`
  on your README but not on your `$PATH`.
- Homebrew formula regeneration installs all four binaries (was
  hard-coded to two).

## 0.2.0

Parity push. Every item in `docs/PARITY.md` either ticks now or has
an explicit "intentionally out of scope" note.

### Added

- **Expression terms** — `pcre` and `ipcre` (regex-backed; `regex`
  crate). Capability list now advertises them.
- **Query spec** — `relative_root` narrows the query to a subdir of
  the watched root and strips that prefix from result names;
  `case_sensitive` flag affects `name`/`iname`/`dirname` eval;
  `dedup_results` accepted on spec; `uid`/`gid` fields now populated
  from stat.
- **Named cursors** — `since: "n:my-cursor"` looks up a per-root tick
  cursor and advances it atomically with each query (classic watchman
  semantics).
- **SCM-aware clocks** — `scm:git:<mergebase>` and `scm:hg:<mergebase>`
  (also `scm:sapling:` / `scm:sl:`) shell out to the relevant VCS and
  filter the query to files changed since the merge-base plus any
  uncommitted/untracked changes. Capabilities: `scm-git`, `scm-hg`,
  `scm-since`.
- **Debug commands** — `debug-recrawl` forces a full rescan,
  `debug-ageout` and `debug-poll-for-settle` return clean shapes for
  tools that probe them, `debug-show-cursors` dumps named cursors.
- **Companion binaries** — `watchman-wait` (blocks on matching changes)
  and `watchman-make` (debounced command runner). Both shipped as
  standalone binaries in the release tarballs and via `brew install`.

### Notes

- `sync_timeout`, `lock_timeout`, `settle_period`, `settle_timeout` on
  query specs are accepted but still always settle immediately — our
  event batching runs at 5 ms, so the watchman semantics of "wait
  until the kernel drains" is effectively always true.

## 0.1.2

### Added

- `-j` / `--json-command` — read a JSON PDU from stdin and send it to
  the daemon without going through clap's subcommand surface. Every
  tool in the watchman ecosystem that spawns `watchman -j` (git
  fsmonitor, Sapling, Metro, Jest when BSER isn't available) expects
  this. Pairs with `--no-pretty` for compact output.
- `-p` / `--persistent` — stay connected after the first response and
  stream unilateral PDUs until the daemon closes or SIGINT. Enables
  `watchman -j -p` for long-lived subscriptions.

### Changed

- `watchman` with no args prints help and exits 1 instead of clap's
  default error. Matches upstream behaviour.

## 0.1.1

### Added

- CI/CD pipeline: test + clippy + fmt on every push, gated release on
  Cargo.toml version bump, prebuilt tarballs for six macOS/Linux
  targets (amd64 + arm64, glibc + musl), `cargo publish`, and
  automated Homebrew formula regeneration.

### Changed

- Dropped the `rust-toolchain.toml` pin so CI installs the target for
  the same toolchain it resolves (musl target was missing against
  a 1.94 pin overridden on a stable host).

## 0.1.0

### Added

- Cargo workspace scaffolding: `watchwoman`, `watchwoman-protocol`,
  `watchwoman-tests`.
- Async tokio daemon bound to a unix socket. Auto-spawns from the CLI
  when the socket is missing (zeroconf).
- notify-backed watcher with per-root file tree, monotonic clock, and
  coalesced change batches.
- Query engine: `allof`/`anyof`/`not`, `match`/`imatch`/`name`/`iname`,
  `suffix`, `type`, `size`, `exists`, `empty`, `since`, `dirname`;
  generators for `suffix`/`glob`/`path`/`since`; field list covering
  `name`, `size`, `mtime*`, `ctime*`, `type`, `new`, `cclock`, `oclock`,
  `mode`, `ino`, `dev`, `nlink`, `symlink_target`.
- Commands: `get-sockname`, `get-pid`, `version`, `list-capabilities`,
  `watch`, `watch-project`, `watch-list`, `watch-del`, `watch-del-all`,
  `clock`, `query`, `find`, `since`, `subscribe`, `unsubscribe`,
  `flush-subscriptions`, `state-enter`, `state-leave`, `get-config`,
  `log`, `log-level`, `shutdown-server`, plus a `raw` passthrough.
- CLI acts as a client: parses, forwards, and pretty-prints the
  response. `--no-pretty`, `--no-spawn`, and `completion <shell>` flags.
- `watchman` binary alias built from the same source so `$PATH` swaps
  work out of the box.
- Drop-in replacement guide at `docs/REPLACING_WATCHMAN.md`.
- Homebrew tap: `brew install radiosilence/watchwoman/watchwoman`.
- BSER v1 and v2 encoder + decoder with streaming read/write helpers.
  Server sniffs the first byte and speaks whichever encoding the
  client opened with.
- Unilateral subscription push: each subscribe spawns a task that
  watches the root's tick broadcast and streams updates back to the
  connection until it closes.
- Fixture recorder binary (`cargo run -p watchwoman-tests --bin
  record-fixtures`) captures JSON and BSER-v2 responses from the real
  watchman for parity tests.
- `trigger`, `trigger-list`, `trigger-del` commands. Installed triggers
  fork-and-exec on every tick where the expression matches, with
  `append_files` and `stdin: NAME_PER_LINE|json` modes supported.
- `content.sha1hex` field reads file contents on demand and returns the
  lowercase hex-encoded SHA-1 digest.
