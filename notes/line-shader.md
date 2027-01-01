# Spec: `edit_file` tool for `src/tools.rs`

## Goal
New `edit_file` tool, more intuitive for LLMs than existing `edit_lines`. Frontend/backend split. Goes into `src/tools/edit.rs`.

## Progress

- [x] Types, fn signatures
- [x] Failing tests
- [ ] fn implementations
- [ ] Integrate and replace the old edit_lines tool

## Decisions (log)
- **Newline splitting** (`split_new_content`): split on `\n`, drop the final empty piece only if content ends with `\n`. `"a"`→1 line, `"a\n"`→1 line, `"a\n\n"`→2 lines (`"a"`, `""`), `""`→0 lines. This is exactly `str::lines()` semantics. Empty `New` content emits zero lines.
- **`InsertAfter` rejects line=0** (must be 1..=N). `InsertBefore` allows 0 (= before line 1). `Truncate` allows 0 (= empty file).

## Backend: line shaders (TDD — write tests first, they won't compile until types exist)

```rust
#[derive(Debug, Clone, PartialEq)]
enum ShaderChunk {
    /// Original-file lines, 1-indexed INCLUSIVE. None = start/end of file.
    Old { start: Option<u32>, end: Option<u32> },
    /// New appended / prepended / inserted content, split into lines on '\n'.
    New(String),
}
```

- Chunks emit **in order**; output = concatenation. Deletion = omitting an `Old`. Prepend = `New` before first `Old`. Append = `New` after last `Old`. Insert-before-line-N = `New` then `Old`. Chunk order does all the work — no position field, no `before_new`.
- `fn apply_line_shader(input: &str, chunks: &[ShaderChunk]) -> Result<String>`
- Keep is strict: all `Old` ranges must be non-empty, in-bounds, strictly increasing, non-overlapping → else `bail!`
- Straight-through loop, one `\n` per emitted line, no arithmetic beyond validation. Low cyclomatic complexity by design.

## Frontend: pure function, no I/O

```rust
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "type")]
pub(crate) enum EditOp {
    Touch,                          // create-if-missing (handled by caller, not shader)
    Append { content: String },      // content after EOF
    Prepend { content: String },     // content before line 1
    InsertBefore { line: u32, content: String }, // content before original line N
    InsertAfter { line: u32, content: String },  // content after original line N
    Delete { line: u32 },            // delete 1 original line
    ReplaceRange { start_line: u32, end_line: u32, content: String },
    Truncate { to_line: u32 },        // keep lines 1..=to_line, drop the rest; to_line=0 => empty file
}
```

- `fn compile_edit_file_ops(ops: &[EditOp], original_line_count: u32) -> Result<Vec<ShaderChunk>>` — **pure** (takes line count as arg; caller does I/O). Testable without the filesystem.
- **Touch rules:** Touch on a missing file = treat input as `""` (create-if-missing). Touch on an existing file = no-op (never overwrite/truncate). Duplicate Touch ops = no-op. Touch alongside other ops is fine — other ops apply to the file as it exists (or empty string, if creating).
- All line numbers in ops are **original** (never shift) — the LLM's core win vs `edit_lines`.
- Compile each op to chunks in order; ops are emitted in call order.
- **Compile-time validation (clear, per-op errors):** `InsertBefore` allows 0..=N (0 = before line 1), `InsertAfter` requires 1..=N, `Delete` requires 1..=N, `ReplaceRange` requires 1<=start_line<=end_line<=N, `Truncate` allows 0..=N (0 = empty file). Out-of-bounds = hard error naming the valid range. The backend's strict `Old` check still applies as a safety net.
- **Newline rule:** output = every emitted line terminated by exactly one `\n`, including the last (POSIX text file). A trailing `\n` on input never produces a phantom empty line. No way to produce a file without a trailing newline; if that ever matters, add an op then.
- **Newline rule (refined):** `New(content)` is split on `\n` via the single `split_new_content` helper: split on `\n`, then drop the final empty piece **only if** content ends with `\n`. So `"a"` → 1 line, `"a\n"` → 1 line, `"a\n\n"` → 2 lines (`"a"`, `""`), `""` → 0 lines. This is exactly `str::lines()` semantics. Empty `New` content emits zero lines.

## Filesystem layer

- `fn edit_file(args: EditFileParams) -> Result<String>`: read file (empty string if missing + `Touch`), compile, apply, write back. Reuse `read_file`. Note existing `edit_lines` FIXMEs (create-if-missing, atomic rename) — do them right here.

## Wiring (follow `edit_lines` pattern exactly)

1. `EditFileParams { path: String, ops: Vec<EditOp> }` derives `Deserialize, schemars::JsonSchema`
2. Register in `all_tools()` with a description emphasizing: one call, multiple ops, original line numbers
3. Add to `enable_disk_write()` list (line ~287)
4. Dispatch arm in `dispatch_tool()` (line ~302)

## Tests

**Backend** (in `mod tests`): append, delete-line, replace-range, prepend, multi-insert-no-shifting ("A" before line 2, "B" before line 4 in one call — proves no shifting), empty input + `New`-only, plus validation-failure tests (start>end, out-of-bounds, overlapping `Old`, `InsertAfter` line=0).

**Frontend**: one test per `EditOp` variant asserting the exact `Vec<ShaderChunk>` produced — these are the human-readable ones.
