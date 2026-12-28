//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow, bail};
use ollama_rs::generation::{
    chat::ChatMessage,
    tools::{Parameters, ToolCall, ToolInfo},
};
use std::time::Duration;
use std::{collections::BTreeMap, os::unix::fs::MetadataExt};
use strict_path::StrictPath;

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

fn edit_lines(args: &EditLinesParams) -> Result<String> {
    let path = &args.path;
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(path)?;

    let s = path.read_to_string()?;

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
    /// One file to search, e.g. "src/main.rs". Globs and directories not supported.
    path: String,
}

fn grep(args: GrepParams) -> Result<String> {
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&args.path)?;

    if !path.is_file() {
        bail!("Cannot grep, this path is not a file");
    }

    // FIXME: Don't shell out
    let mut cmd = std::process::Command::new("grep");
    cmd.arg("--line-number");

    let ignore_case = args.ignore_case.unwrap_or(false);

    if ignore_case {
        cmd.arg("--ignore-case");
    }

    let cmd = cmd.arg(args.pattern).arg(path.interop_path());
    let output = cmd.output()?;
    let output = String::from_utf8(output.stdout)?;
    Ok(output)
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct LsParams {
    pub(crate) path: Option<String>,
}

pub(crate) fn ls(args: LsParams) -> Result<String> {
    let path = args.path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let dir = path.strict_read_dir()?;

    let mut entries = vec![];
    for path in dir {
        let path = path?;
        entries.push(path);
        if entries.len() >= 100 {
            bail!(
                "Too many entries in this dir, ask ReactorScram to implement directory paging somehow!"
            );
        }
    }
    entries.sort();

    if entries.len() <= 20 {
        let mut output = "name    size    lines    preview\n----\n".to_string();
        for entry in entries {
            let name = entry.strictpath_file_name();
            let Some(name) = name else {
                continue;
            };

            let name = name
                .to_str()
                .ok_or_else(|| anyhow!("Path isn't valid UTF-8"))?;
            let size = entry.metadata()?.size();
            let size = humansize::format_size(size, humansize::DECIMAL);
            output.push_str(&format!("{name}    {size}\n"));
        }
        Ok(output)
    } else {
        let mut output = "name    size\n----\n".to_string();
        for entry in entries {
            let name = entry.strictpath_file_name();
            let Some(name) = name else {
                continue;
            };

            let name = name
                .to_str()
                .ok_or_else(|| anyhow!("Path isn't valid UTF-8"))?;
            let size = entry.metadata()?.size();
            let size = humansize::format_size(size, humansize::DECIMAL);
            output.push_str(&format!("{name}    {size}\n"));
        }
        Ok(output)
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
pub(crate) struct ReadLinesParams {
    path: Option<String>,
    /// 1-indexed line to start at
    start_line: u32,
    /// Number of lines to return. Try reading 50 at a time since your token generation is slow.
    count: u32,
    /// Defaults to false
    include_line_numbers: Option<bool>,
}

pub(crate) fn read_lines(args: ReadLinesParams) -> Result<String> {
    let path = args.path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let s = path.read_to_string()?;
    let lines: Vec<&str> = s.lines().collect();

    let start = args.start_line.saturating_sub(1);
    let end = ((start + args.count) as usize).min(lines.len());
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
        info::<GrepParams>("grep", "Greps a single file with regex"),
        info::<LsParams>("ls", "List dir entries"),
        info::<ReadLinesParams>("read_lines", "Reads a line-indexed slice of a UTF-8 file"),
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
                grep(args)
            }
            "ls" => {
                let args = serde_json::from_value(args)?;
                ls(args)
            }
            "read_lines" => {
                let args = serde_json::from_value(args)?;
                read_lines(args)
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

    #[test]
    fn test_ls() {
        assert!(!ls(LsParams { path: None }).unwrap().is_empty());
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
