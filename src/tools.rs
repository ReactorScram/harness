//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine;
use ollama_rs::generation::{
    chat::ChatMessage,
    images::Image,
    tools::{Parameters, ToolCall, ToolInfo},
};
use std::collections::BTreeMap;
use std::time::Duration;
use std::{cmp::Ord as _, io::Read as _};
use strict_path::StrictPath;

pub(crate) mod edit;
pub(crate) mod ls;

fn host_allowed(host: &str) -> bool {
    matches!(
        host,
        "docs.rs" | "crates.io" | "rust-lang.org" | "wikipedia.org" | "en.wikipedia.org"
    )
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct EditLinesParams {
    path: String,
    /// 1-indexed line to start at
    start_line: u32,
    /// Number of lines to delete and replace with new content
    delete_count: u32,
    /// The replacement text. If delete_count is 0, this text is inserted before start_line.
    new_content: String,
}

fn edit_lines_string(s: &str, args: &EditLinesParams) -> Result<String> {
    let lines: Vec<&str> = s.lines().collect();

    let start = args.start_line.saturating_sub(1) as usize;
    if start > lines.len() {
        bail!("Start line is beyond EOF");
    }
    let end = std::cmp::min(start + args.delete_count as usize, lines.len());

    let mut output = String::new();
    for line in &lines[0..start] {
        output.push_str(line);
        output.push('\n');
    }
    output.push_str(&args.new_content);
    if !args.new_content.ends_with("\n") && !args.new_content.is_empty() {
        output.push('\n');
    }
    for line in &lines[end..] {
        output.push_str(line);
        output.push('\n');
    }
    Ok(output)
}

/// Reads up to a maximum numbers of bytes from a file into RAM
fn read_bytes_limited(path: &str, limit: usize) -> Result<(StrictPath, Vec<u8>)> {
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(path)?;
    // There's a risk of TOCTOU here, so this is not the only size check.
    let len = path.metadata()?.len();
    if len > limit as u64 {
        bail!("File is too big: {len} > {limit}");
    }
    let mut f = path.open_file()?;
    let mut output = vec![];

    let block_size = 65_536;

    loop {
        let bytes_remaining = std::cmp::min(limit - output.len(), block_size);
        if bytes_remaining == 0 {
            break;
        }
        let mut buf = vec![0u8; bytes_remaining];
        let num_bytes = f.read(&mut buf)?;
        if num_bytes == 0 {
            break;
        }
        buf.resize(num_bytes, 0);
        output.append(&mut buf);
    }

    Ok((path, output))
}

/// Reads a UTF-8 file and returns the StrictPath in case you need to write it back
fn read_file(path: &str) -> Result<(StrictPath, String)> {
    let (path, bytes) = read_bytes_limited(path, 2 * 1024 * 1024)?;
    let s = String::from_utf8(bytes)?;
    Ok((path, s))
}

fn edit_lines(args: &EditLinesParams) -> Result<String> {
    // FIXME: edit_lines should create the file if it doesn't exist.
    let (path, s) = read_file(&args.path)?;

    let output = edit_lines_string(&s, args)?;

    // FIXME: Use atomic rename trick
    path.write(output)?;
    Ok("Success".to_string())
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct FetchParams {
    url: String,
}
async fn fetch(url: String) -> Result<String> {
    let parsed = reqwest::Url::parse(&url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("url has not host"))?;

    if !host_allowed(host) {
        bail!("Host {host} is not allowed");
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(format!(
            "ReactorScram_harness/{} (+https://github.com/ReactorScram/harness)",
            env!("CARGO_PKG_VERSION")
        ))
        .build()?;

    let resp = client.get(parsed).send().await?;

    let s = resp.text().await?;
    if s.len() > 20_000 {
        bail!("Response is too big");
    }
    eprintln!("Fetched {} bytes", s.len());

    Ok(s)
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct GrepParams {
    /// Defaults to false
    ignore_case: Option<bool>,
    /// Needle to search for, e.g. "async fn"
    pattern: String,
    /// One file to search, e.g. "src/main.rs". Directories like "src" will fail.
    path: String,
}

fn grep_string(args: &GrepParams, s: &str) -> Result<String> {
    let ignore_case = args.ignore_case.unwrap_or(false);
    let re = regex::RegexBuilder::new(&args.pattern)
        .case_insensitive(ignore_case)
        .build()?;

    let mut output = String::new();
    for (i, line) in s.lines().enumerate() {
        if re.is_match(line) {
            output.push_str(&format!("{}:{}\n", i + 1, line));
        }
    }
    Ok(output)
}

fn grep(args: &GrepParams) -> Result<String> {
    let (_path, s) = read_file(&args.path)?;
    grep_string(args, &s)
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct ReadParams {
    path: String,
    /// Purpose of the read, e.g. "Reading start of file" or "Looking at $function" or "Looking at $test". To understand the full file structure, use 'grep' instead.
    purpose: String,
    /// 1-indexed line to start at
    start_line: u32,
    /// 1-indexed line to end on (inclusive). Stop and check with the user before reading a whole file. Your CPU inference is too slow and your context is too small for files over 100 lines.
    end_line: u32,
    /// Defaults to true
    include_line_numbers: Option<bool>,
}

fn read_lines_string(args: &ReadParams, s: &str) -> Result<String> {
    let lines: Vec<&str> = s.lines().collect();

    let start = (args.start_line as usize)
        .saturating_sub(1)
        .min(lines.len());
    let end = (args.end_line as usize)
        .saturating_sub(1)
        .min(lines.len() - 1);
    let slice = &lines[start as usize..=end];

    let mut output = format!("# {}..={} of {} lines\n", start + 1, end + 1, lines.len());

    let include_line_numbers = args.include_line_numbers.unwrap_or(true);

    if include_line_numbers {
        // Figure out the padding
        let width = end.to_string().len();
        for (i, line) in slice.iter().enumerate() {
            output.push_str(&format!("{:>width$} | {}\n", start as usize + i + 1, line));
        }
    } else {
        for line in slice {
            output.push_str(line);
            output.push('\n');
        }
    }
    Ok(output)
}

pub(crate) fn read(args: &ReadParams) -> Result<ChatMessage> {
    let path = &args.path;
    let file_is_probably_image = path.ends_with(".jpg")
        || path.ends_with(".jpeg")
        || path.ends_with(".bmp")
        || path.ends_with(".png")
        || path.ends_with(".gif")
        || path.ends_with(".webp")
        || path.ends_with(".avif");

    if file_is_probably_image {
        let (_, bytes) = read_bytes_limited(path, 4 * 1024 * 1024)?;
        let b64 = base64::prelude::BASE64_STANDARD.encode(&bytes);
        Ok(ChatMessage::tool("Image".to_string()).add_image(Image::from_base64(b64)))
    } else {
        let (_path, s) = read_file(&args.path)?;
        if args.end_line.saturating_sub(args.start_line) + 1 > 100 {
            return Ok(ChatMessage::tool(
                "[read_lines] Refused: requested too many lines. Use grep first, then read <= 100 lines.".into(),
            ));
        }
        let output = read_lines_string(args, &s)?;
        Ok(ChatMessage::tool(output))
    }
}

fn info<P: Parameters>(name: &str, description: &str) -> ToolInfo {
    let mut settings = schemars::generate::SchemaSettings::draft07();
    settings.inline_subschemas = true;
    let generator = settings.into_generator();

    let parameters = generator.into_root_schema_for::<P>();

    ToolInfo {
        tool_type: ollama_rs::generation::tools::ToolType::Function,
        function: ollama_rs::generation::tools::ToolFunctionInfo {
            name: name.to_string(),
            description: description.to_string(),
            parameters,
        },
    }
}

#[derive(Default)]
pub(crate) struct ToolSpace {
    tools: BTreeMap<String, ToolInfo>,
}

fn all_tools() -> BTreeMap<String, ToolInfo> {
    [
        info::<EditLinesParams>(
            "edit_lines",
            "Edit a text file by deleting $delete_count lines, then inserting $new_content. Cannot create new files due to a known bug.",
        ),
        info::<FetchParams>("fetch", "Web fetch"),
        info::<GrepParams>("grep", "Searches a single file using regexes. Try 'fn |mod' for `.rs` files. Use grep before read_lines"),
        info::<ls::Params>("ls", "List dir entries"),
        info::<ReadParams>("read_lines", "Reads a file and reports total line count. This can read images up to 4 MiB. For text files, use grep first."),
    ]
    .into_iter()
    .map(|i| (i.function.name.clone(), i))
    .collect()
}

impl ToolSpace {
    pub(crate) fn enable_web(&mut self) {
        let all_tools = all_tools();
        for name in ["fetch"] {
            self.tools
                .insert(name.into(), all_tools.get(name).unwrap().clone());
        }
    }

    pub(crate) fn enable_disk_read(&mut self) {
        let all_tools = all_tools();
        for name in ["grep", "ls", "read_lines"] {
            self.tools
                .insert(name.into(), all_tools.get(name).unwrap().clone());
        }
    }

    pub(crate) fn enable_disk_write(&mut self) {
        let all_tools = all_tools();
        for name in ["edit_lines"] {
            self.tools
                .insert(name.into(), all_tools.get(name).unwrap().clone());
        }
    }

    async fn fetch(&mut self, params: FetchParams) -> Result<String> {
        fetch(params.url).await
        // FIXME: Store into blob storage and return a key here
    }

    async fn dispatch_tool(&mut self, name: &str, args: serde_json::Value) -> Result<ChatMessage> {
        if !self.tools.contains_key(name) {
            bail!("Tool {name} does not exist or is not allowed in current mode, error_752878880");
        }
        match name {
            "edit_lines" => {
                let args = serde_json::from_value(args)?;
                Ok(ChatMessage::tool(edit_lines(&args)?))
            }
            "fetch" => {
                let args = serde_json::from_value(args)?;
                Ok(ChatMessage::tool(self.fetch(args).await?))
            }
            "grep" => {
                // FIXME: Disable common tools if no mode is enabled
                let args = serde_json::from_value(args)?;
                Ok(ChatMessage::tool(grep(&args)?))
            }
            "ls" => {
                let args = serde_json::from_value(args)?;
                Ok(ChatMessage::tool(ls::call(args)?))
            }
            "read_lines" => {
                let args = serde_json::from_value(args)?;
                read(&args)
            }
            _ => bail!("Impossible invalid tool name {name}, error_935822653"),
        }
    }

    pub(crate) fn tool_list(&self) -> Vec<ToolInfo> {
        self.tools.values().cloned().collect()
    }

    pub(crate) async fn handle_call(&mut self, call: &ToolCall) -> Result<ChatMessage> {
        let id = call.id.as_ref().context("Missing tool call ID")?;
        let name = call.function.name.as_str();
        let args = call.function.arguments.clone();

        let result = self.dispatch_tool(name, args).await;
        let msg = match result {
            Ok(s) => s,
            Err(e) => ChatMessage::tool(e.to_string()),
        };
        let msg = msg.with_tool_call_id(id).with_tool_name(name);
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn test_dispatch() {
        let mut space = ToolSpace::default();
        space.enable_disk_read();

        let result = space.dispatch_tool("nonsense_tool", json! {()}).await;
        assert!(result.is_err());

        let output = space
            .dispatch_tool(
                "grep",
                json! {{"pattern": "\\[dependencies\\]", "path": "Cargo.toml"}},
            )
            .await
            .unwrap();
        assert_eq!(output.content, "7:[dependencies]\n");

        let output = space
            .dispatch_tool(
                "read_lines",
                json! {{
                    "path": "Cargo.toml",
                    "purpose": "Unit test :V",
                    "start_line": 1,
                    "end_line": 1,
                }},
            )
            .await
            .unwrap();
        assert_eq!(output.content, "# 1..=1 of 21 lines\n1 | [package]\n");
    }

    #[test]
    fn test_ls() {
        assert!(
            !ls::call(ls::Params {
                path: None,
                after: None
            })
            .unwrap()
            .is_empty()
        );
    }

    #[test]
    fn test_edit_lines() {
        // Delete 1 line

        let input = "line 1\nline 2\nline 3\n";
        let args = EditLinesParams {
            path: "".into(),
            start_line: 2,
            delete_count: 1,
            new_content: "".to_string(),
        };
        let actual = edit_lines_string(input, &args).unwrap();
        let expected = "line 1\nline 3\n";

        assert_eq!(actual, expected);

        // Insert 1 line

        let input = "line 1\nline 2\n";
        let args = EditLinesParams {
            path: "".into(),
            start_line: 2,
            delete_count: 0,
            new_content: "line 1.5\n".to_string(),
        };
        let actual = edit_lines_string(input, &args).unwrap();
        let expected = "line 1\nline 1.5\nline 2\n";

        assert_eq!(actual, expected);

        // Insert 1 line

        let input = "line 1\nline 2\n";
        let args = EditLinesParams {
            path: "".into(),
            start_line: 1,
            delete_count: 0,
            new_content: "line 0.5\n".to_string(),
        };
        let actual = edit_lines_string(input, &args).unwrap();
        let expected = "line 0.5\nline 1\nline 2\n";

        assert_eq!(actual, expected);

        // Insert 1 line

        let input = "line 1\nline 2\n";
        let args = EditLinesParams {
            path: "".into(),
            start_line: 3,
            delete_count: 0,
            new_content: "line 3\n".to_string(),
        };
        let actual = edit_lines_string(input, &args).unwrap();
        let expected = "line 1\nline 2\nline 3\n";

        assert_eq!(actual, expected);
    }

    #[test]
    fn test_read_bytes() {
        let path = "Cargo.toml";
        let expected = std::fs::read(path).unwrap();
        let (_, actual) = read_bytes_limited(path, 65_536).unwrap();
        assert_eq!(actual, expected);
    }
}
