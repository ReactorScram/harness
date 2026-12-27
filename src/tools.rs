//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow, bail};
use ollama_rs::generation::{
    chat::ChatMessage,
    tools::{Tool, ToolCall, ToolInfo},
};
use std::error::Error;
use std::time::Duration;
use strict_path::StrictPath;

fn host_allowed(host: &str) -> bool {
    matches!(
        host,
        "docs.rs" | "crates.io" | "rust-lang.org" | "wikipedia.org" | "en.wikipedia.org"
    )
}

pub(crate) struct EditLines {}
pub(crate) struct Fetch {}
pub(crate) struct Grep {}
pub(crate) struct Ls {}
pub(crate) struct ReadLines {}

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

impl Tool for EditLines {
    type Params = EditLinesParams;

    fn name() -> &'static str {
        "edit_lines"
    }

    fn description() -> &'static str {
        "Edit a text file by deleting some of its lines and adding new lines"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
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

impl Tool for Fetch {
    type Params = FetchParams;

    fn name() -> &'static str {
        "fetch"
    }

    fn description() -> &'static str {
        "Web fetch"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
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

impl Tool for Grep {
    type Params = GrepParams;

    fn name() -> &'static str {
        "grep"
    }

    fn description() -> &'static str {
        "Shells out to grep"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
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
    path: Option<String>,
}

impl Tool for Ls {
    type Params = LsParams;

    fn name() -> &'static str {
        "ls"
    }

    fn description() -> &'static str {
        "List dir entries"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
}

fn ls(args: LsParams) -> Result<String> {
    let path = args.path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let dir = path.strict_read_dir()?;
    let mut output = String::new();

    // FIXME: Limit result count
    for path in dir {
        let path = path?;
        let name = path.strictpath_file_name();
        let Some(name) = name else {
            continue;
        };

        let name = name
            .to_str()
            .ok_or_else(|| anyhow!("Path isn't valid UTF-8"))?;
        output.push_str(&format!("{name}\n"));
    }
    Ok(output)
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

impl Tool for ReadLines {
    type Params = ReadLinesParams;

    fn name() -> &'static str {
        "read_lines"
    }

    fn description() -> &'static str {
        "Reads a line-indexed slice of a UTF-8 file"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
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

pub(crate) struct ToolSpace {
    pub(crate) enable_plan: bool,
    pub(crate) enable_build: bool,
}

impl ToolSpace {
    async fn fetch(&mut self, params: FetchParams) -> Result<String> {
        fetch(params.url).await
        // FIXME: Store into blob storage and return a key here
    }

    async fn dispatch_tool(&mut self, name: &str, args: serde_json::Value) -> Result<String> {
        match name {
            "edit_lines" => {
                // FIXME: Less error-prone way to reject tools that are disabled in the current mode
                if !self.enable_build {
                    bail!("You cannot use edit_lines outside of Build Mode");
                }
                let args = serde_json::from_value(args)?;
                edit_lines(&args)
            }
            "fetch" => {
                if !self.enable_plan {
                    bail!("You cannot use fetch outside of Plan Mode");
                }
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
            _ => bail!("invalid tool {name}"),
        }
    }

    pub(crate) fn tool_list(&self) -> Vec<ToolInfo> {
        if self.enable_plan {
            vec![
                ToolInfo::new::<_, Fetch>(),
                ToolInfo::new::<_, Grep>(),
                ToolInfo::new::<_, Ls>(),
                ToolInfo::new::<_, ReadLines>(),
            ]
        } else if self.enable_build {
            vec![
                ToolInfo::new::<_, EditLines>(),
                ToolInfo::new::<_, Grep>(),
                ToolInfo::new::<_, Ls>(),
                ToolInfo::new::<_, ReadLines>(),
            ]
        } else {
            vec![]
        }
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
