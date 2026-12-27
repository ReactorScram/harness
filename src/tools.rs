//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow, bail};
use ollama_rs::generation::{
    chat::ChatMessage,
    tools::{Tool, ToolCall},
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

pub(crate) struct Fetch {}
pub(crate) struct Ls {}
pub(crate) struct Read {}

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
pub(crate) struct ReadParams {
    path: Option<String>,
}

impl Tool for Read {
    type Params = ReadParams;

    fn name() -> &'static str {
        "read"
    }

    fn description() -> &'static str {
        "Reads a UTF-8 file"
    }

    fn call(
        &mut self,
        _parameters: Self::Params,
    ) -> impl Future<Output = Result<String, Box<dyn Error + Send + Sync>>> + Send {
        unimplemented!() as std::future::Ready<_>
    }
}

pub(crate) fn read(args: ReadParams) -> Result<String> {
    let path = args.path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let s = path.read_to_string()?;
    Ok(s)
}

#[derive(Default)]
pub(crate) struct ToolSpace {}

impl ToolSpace {
    async fn fetch(&mut self, params: FetchParams) -> Result<String> {
        fetch(params.url).await
        // FIXME: Store into blob storage and return a key here
    }

    async fn dispatch_tool(&mut self, name: &str, args: serde_json::Value) -> Result<String> {
        match name {
            // FIXME: Ideally Fetch will be part of "Plan" mode and local file reads will be part of "Build" mode and they won't be allowed to inter-mingle. For testing it's fine.
            "fetch" => {
                let args = serde_json::from_value(args)?;
                self.fetch(args).await
            }
            "ls" => {
                let args = serde_json::from_value(args)?;
                ls(args)
            }
            "read" => {
                let args = serde_json::from_value(args)?;
                read(args)
            }
            _ => bail!("invalid tool {name}"),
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
    #[test]
    fn ls_inner() {
        assert!(
            !super::ls(super::LsParams { path: None })
                .unwrap()
                .is_empty()
        );
    }
}
