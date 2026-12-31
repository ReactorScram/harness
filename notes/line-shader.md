# Spec: `edit_file` tool for `src/tools.rs`

## Goal
New `edit_file` tool, more intuitive for LLMs than existing `edit_lines`. Frontend/backend split.

## Backend: line shaders (TDD — write tests first, they won't compile until types exist)

```rust
#[derive(Debug, Clone, PartialEq)]
enum ShaderChunk {
    /// Original-file lines, 1-indexed INCLUSIVE. None = start/end of file.
    Old { start: Option<u32>, end: Option<u32> },
    /// Purely synthesized content.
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
    InsertBefore { line: u32, content: String }, // content before original line N (1-indexed)
    InsertAfter { line: u32, content: String },  // content after original line N (line 0 = before line 1)
    Delete { line: u32 },            // delete 1 original line
    ReplaceRange { start_line: u32, end_line: u32, content: String },
    Truncate { to_line: u32 },        // keep lines 1..=to_line, drop the rest; to_line=0 => empty file
}
```

- `fn compile_edit_file_ops(ops: &[EditOp], original_line_count: u32) -> Result<Vec<ShaderChunk>>` — **pure** (takes line count as arg; caller does I/O). Testable without the filesystem.
- **Touch rules:** Touch on a missing file = treat input as `""` (create-if-missing). Touch on an existing file = no-op (never overwrite/truncate). Duplicate Touch ops = no-op. Touch alongside other ops is fine — other ops apply to the file as it exists (or empty string, if creating).
- All line numbers in ops are **original** (never shift) — the LLM's core win vs `edit_lines`.
- Compile each op to chunks in order; ops are emitted in call order.
- **Compile-time validation (clear, per-op errors):** every line number in-bounds for the file being edited — 1..=N for `Delete`/`InsertBefore`/`InsertAfter`, 1<=start_line<=end_line<=N for `ReplaceRange`, 0<=to_line<=N for `Truncate` (0 = empty file). Out-of-bounds = hard error (no silent clamping; existing `edit_lines` clamps, don't). The backend's strict `Old` check still applies as a safety net, but compile catches the common mistakes with better messages.
- **Newline rule:** output = every emitted line terminated by exactly one `\n`, including the last (POSIX text file). A trailing `\n` on input never produces a phantom empty line. No way to produce a file without a trailing newline; if that ever matters, add an op then.

## Filesystem layer

- `fn edit_file(args: EditFileParams) -> Result<String>`: read file (empty string if missing + `Touch`), compile, apply, write back. Reuse `read_file`. Note existing `edit_lines` FIXMEs (create-if-missing, atomic rename) — do them right here.

## Wiring (follow `edit_lines` pattern exactly)

1. `EditFileParams { path: String, ops: Vec<EditOp> }` derives `Deserialize, schemars::JsonSchema`
2. Register in `all_tools()` with a description emphasizing: one call, multiple ops, original line numbers
3. Add to `enable_disk_write()` list (line ~287)
4. Dispatch arm in `dispatch_tool()` (line ~302)

## Tests

**Backend** (in `mod tests`): append, delete-line, replace-range, prepend, multi-insert-no-shifting (Q6 from `notes/tool-tests.md`: "A" before line 2, "B" before line 4 in one call — proves no shifting), empty input + `New`-only, plus validation-failure tests (start>end, out-of-bounds, overlapping `Old`).

**Frontend**: one test per `EditOp` variant asserting the exact `Vec<ShaderChunk>` produced — these are the human-readable ones.
