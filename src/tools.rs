//! Tools for the LLM to use

use anyhow::{Context as _, Result, anyhow};
use ollama_rs::generation::{
    chat::ChatMessage,
    tools::{Tool, ToolCall},
};
use std::error::Error;
use std::time::Duration;
use strict_path::StrictPath;

/// Returns a secret test string that proves that the LLM can call tools
#[ollama_rs::function]
pub(crate) async fn get_secret() -> Result<String, Box<dyn Error + Send + Sync>> {
    Ok("tray petal smirk rank".to_string())
}

fn host_allowed(host: &str) -> bool {
    matches!(
        host,
        "docs.rs" | "crates.io" | "rust-lang.org" | "wikipedia.org" | "en.wikipedia.org"
    )
}

/// Web fetch for Plan mode
#[ollama_rs::function]
pub(crate) async fn fetch(url: String) -> Result<String, Box<dyn Error + Send + Sync>> {
    let parsed = reqwest::Url::parse(&url)?;
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("url has not host"))?;

    if !host_allowed(host) {
        Err(anyhow!("Host {host} is not allowed"))?;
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
        Err(anyhow!("Response is too big"))?;
    }

    Ok(s)
}

fn ls_inner(path: Option<String>) -> Result<String, Box<dyn Error + Send + Sync>> {
    let path = path.unwrap_or_else(|| ".".to_string());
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

/// Lists the files in a directory
#[ollama_rs::function]
pub(crate) async fn ls(path: Option<String>) -> Result<String, Box<dyn Error + Send + Sync>> {
    ls_inner(path)
}

/// Reads a whole file if it's valid UTF-8
#[ollama_rs::function]
pub(crate) async fn read(path: Option<String>) -> Result<String, Box<dyn Error + Send + Sync>> {
    let path = path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let s = path.read_to_string()?;
    Ok(s)
}

async fn dispatch_tool(
    name: &str,
    args: serde_json::Value,
) -> Result<String, Box<dyn Error + Send + Sync>> {
    match name {
        // FIXME: Ideally Fetch will be part of "Plan" mode and local file reads will be part of "Build" mode and they won't be allowed to inter-mingle. For testing it's fine.
        "fetch" => {
            let args = serde_json::from_value(args)?;
            fetch.call(args).await
        }
        "get_secret" => {
            let args = serde_json::from_value(args)?;
            get_secret.call(args).await
        }
        "ls" => {
            let args = serde_json::from_value(args)?;
            ls.call(args).await
        }
        "read" => {
            let args = serde_json::from_value(args)?;
            read.call(args).await
        }
        _ => Err(anyhow!("invalid tool name").into()),
    }
}

pub(crate) async fn handle_call(call: &ToolCall) -> Result<ChatMessage> {
    let id = call.id.as_ref().context("Missing tool call ID")?;
    let name = call.function.name.as_str();
    let args = call.function.arguments.clone();

    let result = dispatch_tool(name, args).await;
    let s = match result {
        Ok(s) => s,
        Err(e) => e.to_string(),
    };
    let msg = ChatMessage::tool(s)
        .with_tool_call_id(id)
        .with_tool_name(name);
    Ok(msg)
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn dispatch_tool() {
        let actual = super::dispatch_tool("get_secret", serde_json::json! {{}})
            .await
            .unwrap();
        assert_eq!(actual, "tray petal smirk rank");
    }

    #[test]
    fn ls_inner() {
        assert!(!super::ls_inner(None).unwrap().is_empty());
    }
}
