//! I/O shell for the harness
//!
//! Only used for interactive mode

use anyhow::{Context as _, Result, ensure};
use ollama_rs::generation::chat::{ChatMessage, ChatMessageResponse};
use ollama_rs::generation::tools::ToolCall;
use std::ops::ControlFlow;
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};

use crate::state;

pub(crate) enum Input {
    /// Ctrl-C
    Interrupt,
    Stdin(String),
}

/// I/O shell for the harness
pub(crate) struct App {
    pub(crate) ollama: crate::ollama_api::Api,
    pub(crate) state: state::StateMachine,
    pub(crate) stdout: io::Stdout,
    pub(crate) tools: crate::tools::ToolSpace,
}

impl App {
    fn assistant_is_working(&self) -> bool {
        !self.ollama.is_idle()
    }

    fn start_generating(&mut self) -> Result<()> {
        if self.assistant_is_working() {
            return Ok(());
        }

        let ttfb_estimate = self
            .ollama
            .request_complex(self.state.history.clone(), self.tools.tool_list())?;
        self.write(format!("TTFB estimate: {ttfb_estimate:?}\n"));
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

        // On my local CPU node, 3,000 bytes of new data is roughly 30 seconds of Time-To-First-Byte. So cut off tool responses after that.
        // FIXME: Impl
        let _byte_budget = 3_000;

        for call in tool_calls {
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

    async fn handle_finished_message(&mut self, msg: &ChatMessage) -> Result<()> {
        ensure!(self.ollama.is_idle());

        let tool_calls = msg.tool_calls.clone();
        self.write("\n".to_string());
        let mut tool_results = self.handle_tool_calls(&tool_calls).await?;
        let any_tool_calls = !tool_results.is_empty();
        self.state.history.append(&mut tool_results);

        if any_tool_calls {
            self.start_generating()?;
        }
        self.pump_stdout().await?;
        Ok(())
    }

    async fn handle_response(&mut self, resp: Option<ChatMessageResponse>) -> Result<()> {
        let Some(resp) = resp else {
            return Ok(());
        };

        if let Some(thought) = resp.message.thinking.as_deref() {
            self.write(thought.to_string());
        }
        if !resp.message.content.is_empty() {
            self.write(resp.message.content.clone());
        }

        let final_data = resp.final_data.clone();
        if let Some(finished_msg) = self.state.handle_response(resp) {
            // Pointless clone to make the borrow checker happy
            let msg = finished_msg.clone();
            self.handle_finished_message(&msg).await?;
            if let Some(final_data) = final_data {
                dbg!(final_data.prompt_eval_count);
            }
        }
        Ok(())
    }

    fn handle_slash_command(&mut self, line: &str) -> Result<()> {
        if line == "/history" {
            eprintln!("{:#?}", self.state.history);
        } else if line == "/interrupt" {
            let now = jiff::ZonedDateTime::now().round(jiff::Unit::Second)?;
            let mut msg = ChatMessage::tool(format!("{now}"));
            msg.tool_name = Some("automated_messages".to_string());
            self.state.history.push(msg);
            self.start_generating()?;
        } else {
            eprintln!("Unknown slash command");
        }
        Ok(())
    }

    pub(crate) fn handle_stdin(&mut self, line: &str) -> Result<()> {
        if self.assistant_is_working() {
            // Ignore stdin during assistant turn
            return Ok(());
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Ok(());
        }

        if line.starts_with('/') {
            return self.handle_slash_command(line);
        }

        self.write("\n".to_string());

        self.state.history.push(ChatMessage::user(line.to_string()));
        self.start_generating()?;
        Ok(())
    }

    fn handle_interrupt(&mut self) -> Result<ControlFlow<(), ()>> {
        let was_idle = self.ollama.is_idle();
        self.cancel_generation()?;
        if was_idle {
            Ok(ControlFlow::Break(()))
        } else {
            Ok(ControlFlow::Continue(()))
        }
    }

    fn handle_input(&mut self, input: Input) -> Result<ControlFlow<(), ()>> {
        match input {
            Input::Interrupt => self.handle_interrupt(),
            Input::Stdin(line) => {
                self.handle_stdin(&line)?;
                Ok(ControlFlow::Continue(()))
            }
        }
    }

    pub(crate) async fn step(
        &mut self,
        input_rx: &mut mpsc::Receiver<Input>,
    ) -> Result<ControlFlow<(), ()>> {
        if self.ollama.is_idle() {
            self.write("\n> ".to_string());
        }
        self.pump_stdout().await?;

        if self.ollama.is_idle() {
            let input = input_rx.recv().await;
            self.handle_input(input.context("Input channel ran dry")?)
        } else {
            tokio::select!(
                ev = self.ollama.next() => {
                    self.handle_response(ev?).await?;
                    Ok(ControlFlow::Continue(()))
                },
                input = input_rx.recv() => self.handle_input(input.context("Input channel ran dry")?)
            )
        }
    }

    fn cancel_generation(&mut self) -> Result<()> {
        self.state.end_generation();
        self.ollama.cancel();
        Ok(())
    }
}
