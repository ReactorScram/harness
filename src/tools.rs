//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow, bail};
use ollama_rs::generation::{
    chat::ChatMessage,
    tools::{Parameters, ToolCall, ToolInfo},
};
use std::cmp::Ord as _;
use std::collections::BTreeMap;
use std::time::Duration;
use strict_path::StrictPath;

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

/// Reads a UTF-8 file and returns the StrictPath in case you need to write it back
fn read_file(path: &str) -> Result<(StrictPath, String)> {
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(path)?;

    let s = path.read_to_string()?;
    Ok((path, s))
}

fn edit_lines(args: &EditLinesParams) -> Result<String> {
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
    /// 1-indexed line to start at
    start_line: Option<u32>,
    /// Number of lines to return.
    count: Option<u32>,
    /// Defaults to false
    include_line_numbers: Option<bool>,
}

fn read_lines_string(args: &ReadParams, s: &str) -> Result<String> {
    let lines: Vec<&str> = s.lines().collect();

    let start = args.start_line.unwrap_or(1).saturating_sub(1);
    let end = ((start + args.count.unwrap_or(20)) as usize).min(lines.len());
    let slice = &lines[start as usize..end];

    let mut output = String::new();

    let include_line_numbers = args.include_line_numbers.unwrap_or(false);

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

pub(crate) fn read(args: &ReadParams) -> Result<String> {
    let (_path, s) = read_file(&args.path)?;
    read_lines_string(args, &s)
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
            "Edit a text file by deleting some of its lines and adding new lines",
        ),
        info::<FetchParams>("fetch", "Web fetch"),
        info::<GrepParams>("grep", "Searches a single file using Rust's regex crate"),
        info::<ls::Params>("ls", "List dir entries"),
        info::<ReadParams>("read", "Reads a file. Images are sent as images, UTF-8 text is capped to 30 lines, or you can read slices of lines."),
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
        for name in ["grep", "ls", "read"] {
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

    async fn dispatch_tool(&mut self, name: &str, args: serde_json::Value) -> Result<String> {
        if !self.tools.contains_key(name) {
            bail!("Tool {name} does not exist or is not allowed in current mode, error_752878880");
        }
        match name {
            "edit_lines" => {
                let args = serde_json::from_value(args)?;
                edit_lines(&args)
            }
            "fetch" => {
                let args = serde_json::from_value(args)?;
                self.fetch(args).await
            }
            "grep" => {
                // FIXME: Disable common tools if no mode is enabled
                let args = serde_json::from_value(args)?;
                grep(&args)
            }
            "ls" => {
                let args = serde_json::from_value(args)?;
                ls::call(args)
            }
            "read" => {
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
        let s = match result {
            Ok(s) => s,
            Err(e) => e.to_string(),
        };
        let msg = ChatMessage::tool(s)
            .with_tool_call_id(id)
            .with_tool_name(name);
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
        assert_eq!(output, "7:[dependencies]\n");

        let output = space
            .dispatch_tool(
                "read",
                json! {{
                    "path": "Cargo.toml",
                    "start_line": 1,
                    "count": 1,
                }},
            )
            .await
            .unwrap();
        assert_eq!(output, "[package]\n");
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
}
