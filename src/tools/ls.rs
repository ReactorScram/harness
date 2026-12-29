//! A very fancy `ls` dir listing tool for LLMs to enjoy

use anyhow::{Context as _, Result};
use std::cmp::{Ord as _, min};
use std::io::Read as _;
use std::os::unix::fs::MetadataExt;
use strict_path::StrictPath;

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct Params {
    pub(crate) path: Option<String>,
    /// Start results after this filename, lexicographically, for cursor pagination
    pub(crate) after: Option<String>,
}

fn first_line_with_limit(s: &str, max: usize) -> &str {
    let s = &s[0..min(max, s.len())];
    s.lines().next().unwrap_or("")
}

fn fancy_info(buf: &[u8]) -> (String, String) {
    let Ok(s) = str::from_utf8(buf) else {
        return ("(Not UTF-8)".to_string(), "(Not UTF-8)".to_string());
    };
    let lines = s.chars().filter(|c| *c == '\n').count().to_string();
    let preview = first_line_with_limit(s, 80).to_string();
    (lines, preview)
}

fn entry_info(entry: &StrictPath, preview: bool) -> Result<String> {
    let name = entry
        .strictpath_file_name()
        .context("entry.strictpath_file_name() failed")?;

    let name = name.to_str().unwrap_or("Not UTF-8");

    let preview = if name.starts_with(".") {
        false
    } else {
        preview
    };

    let size = entry.metadata().context("entry.metadata() failed")?.size();
    let human_size = humansize::format_size(size, humansize::DECIMAL);

    if !preview {
        return Ok(if entry.is_dir() {
            format!("{name}    (dir)")
        } else {
            format!("{name}    {human_size}")
        });
    }

    Ok(if entry.is_dir() {
        let dir = entry.strict_read_dir()?;
        let mut entry_names = Vec::with_capacity(4);
        let mut entry_count = 0;
        // FIXME: Sort subdir entries here, no rush
        for (i, entry) in dir.enumerate() {
            let entry = entry?;
            if i < 4 {
                let name = entry.strictpath_file_name().context("Entry has no name?")?;
                let name = name.to_str().unwrap_or("(Not UTF-8)").to_string();
                entry_names.push(name);
            }
            entry_count += 1;
        }
        let entries = entry_count.to_string();
        let preview = entry_names.join(", ");
        format!("{name}    (dir)    {entries}    {preview}")
    } else {
        if size < 65_536 {
            // FIXME: TOCTOU here but who cares
            let buf = entry.read()?;
            let (lines, preview) = fancy_info(&buf);
            format!("{name}    {human_size}    {lines}    {preview}")
        } else {
            let mut f = entry.open_file()?;
            let mut buf = vec![0u8; 80];
            let num_bytes = f.read(&mut buf)?;
            let buf = &buf[0..num_bytes];
            let (_not_lines, preview) = fancy_info(buf);
            format!("{name}    {human_size}    (BIG)    {preview}")
        }
    })
}

pub(crate) fn call(args: Params) -> Result<String> {
    let path = args.path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let dir = path.strict_read_dir()?;

    let max_previews = 20;
    let max_entries = 40;

    let mut entries = vec![];
    for path in dir {
        let path = path?;
        entries.push(path);
    }
    entries.sort_by(|a, b| {
        (a.is_file(), a.strictpath_file_name()).cmp(&(b.is_file(), b.strictpath_file_name()))
    });

    let start_idx = if let Some(after) = args.after {
        let pivot = entries.binary_search_by(|entry| {
            entry
                .strictpath_file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .cmp(&after)
        });
        match pivot {
            // If we got an exact match, start after it
            Ok(i) => i + 1,
            // If we got no match, start where it would have been
            Err(i) => i,
        }
    } else {
        0
    };
    let entries = &entries[start_idx..];

    let mut output = String::new();
    let entries = if entries.len() > max_entries {
        output.push_str(&format!("// Showing {max_entries} of {}\n", entries.len()));
        &entries[0..max_entries]
    } else {
        &entries
    };

    output.push_str("name    size    lines/entries    preview\n----\n");

    let preview_cutoff = min(max_previews, entries.len());

    for entry in &entries[0..preview_cutoff] {
        output.push_str(&entry_info(entry, true).context("entry_info with preview failed")?);
        output.push('\n');
    }
    for entry in &entries[preview_cutoff..] {
        output.push_str(&entry_info(entry, false).context("entry_info without preview failed")?);
        output.push('\n');
    }
    Ok(output)
}
