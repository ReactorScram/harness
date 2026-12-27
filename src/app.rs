//! I/O shell for the harness

use anyhow::{Context as _, Result, bail};
use ollama_rs::generation::tools::ToolCall;
use ollama_rs::generation::{
    chat::{ChatMessage, ChatMessageResponse, request::ChatMessageRequest},
    parameters::{KeepAlive, ThinkType, TimeUnit},
};
use std::ops::ControlFlow;
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};

use crate::state;
use crate::tools;

const MODEL: &str = "qwen4-16k";

/// I/O shell for the harness
pub(crate) struct App {
    pub(crate) ollama: crate::ollama_api::Api,
    pub(crate) stdin_rx: mpsc::Receiver<String>,
    pub(crate) sig_rx: mpsc::Receiver<()>,
    pub(crate) state: state::StateMachine,
    pub(crate) stdout: io::Stdout,
    pub(crate) tools: crate::tools::ToolSpace,
}

impl App {
    fn start_generating(&mut self) -> Result<()> {
        if self.state.partial_resp.is_some() {
            return Ok(());
        }

        let req = ChatMessageRequest::new(MODEL.to_string(), self.state.history.clone())
            .keep_alive(KeepAlive::Until {
                time: 12,
                unit: TimeUnit::Hours,
            })
            .think(ThinkType::False)
            .add_tool(tools::EditLines {})
            .add_tool(tools::Fetch {})
            .add_tool(tools::Grep {})
            .add_tool(tools::Ls {})
            .add_tool(tools::ReadLines {});
        // dbg!(&req);

        self.ollama.request(req)?;
        let pr = state::PartialResponse {
            content: Default::default(),
            thinking: Default::default(),
            tool_calls: Default::default(),
        };

        self.state.partial_resp = Some(pr);
        Ok(())
    }

    fn write(&mut self, s: String) {
        self.state.output_buf.push(s);
    }

    async fn pump_stdout(&mut self) -> Result<()> {
        let output_buf = std::mem::take(&mut self.state.output_buf);
        for s in output_buf {
            self.stdout.write_all(s.as_bytes()).await?;
            self.stdout.flush().await?;
        }
        Ok(())
    }

    async fn handle_tool_calls(&mut self, tool_calls: &[ToolCall]) -> Result<Vec<ChatMessage>> {
        let mut tool_results = Vec::with_capacity(tool_calls.len());
        for call in tool_calls.into_iter().take(1) {
            self.write(format!(
                "Tool call: {} {}\n",
                call.function.name.as_str(),
                call.function.arguments
            ));
            let result = self.tools.handle_call(call).await?;
            tool_results.push(result);
        }
        Ok(tool_results)
    }

    async fn handle_response(&mut self, resp: ChatMessageResponse) -> Result<()> {
        let Some(partial) = self.state.partial_resp.as_mut() else {
            bail!("Logic error: got a ChatMessageResponse outside of a response");
        };
        let mut msg = resp.message;
        let content_was_empty = partial.content.is_empty();
        partial.push(&mut msg);

        if let Some(thought) = msg.thinking {
            self.write(thought);
        }
        if !msg.content.is_empty() {
            if content_was_empty {
                self.write("".to_string());
            }
            self.write(msg.content.clone());
        }

        if resp.done_reason.is_some() {
            self.write("\n".to_string());
        }

        Ok(())
    }

    pub(crate) fn handle_stdin(&mut self, line: String) -> Result<()> {
        if self.state.partial_resp.is_some() {
            return Ok(());
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Ok(());
        }

        if line == "/history" {
            eprintln!("{:#?}", self.state.history);
            return Ok(());
        }

        self.write("\n".to_string());

        self.state.history.push(ChatMessage::user(line.to_string()));
        self.start_generating()?;
        Ok(())
    }

    pub(crate) async fn step(&mut self) -> Result<ControlFlow<(), ()>> {
        if self.ollama.is_idle() {
            self.write("\n> ".to_string());
        }
        self.pump_stdout().await?;

        tokio::select!(
            line = self.stdin_rx.recv() => {
                let line = line.context("stdin ran dry somehow")?;
                self.handle_stdin(line)?;
            },
            ev = self.ollama.event() => {
                let ev = ev?;
                let Some(chunk) = ev else {
                    self.assistant_stream_finished().await?;
                    self.pump_stdout().await?;
                    return Ok(ControlFlow::Continue(()));
                };
                let chunk = chunk?;

                self.handle_response(chunk).await?;
            },
            _ = self.sig_rx.recv() => {
                if self.ollama.is_idle() {
                    return Ok(ControlFlow::Break(()));
                }
                self.cancel_generation();
            }
        );
        Ok(ControlFlow::Continue(()))
    }

    async fn assistant_stream_finished(&mut self) -> Result<()> {
        let Some(resp) = self.state.partial_resp.take() else {
            eprintln!("error_412143621, Can't stop if we're not streaming");
            return Ok(());
        };
        let Some(msg) = resp.close() else {
            return Ok(());
        };
        let mut tool_results = self.handle_tool_calls(&msg.tool_calls).await?;
        let any_tool_calls = !tool_results.is_empty();
        self.state.history.push(msg);
        self.state.history.append(&mut tool_results);

        if any_tool_calls {
            self.start_generating()?;
        }

        Ok(())
    }

    fn cancel_generation(&mut self) {
        self.ollama.cancel();
        self.state.cancel_generation();
    }
}
