use anyhow::{Context as _, Result, anyhow, bail, ensure};
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::tools::ToolCall;
use ollama_rs::generation::{
    chat::{
        ChatMessage, ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
    },
    parameters::{KeepAlive, ThinkType, TimeUnit},
    tools::Tool,
};
use std::io::BufRead as _;
use std::ops::ControlFlow;
use strict_path::StrictPath;
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};
use tokio_stream::StreamExt;

const MODEL: &str = "qwen4:35b-a3b";

#[derive(Parser)]
#[command(name = "harness", about = "Ask LLMs about stuff")]
struct Cli {}

/// Sans-I/O state machine for the harness
#[derive(Default)]
struct StateMachine {
    output_buf: Vec<String>,
}

impl StateMachine {}

/// Returns a secret test string that proves that the LLM can call tools
#[ollama_rs::function]
async fn get_secret() -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    Ok("tray petal smirk rank".to_string())
}

/// Lists the files in a directory
#[ollama_rs::function]
async fn ls(path: Option<String>) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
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

/// Reads a whole file if it's valid UTF-8
#[ollama_rs::function]
async fn read(path: Option<String>) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let path = path.unwrap_or_else(|| ".".to_string());
    let path: StrictPath = StrictPath::with_boundary(".")?.strict_join(&path)?;

    let s = path.read_to_string()?;
    Ok(s)
}

struct ResponseStream {
    /// Partial response content
    content: String,

    /// I/O
    stream: ChatMessageResponseStream,

    /// Partial thinking
    thinking: String,

    /// List of tool calls
    tool_calls: Vec<ToolCall>,
}

impl ResponseStream {
    /// Closes out this possibly-partial response into a ChatMessage that you can save to history and run tool calls from
    fn close(self) -> Option<ChatMessage> {
        let Self {
            content,
            stream: _,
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
}

/// I/O shell for the harness
struct App {
    history: Vec<ChatMessage>,
    ollama: Ollama,
    response_stream: Option<ResponseStream>,
    rx: mpsc::Receiver<String>,
    sig_rx: mpsc::Receiver<()>,
    state: StateMachine,
    stdout: io::Stdout,
}

impl App {
    async fn start_generating(&mut self) -> Result<()> {
        ensure!(self.response_stream.is_none());

        let req = ChatMessageRequest::new(MODEL.to_string(), self.history.clone())
            .keep_alive(KeepAlive::Until {
                time: 12,
                unit: TimeUnit::Hours,
            })
            .think(ThinkType::Low)
            .add_tool(get_secret)
            .add_tool(ls)
            .add_tool(read);

        // FIXME: The await here is slow.
        eprintln!("send_chat_messages_stream...");
        let stream = self.ollama.send_chat_messages_stream(req).await?;
        eprintln!("send_chat_messages_stream.");
        let stream = ResponseStream {
            content: Default::default(),
            stream,
            thinking: Default::default(),
            tool_calls: Default::default(),
        };

        self.response_stream = Some(stream);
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

    async fn handle_tool_call(&mut self, call: &ToolCall) -> Result<ChatMessage> {
        let id = call.id.as_ref().context("Missing tool call ID")?;
        let name = call.function.name.as_str();
        let args = call.function.arguments.clone();

        eprintln!();
        eprintln!("Tool call: {name} {args}");

        let result = match name {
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
        };
        let s = match result {
            Ok(s) => s,
            Err(e) => e.to_string(),
        };
        let msg = ChatMessage::tool(s)
            .with_tool_call_id(id)
            .with_tool_name(name);
        Ok(msg)
    }

    async fn handle_tool_calls(&mut self, tool_calls: &[ToolCall]) -> Result<Vec<ChatMessage>> {
        let mut tool_results = Vec::with_capacity(tool_calls.len());
        for call in tool_calls {
            let result = self.handle_tool_call(call).await?;
            tool_results.push(result);
        }
        Ok(tool_results)
    }

    async fn handle_response(&mut self, resp: ChatMessageResponse) -> Result<()> {
        let Some(stream) = self.response_stream.as_mut() else {
            bail!("Logic error: got a ChatMessageResponse outside of a response stream");
        };
        let mut msg = resp.message;
        let content_was_empty = msg.content.is_empty();
        stream.content.push_str(&msg.content);
        if let Some(thinking) = msg.thinking.as_ref() {
            stream.thinking.push_str(thinking);
        }
        stream.tool_calls.append(&mut msg.tool_calls);

        if let Some(thought) = msg.thinking {
            self.write(thought);
        }
        if !msg.content.is_empty() {
            if content_was_empty {
                self.write("<< end of thinking >>".to_string());
            }
            self.write(msg.content.clone());
        }

        if resp.done_reason.is_some() {
            self.assistant_stream_finished().await?;
            self.write("\n".to_string());
        }

        Ok(())
    }

    async fn step(&mut self) -> Result<ControlFlow<(), ()>> {
        self.pump_stdout().await?;

        if let Some(stream) = &mut self.response_stream {
            // Waiting on assistant
            tokio::select!(
                resp = stream.stream.next() => {
                    let Some(resp) = resp else {
                        bail!("Logic error_366920745, assistant stream ran dry");
                    };
                    let resp = resp?;

                    self.handle_response(resp).await?;
                }
                _ = self.sig_rx.recv() => {
                    self.write("".to_string());
                    self.cancel_generation();
                }
            )
        } else {
            // Waiting on user
            // dbg!(&self.history);
            self.write("> ".to_string());
            self.pump_stdout().await?;

            tokio::select!(
                line = self.rx.recv() => {
                    let line = line.context("stdin ran dry somehow")?;
                    if line.trim_end().is_empty() {
                        return Ok(ControlFlow::Continue(()));
                    }

                    self.history.push(ChatMessage::user(line));
                    self.start_generating().await?;
                }
                _ = self.sig_rx.recv() => return Ok(ControlFlow::Break(())),
            )
        }
        Ok(ControlFlow::Continue(()))
    }

    async fn assistant_stream_finished(&mut self) -> Result<()> {
        let Some(stream) = self.response_stream.take() else {
            eprintln!("error_412143621, Can't stop if we're not streaming");
            return Ok(());
        };
        let Some(msg) = stream.close() else {
            return Ok(());
        };
        let mut tool_results = self.handle_tool_calls(&msg.tool_calls).await?;
        let any_tool_calls = !tool_results.is_empty();
        self.history.push(msg);
        self.history.append(&mut tool_results);

        if any_tool_calls {
            self.start_generating().await?;
        }

        Ok(())
    }

    fn cancel_generation(&mut self) {
        let Some(stream) = self.response_stream.take() else {
            eprintln!("error_666834826, Can't cancel if we're not generating");
            return;
        };
        if let Some(msg) = stream.close() {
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

#[tokio::main]
async fn main() -> Result<()> {
    let _cli = Cli::parse();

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
    let _ctrl_c_task = tokio::task::spawn(async move {
        loop {
            tokio::signal::ctrl_c().await?;
            let _ = tx.try_send(());
        }
        Ok::<_, anyhow::Error>(())
    });

    let mut app = App {
        history,
        ollama,
        state: Default::default(),
        response_stream: None,
        rx,
        sig_rx,
        stdout: io::stdout(),
    };

    while let ControlFlow::Continue(_) = app.step().await? {}

    // Optional: clean-up
    eprintln!("Exited main loop");

    Ok(())
}
