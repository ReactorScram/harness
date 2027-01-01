use anyhow::{Context as _, Result, bail, ensure};

/// An edit operation as expressed by the LLM. Line numbers refer to the
/// ORIGINAL file and never shift.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", deny_unknown_fields)]
pub(crate) enum Op {
    /// Create the file if it does not exist. No-op otherwise.
    Touch,
    /// Append content after EOF.
    Append { content: String },
    /// Insert content before line 1.
    Prepend { content: String },
    /// Insert content before original `line` in 1..=N, where N is length of file in lines.
    InsertBefore { line: u32, content: String },
    /// Insert content after original `line` in 0..=N, where N is length of file in lines.
    InsertAfter { line: u32, content: String },
    /// Delete original lines start_line..=end_line
    Delete { start_line: u32, end_line: u32 },
    /// Replace original lines start_line..=end_line with content.
    ReplaceRange {
        start_line: u32,
        end_line: u32,
        content: String,
    },
    /// Keep lines 1..=to_line, drop the rest. to_line=0 => empty file.
    Truncate { to_line: u32 },
}

pub(crate) fn edit_string(input: &str, ops: Vec<Op>) -> Result<String> {
    ensure!(input.len() < 1_000_000_000);
    let lines: Vec<&str> = input.lines().collect();

    let chunks = compile(ops, lines.len().try_into()?)?;
    apply_line_shader(&lines, &chunks)
}

/// A chunk of the output. `Old` borrows from the input file; `New` is synthesized by the AI.
#[derive(Debug, Clone, PartialEq)]
enum Chunk {
    /// Selects lines `start..end` from the input.
    Old { start: u32, end: u32 },
    /// Purely synthesized content, split into lines on '\n'.
    New(String),
}

impl From<(u32, u32)> for Chunk {
    fn from((start, end): (u32, u32)) -> Self {
        Self::Old { start, end }
    }
}

impl From<u32> for Chunk {
    fn from(line: u32) -> Self {
        (line, line + 1).into()
    }
}

impl From<String> for Chunk {
    fn from(s: String) -> Self {
        Self::New(s)
    }
}

impl From<&str> for Chunk {
    fn from(s: &str) -> Self {
        Self::New(s.into())
    }
}

/// Apply a shader to the input text. Every emitted line gets exactly one '\n'.
fn apply_line_shader(input_lines: &[&str], chunks: &[Chunk]) -> Result<String> {
    let input_len = input_lines.len();

    let mut output = String::new();
    let mut last_end: u32 = 0;

    for chunk in chunks {
        match chunk {
            Chunk::Old { start, end } => {
                let s = *start;
                let e = *end;

                if s > e {
                    bail!("Old range start ({}) > end ({})", s, e);
                }
                if e as usize > input_len + 1 {
                    bail!(
                        "Old range end ({}) out of bounds (file has {} lines)",
                        e,
                        input_len
                    );
                }
                if s < last_end {
                    // The ranges must be increasing otherwise it's hard to compose different operations in a way that makes sense.
                    bail!("Old ranges must be non-overlapping and increasing");
                }

                for i in s as usize..e as usize {
                    output.push_str(input_lines[i - 1]);
                    output.push('\n');
                }

                last_end = e;
            }
            Chunk::New(content) => {
                if content.is_empty() {
                    // New("") contributes zero lines
                } else {
                    for line in content.lines() {
                        output.push_str(line);
                        output.push('\n');
                    }
                }
            }
        }
    }

    Ok(output)
}

struct ChunkList {
    inner: Vec<Chunk>,
}

impl ChunkList {
    fn new(original_line_count: u32) -> Self {
        Self {
            inner: vec![(1, original_line_count + 1).into()],
        }
    }

    /// Ensures a split before `line` and returns the index you can pass to `self.inner.insert` to insert there.
    fn split_before(&mut self, line: u32) -> Result<usize> {
        let old = std::mem::take(&mut self.inner);
        let mut new_inner = Vec::with_capacity(old.len() + 1);
        let mut split_idx = None;

        for chunk in old {
            match chunk {
                Chunk::New(s) => new_inner.push(Chunk::New(s)),
                Chunk::Old { start, end } => {
                    if line > start && line < end {
                        new_inner.push((start, line).into());
                        // We can set the split index between the two pushes because that's where it will go in the list and it's very easy to read :)
                        split_idx = Some(new_inner.len());
                        new_inner.push((line, end).into());
                    } else {
                        if line == start {
                            split_idx = Some(new_inner.len());
                        }
                        new_inner.push(Chunk::Old { start, end });
                        if line == end {
                            split_idx = Some(new_inner.len());
                        }
                    }
                }
            }
        }

        self.inner = new_inner;
        split_idx.context("Line is out of bounds, can't split")
    }

    fn split_after(&mut self, line: u32) -> Result<usize> {
        self.split_before(line + 1)
    }

    fn apply(&mut self, op: Op) -> Result<()> {
        match op {
            Op::Touch => {}
            Op::Append { content } => self.inner.push(content.into()),
            Op::Prepend { content } => self.inner.insert(0, content.into()),
            Op::InsertBefore { line, content } => {
                let idx = self.split_before(line)?;
                self.inner.insert(idx, content.into());
            }
            Op::InsertAfter { line, content } => {
                let idx = self.split_after(line)?;
                self.inner.insert(idx, content.into());
            }
            Op::Delete {
                start_line,
                end_line,
            } => {
                ensure!(end_line >= start_line);
                let idx = self.split_before(start_line)?;
                let _idx = self.split_after(end_line)?;
                self.inner.remove(idx);
            }
            Op::ReplaceRange {
                start_line,
                end_line,
                content,
            } => {
                ensure!(start_line <= end_line);
                let idx = self.split_before(start_line)?;
                let _idx = self.split_after(end_line)?;
                self.inner.remove(idx);
                self.inner.insert(idx, content.into());
            }
            Op::Truncate { to_line } => {
                if to_line == 0 {
                    self.inner.clear();
                    return Ok(());
                }
                let idx = self.split_after(to_line)?;
                while self.inner.len() > idx {
                    self.inner.pop();
                }
            }
        }
        Ok(())
    }
}

/// Compile edit ops into shader chunks. Pure function; caller does I/O.
fn compile(ops: impl IntoIterator<Item = Op>, original_line_count: u32) -> Result<Vec<Chunk>> {
    // Start with the whole file
    let mut chunks = ChunkList::new(original_line_count);

    // Draw the rest of the owl
    for op in ops.into_iter() {
        chunks.apply(op)?;
    }

    Ok(chunks.inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(input: &str, chunks: &[Chunk]) -> Result<String> {
        let input_lines: Vec<&str> = input.lines().collect();
        apply_line_shader(&input_lines, chunks)
    }

    // ---------- apply_line_shader ----------

    #[test]
    fn append_after_last_old() {
        assert_eq!(
            apply("a\nb\n", &[(1, 3).into(), "c".into()]).unwrap(),
            "a\nb\nc\n"
        );
    }

    #[test]
    fn prepend_before_first_old() {
        assert_eq!(
            apply("a\nb\n", &["z".into(), (1, 3).into()]).unwrap(),
            "z\na\nb\n"
        );
    }

    #[test]
    fn delete_line_by_omitting_old() {
        // Keep line 1, drop line 2, keep line 3.
        assert_eq!(apply("a\nb\nc\n", &[1.into(), 3.into()]).unwrap(), "a\nc\n");
    }

    #[test]
    fn insert_before_line_n() {
        // New content before line 2.
        assert_eq!(
            apply("a\nb\n", &[1.into(), "X".into(), 2.into()]).unwrap(),
            "a\nX\nb\n"
        );
    }

    #[test]
    fn multi_insert_no_shifting_q6() {
        // "A" before line 2 and "B" before line 4 in one call. Original line
        // numbers must NOT shift between ops.
        let input = "l1\nl2\nl3\nl4\n";
        let chunks = [1.into(), "A".into(), 2.into(), "B".into(), (3, 5).into()];
        assert_eq!(apply(input, &chunks).unwrap(), "l1\nA\nl2\nB\nl3\nl4\n");
    }

    #[test]
    fn empty_input_new_only() {
        assert_eq!(apply("", &["x\ny".into()]).unwrap(), "x\ny\n");
    }

    #[test]
    fn empty_new_content_emits_zero_lines() {
        // New("") contributes no lines, per our rule.
        assert_eq!(apply("a\n", &[1.into(), "".into()]).unwrap(), "a\n");
    }

    #[test]
    fn replace_range() {
        assert_eq!(
            apply("a\nb\nc\n", &[1.into(), "R1\nR2".into(), 3.into(),]).unwrap(),
            "a\nR1\nR2\nc\n"
        );
    }

    #[test]
    fn truncate_via_old() {
        // Truncate to 2 lines = keep 1..3, drop rest.
        assert_eq!(apply("a\nb\nc\n", &[(1, 3).into()]).unwrap(), "a\nb\n");
    }

    #[test]
    fn truncate_to_zero_yields_empty() {
        assert_eq!(apply("a\nb\n", &[]).unwrap(), "");
    }

    // --- apply_line_shader validation (the strict Old safety net) ---

    #[test]
    fn old_range_start_after_end_errors() {
        assert!(apply("a\nb\n", &[(2, 1).into()]).is_err());
    }

    #[test]
    fn old_range_out_of_bounds_errors() {
        assert!(apply("a\nb\n", &[(1, 4).into()]).is_err());
    }

    #[test]
    fn old_ranges_not_increasing() {
        assert!(apply("a\nb\n", &[2.into(), 1.into()]).is_err());
    }

    #[test]
    fn old_ranges_overlapping() {
        assert!(apply("a\nb\nc\n", &[(1, 3).into(), (2, 2).into()]).is_err());
    }

    // ---------- compile_edit_file_ops ----------

    #[test]
    fn compile_append() {
        assert_eq!(
            compile(
                [Op::Append {
                    content: "c".into()
                }],
                2
            )
            .unwrap(),
            [(1, 3).into(), "c".into()]
        );
    }

    #[test]
    fn compile_prepend() {
        assert_eq!(
            compile(
                [Op::Prepend {
                    content: "z".into()
                }],
                2
            )
            .unwrap(),
            ["z".into(), (1, 3).into()]
        );
    }

    #[test]
    fn compile_insert_before() {
        assert!(
            compile(
                [Op::InsertBefore {
                    line: 0,
                    content: "x".into()
                }],
                2
            )
            .is_err()
        );
        assert_eq!(
            compile(
                [Op::InsertBefore {
                    line: 1,
                    content: "x".into()
                }],
                2
            )
            .unwrap(),
            ["x".into(), (1, 3).into()]
        );
    }

    #[test]
    fn compile_insert_before_line_n() {
        assert_eq!(
            compile(
                [Op::InsertBefore {
                    line: 2,
                    content: "x".into()
                }],
                3
            )
            .unwrap(),
            [1.into(), "x".into(), (2, 4).into()]
        );
    }

    #[test]
    fn compile_insert_after() {
        assert_eq!(
            compile(
                [Op::InsertAfter {
                    line: 2,
                    content: "x".into()
                }],
                3
            )
            .unwrap(),
            [(1, 3).into(), "x".into(), 3.into()]
        );
    }

    #[test]
    fn compile_delete() {
        // Delete line 2 of 3 -> keep 1, keep 3.
        assert_eq!(
            compile(
                [Op::Delete {
                    start_line: 2,
                    end_line: 2
                }],
                3
            )
            .unwrap(),
            [1.into(), 3.into()]
        );
    }

    #[test]
    fn compile_replace_range() {
        assert_eq!(
            compile(
                [Op::ReplaceRange {
                    start_line: 2,
                    end_line: 3,
                    content: "R".into()
                }],
                4
            )
            .unwrap(),
            [1.into(), "R".into(), 4.into()]
        );
    }

    #[test]
    fn compile_truncate() {
        assert_eq!(compile([Op::Truncate { to_line: 0 }], 3).unwrap(), []);
        assert_eq!(
            compile([Op::Truncate { to_line: 1 }], 3).unwrap(),
            [(1, 2).into()]
        );
        assert_eq!(
            compile([Op::Truncate { to_line: 2 }], 3).unwrap(),
            [(1, 3).into()]
        );
        assert_eq!(
            compile([Op::Truncate { to_line: 3 }], 3).unwrap(),
            [(1, 4).into()]
        );
        assert!(compile([Op::Truncate { to_line: 4 }], 3).is_err());
    }

    #[test]
    fn compile_touch_alone_on_existing_file_is_noop() {
        // Touch is handled by the caller; compile should ignore it.
        assert_eq!(compile([Op::Touch], 3).unwrap(), [(1, 4).into()]);
    }

    #[test]
    fn compile_multi_ops_preserves_original_line_numbers() {
        // Q6: "A" before line 2, "B" before line 4, in one call.
        let ops = [
            Op::InsertBefore {
                line: 2,
                content: "A".into(),
            },
            Op::InsertBefore {
                line: 4,
                content: "B".into(),
            },
        ];
        assert_eq!(
            compile(ops, 6).unwrap(),
            [
                1.into(),
                "A".into(),
                (2, 4).into(),
                "B".into(),
                (4, 7).into(),
            ]
        );
    }

    // --- compile validation ---

    #[test]
    fn compile_insert_before_out_of_bounds_errors() {
        assert!(
            compile(
                [Op::InsertBefore {
                    line: 5,
                    content: "x".into()
                }],
                3
            )
            .is_err()
        );
    }

    #[test]
    fn compile_insert_after_zero() {
        assert_eq!(
            compile(
                [Op::InsertAfter {
                    line: 0,
                    content: "x".into()
                }],
                3
            )
            .unwrap(),
            vec!["x".into(), (1, 4).into()]
        );
    }

    #[test]
    fn compile_delete_zero_errors() {
        assert!(
            compile(
                [Op::Delete {
                    start_line: 0,
                    end_line: 1
                }],
                3
            )
            .is_err()
        );
    }

    #[test]
    fn compile_delete_out_of_bounds_errors() {
        assert!(
            compile(
                [Op::Delete {
                    start_line: 4,
                    end_line: 4
                }],
                3
            )
            .is_err()
        );
    }

    #[test]
    fn compile_replace_range_start_after_end_errors() {
        assert!(
            compile(
                [Op::ReplaceRange {
                    start_line: 3,
                    end_line: 2,
                    content: "x".into()
                }],
                4
            )
            .is_err()
        );
    }

    #[test]
    fn compile_replace_range_out_of_bounds_errors() {
        assert!(
            compile(
                [Op::ReplaceRange {
                    start_line: 1,
                    end_line: 5,
                    content: "x".into()
                }],
                4
            )
            .is_err()
        );
    }

    #[test]
    fn compile_truncate_out_of_bounds_errors() {
        assert!(compile([Op::Truncate { to_line: 4 }], 3).is_err());
    }

    #[test]
    fn split_list() {
        let mut chunks = ChunkList::new(3);
        assert!(chunks.split_before(0).is_err());

        assert_eq!(chunks.split_before(1).unwrap(), 0);

        assert_eq!(chunks.split_before(2).unwrap(), 1);
        assert_eq!(chunks.inner, vec![(1, 2).into(), (2, 4).into()]);

        let mut chunks = ChunkList::new(3);
        assert_eq!(chunks.split_before(3).unwrap(), 1);
        assert_eq!(chunks.inner, vec![(1, 3).into(), (3, 4).into()]);

        let mut chunks = ChunkList::new(3);
        assert_eq!(chunks.split_before(4).unwrap(), 1);
        assert_eq!(chunks.inner, vec![(1, 4).into()]);

        let mut chunks = ChunkList::new(3);
        assert_eq!(chunks.split_after(0).unwrap(), 0);
        assert_eq!(chunks.inner, vec![(1, 4).into()]);
    }
}
