# Track file mtime+size to detect changes between AI tool calls

## Overview

When the AI reads a file, record its mtime and size. Before an edit, compare the current mtime and size to the stored values. If either changed, fail the edit and ask the AI to re-read. Additionally, send a disembodied tool result to notify the AI when a tracked file changes on disk.

## Plan

### Phase 1 — Types & signatures (sans-I/O)

1. **Define the MtimeCache type in `src/state.rs`.** Add a struct that holds an LRU map of `path -> (mtime, size)` capped at 100 entries. Provide pure (no I/O) methods:
   - `record(path, mtime, size)` — insert or update an entry, evicting the least-recently-used if over capacity.
   - `check(path, current_mtime, current_size) -> CheckResult` — returns an enum:
     ```rust
     enum CheckResult {
         Match,       // cached entry matches current on-disk values
         Stale,       // cached entry exists but mtime/size differ
         CacheMiss,   // no cached entry for this path
     }
     ```
     `Match` and `CacheMiss` both mean "proceed"; `Stale` means "fail and ask to re-read".
   - `check_batch(paths, stat_results) -> CheckResult` — given multiple paths and their stat results, returns the "worst" result: `Stale` if any file is stale, otherwise `CacheMiss` if any is uncached, otherwise `Match`.
   - `keys() -> Vec<&Path>` — returns all tracked paths (for the turn-start stat loop).

### Phase 2 — Failing tests (red)

2. **Write unit tests in `src/state.rs` (or a test module).** These exercise the pure cache logic:
   - (a) `record` + `check` returns match after recording.
   - (b) `check` returns mismatch after the mtime or size changes.
   - (b) `check` returns `Stale` after the mtime or size changes.
   - (c) LRU eviction: inserting 101 entries evicts the oldest.
   - (e) `check_batch` returns `true` when all files match.
   - (d) `check_batch` returns `Stale` when any one file is stale.
   - (e) `check_batch` returns `Match` when all files match.
   - (f) `check` on an unknown path returns `CacheMiss`.
### Phase 3 — Passing tests (green)

3. **Implement the MtimeCache logic.** Fill in the methods so all unit tests pass.

4. **Refactor as needed** — extract helper functions, clean up, keep tests green.

### Phase 4 — I/O integration

5. **Wire `record` into `read_lines` in `src/tools.rs`.** After a successful file read, stat the file and call `MtimeCache::record(path, mtime, size)`.

6. **Wire `check` / `check_batch` into `edit_lines` in `src/tools/edit.rs`.** Before executing any writes, check all target files. If `check_batch` returns `false`, bail the entire batch with: "File(s) changed on disk since you last read them. Please re-read before editing."

6. **Wire `check` / `check_batch` into `edit_lines` in `src/tools/edit.rs`.** Before executing any writes, check all target files. If `check_batch` returns `Stale`, bail the entire batch with: "File(s) changed on disk since you last read them. Please re-read before editing."

8. **Turn-start stat loop in `src/app.rs`.** At the beginning of each turn, iterate `MtimeCache::keys()`, stat each file, and emit disembodied notices for any that changed or became inaccessible.

9. **End-to-end test.** Verify the full flow: read a file, modify it externally, attempt an edit and confirm it fails, re-read, edit again and confirm it succeeds.

## Requirements

### 1. Mtime+size tracking store

- Maintain an in-memory LRU cache (keyed by file path, **100 entries**) storing `{ path -> (mtime, size) }`.
- Populate on every `read_lines` tool call: after a successful read, record the file's mtime and size.
- Eviction: simple LRU by access time. No persistence — if the process restarts, tracking is lost and the AI re-reads.

### 2. Edit-time check

- On every `edit_lines` tool call (except `Touch`), look up the file path in the cache.
- If an entry exists and the current on-disk **mtime or size** differs from the stored value:
  - **Fail the edit** with: "File changed on disk since you last read it. Please re-read before editing."
- If no entry exists (file was never read in this session), proceed without checking.

### 3. Disembodied notification (always on)

- When the harness detects (via inotify, kqueue, or polling) that a tracked file changed on disk, emit a disembodied tool result:
  - `"[notice] file-mtime.md changed on disk since last read."`
- This runs continuously while the AI session is active — not optional, not stretch goal.

### 4. Scope & edge cases
- Only track files explicitly read by the AI (not the whole filesystem).
- False positives are acceptable (e.g., unrelated `touch`): AI just re-reads. Cheap and safe.
- After a successful AI edit, update the cached mtime+size to the new on-disk values.
- File deleted: if stat fails, treat as changed (fail edit, ask to re-read).
- **Atomic batch failure**: before executing any edits in a batch, check all target files. If any edit would fail the mtime/size check, fail the entire batch before any writes occur, so the AI can revise its plan.

### 5. What we're NOT doing (for now)

- Content hashing (mtime+size covers 99% of cases).
- Diffing old vs. new content server-side.
- Persistent tracking across sessions.
