use anyhow::{Context as _, Result, bail};
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::tools::ToolCall;
use ollama_rs::generation::{
    chat::{ChatMessage, ChatMessageResponse, request::ChatMessageRequest},
    parameters::{KeepAlive, ThinkType, TimeUnit},
};
use std::io::BufRead as _;
use std::ops::ControlFlow;
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};

mod ollama_api;
mod tools;

const MODEL: &str = "qwen4-16k";

/// Sans-I/O state machine for the harness
#[derive(Default)]
struct StateMachine {
    output_buf: Vec<String>,
}

impl StateMachine {}

struct PartialResponse {
    content: String,
    thinking: String,
    tool_calls: Vec<ToolCall>,
}

impl PartialResponse {
    fn close(self) -> Option<ChatMessage> {
        let Self {
            content,
            thinking,
            tool_calls,
        } = self;

        let thinking = if thinking.is_empty() {
            None
        } else {
            Some(thinking)
        };

        if content.is_empty() && tool_calls.is_empty() && thinking.is_none() {
            return None;
        }

        Some(ChatMessage {
            role: ollama_rs::generation::chat::MessageRole::Assistant,
            content,
            tool_calls,
            images: None,
            thinking,
            tool_name: None,
            tool_call_id: None,
        })
    }

    /// Append a message chunk to a partial response
    ///
    /// consumes the tool calls
    fn push(&mut self, msg: &mut ChatMessage) {
        self.content.push_str(&msg.content);
        if let Some(thinking) = msg.thinking.as_ref() {
            self.thinking.push_str(thinking);
        }
        self.tool_calls.append(&mut msg.tool_calls);
    }
}

/// I/O shell for the harness
struct App {
    history: Vec<ChatMessage>,
    ollama: ollama_api::Api,
    partial_resp: Option<PartialResponse>,
    rx: mpsc::Receiver<String>,
    sig_rx: mpsc::Receiver<()>,
    state: StateMachine,
    stdout: io::Stdout,
}

impl App {
    fn start_generating(&mut self) -> Result<()> {
        if self.partial_resp.is_some() {
            return Ok(());
        }

        let req = ChatMessageRequest::new(MODEL.to_string(), self.history.clone())
            .keep_alive(KeepAlive::Until {
                time: 12,
                unit: TimeUnit::Hours,
            })
            .think(ThinkType::False)
            .add_tool(tools::fetch)
            .add_tool(tools::get_secret)
            .add_tool(tools::ls)
            .add_tool(tools::read);

        self.ollama.request(req)?;
        let pr = PartialResponse {
            content: Default::default(),
            thinking: Default::default(),
            tool_calls: Default::default(),
        };

        self.partial_resp = Some(pr);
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
        for call in tool_calls {
            self.write(format!(
                "Tool call: {} {}\n",
                call.function.name.as_str(),
                call.function.arguments
            ));
            let result = tools::handle_call(call).await?;
            tool_results.push(result);
        }
        Ok(tool_results)
    }

    async fn handle_response(&mut self, resp: ChatMessageResponse) -> Result<()> {
        let Some(partial) = self.partial_resp.as_mut() else {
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

    fn handle_stdin(&mut self, line: String) -> Result<()> {
        if self.partial_resp.is_some() {
            return Ok(());
        }
        if line.trim_end().is_empty() {
            return Ok(());
        }
        self.history.push(ChatMessage::user(line));
        self.start_generating()?;
        Ok(())
    }

    async fn step(&mut self) -> Result<ControlFlow<(), ()>> {
        if self.ollama.is_idle() {
            self.write("\n> ".to_string());
        }
        self.pump_stdout().await?;

        tokio::select!(
            line = self.rx.recv() => {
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
        let Some(resp) = self.partial_resp.take() else {
            eprintln!("error_412143621, Can't stop if we're not streaming");
            return Ok(());
        };
        let Some(msg) = resp.close() else {
            return Ok(());
        };
        let mut tool_results = self.handle_tool_calls(&msg.tool_calls).await?;
        let any_tool_calls = !tool_results.is_empty();
        self.history.push(msg);
        self.history.append(&mut tool_results);

        if any_tool_calls {
            self.start_generating()?;
        }

        Ok(())
    }

    fn cancel_generation(&mut self) {
        self.ollama.cancel();
        let Some(response) = self.partial_resp.take() else {
            eprintln!("error_666834826, Can't cancel if we're not generating");
            return;
        };
        if let Some(msg) = response.close() {
            self.history.push(msg);
        }
    }
}

fn pump_stdin(tx: mpsc::Sender<String>) -> Result<()> {
    let mut stdin = std::io::BufReader::new(std::io::stdin());

    loop {
        let mut line = String::default();
        stdin.read_line(&mut line)?;
        tx.blocking_send(line)?;
    }
}

#[derive(Parser)]
#[command(name = "harness", about = "Ask LLMs about stuff")]
struct Cli {
    /// An initial prompt to send before interactive input
    prompt: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    let ollama = Ollama::builder()
        .host("http://192.168.1.21")
        .port(11434)
        .build();

    let history = vec![
        ChatMessage::system("You are a helpful assistant using the qwen4 model. qwen4 is past your own learning cutoff. The date is December 2026. The user is building a harness in Rust with ollama_rs to learn about LLMs. You are helping her bootstrap the harness.".to_string()),
    ];

    let (tx, rx) = mpsc::channel(1);
    let _stdin_thread = std::thread::spawn(move || pump_stdin(tx));

    let (tx, sig_rx) = mpsc::channel(1);
    let _ctrl_c_task: tokio::task::JoinHandle<Result<(), anyhow::Error>> =
        tokio::task::spawn(async move {
            loop {
                tokio::signal::ctrl_c().await?;
                let _ = tx.try_send(());
            }
        });

    let mut app = App {
        history,
        ollama: ollama_api::Api::new(ollama),
        state: Default::default(),
        partial_resp: None,
        rx,
        sig_rx,
        stdout: io::stdout(),
    };

    if let Some(prompt) = cli.prompt {
        app.handle_stdin(prompt)?;
    }

    while let ControlFlow::Continue(_) = app.step().await? {}

    // Optional: clean-up
    eprintln!("Exited main loop");

    Ok(())
}
