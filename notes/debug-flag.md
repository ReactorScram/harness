# Debug flag for capturing failed tool calls

## Root cause analysis of the `edit_lines` "unknown field `path`" bug

After reviewing the notes in `notes/edit-bug.md` and the `edit_lines` schema, the likely cause is **not** a harness or serde bug — it's the AI making inconsistent formatting mistakes.

### What happened

The `edit_lines` schema requires two top-level fields: `path` (string) and `ops` (array of operations, each having a `type` discriminant). The error message `unknown field 'path', expected 'content'` is consistent with a payload that was malformed at the top level — `path` was missing or misnested, and serde was correctly rejecting it.

The intermittent behavior is just LLM non-determinism: sometimes the model produces the correct `{path, ops}` shape, and sometimes it drops `path`, nests it incorrectly, or sends a payload matching only a partial schema (e.g., just `{content}`). The previous session misinterpreted this as a harness bug because no obvious pattern was found — but the pattern was simply "the model's variable adherence to the schema."

### Why the error message is misleading

`"unknown field 'path', expected 'content'"` looks like a schema-resolution bug. But it's serde correctly reporting that the submitted payload didn't match any expected variant. The "expected `content`" part likely means the payload resembled an op object (where `content` is valid) rather than the top-level schema (where `path` is valid) — or `path` was simply absent.

### Proposed debug flag design

Regardless of root cause, a debug capture flag is worth having to confirm this and catch any real harness issues:

**Flag:** Env var `HARNESS_DEBUG=1` (or `--debug` CLI flag).

**Output:** Append-only JSONL at `.debug/tool-calls.jsonl`, one JSON object per failed call:

```json
{"ts": "2025-01-15T12:00:00Z", "tool": "edit_lines", "input": {"path": "foo.rs", "ops": [...]}, "error": "unknown field `path`, expected `content`", "attempt": 1, "session": "abc123"}
```

**What to capture:**
- Timestamp (UTC, ISO 8601)
- Tool name
- Full input payload (serialized as the harness received it)
- Error message (if any)
- Attempt number within the session
- Session ID
- Optionally: which schema variant the validator resolved to (if the harness can expose this)

**Benefits:**
- Confirms or rules out the "AI formatting mistake" hypothesis with hard data
- Catches any real harness/schema bugs that might also exist
- Makes the "non-deterministic" pattern greppable and analyzable after the fact
- Minimal overhead: only writes on failure, not on success


---

## Implementation plan

Based on codebase review, here's how to wire this up:

### 1. New module: `src/debug_log.rs`

A small module with:
- A `DebugLog` struct that holds an optional session ID (e.g. generated from a random prefix or timestamp)
- A `log_failure(&self, tool: &str, input: &serde_json::Value, error: &str, attempt: u32)` method
- Writes one JSON line per failure to `.debug/tool-calls.jsonl` (creates dir if needed)
- Uses `jiff` (already in Cargo.toml) for ISO 8601 UTC timestamps
- Uses `serde_json` to serialize the entry
- No-ops gracefully if the file can't be created

### 2. CLI flag in `src/main.rs`

- Add `#[arg(long)] debug: bool` to `RunCli`
- Also check env var `HARNESS_DEBUG` (e.g. `std::env::var("HARNESS_DEBUG").is_ok_and(|v| v == "1")`)
- If enabled, construct a `DebugLog` and pass it into `ToolSpace`

### 3. Hook in `src/tools.rs`

- Add a `debug_log: Option<DebugLog>` field to `ToolSpace`
- In `handle_call` (line 312), after `dispatch_tool` returns:
  - If it's an `Err`, call `self.debug_log.log_failure(name, &args, &e.to_string(), attempt)`
  - `attempt` can be tracked with an `AtomicU32` counter on `ToolSpace`
- The raw `args: serde_json::Value` is already available at the call site (line 315)

### 4. Output format

Each line in `.debug/tool-calls.jsonl`:
```json
{"ts":"2025-01-15T12:00:00Z","tool":"edit_lines","input":{...},"error":"unknown field `path`, expected `content`","attempt":1,"session":"abc123"}
```

### 5. Files to create/modify

| File | Action |
|------|--------|
| `src/debug_log.rs` | **Create** — new module |
| `src/main.rs` | Modify — add `mod debug_log;`, add `--debug` flag, wire into `ToolSpace` |
| `src/tools.rs` | Modify — add `DebugLog` field to `ToolSpace`, log in `handle_call` |
| `.gitignore` | Add `.debug/` |

### 6. Dependencies

No new crates needed. Already have:
- `jiff` — timestamps
- `serde_json` — serialization
- `anyhow` — error handling
