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
