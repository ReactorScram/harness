use anyhow::{Context as _, Result, bail, ensure};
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
    fn close(self) -> ChatMessage {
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
        ChatMessage {
            role: ollama_rs::generation::chat::MessageRole::Assistant,
            content,
            tool_calls,
            images: None,
            thinking,
            tool_name: None,
            tool_call_id: None,
        }
    }
}

/// I/O shell for the harness
struct App {
    history: Vec<ChatMessage>,
    ollama: Ollama,
    response_stream: Option<ResponseStream>,
    rx: mpsc::Receiver<String>,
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
            .add_tool(get_secret);

        let stream = self.ollama.send_chat_messages_stream(req).await?;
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
        let id = call.id.as_ref().unwrap();
        let name = call.function.name.as_str();

        match name {
            "get_secret" => {
                let s = get_secret
                    .call(__get_secret_data::__get_secret__Params {})
                    .await
                    .unwrap();
                let msg = ChatMessage::tool(s)
                    .with_tool_call_id(id)
                    .with_tool_name(name);

                Ok(msg)
            }
            _ => bail!("invalid tool name"),
        }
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
        stream.content.push_str(&msg.content);
        if let Some(thinking) = msg.thinking.as_ref() {
            stream.thinking.push_str(thinking);
        }
        stream.tool_calls.append(&mut msg.tool_calls);

        if let Some(thought) = msg.thinking {
            self.write(thought);
        } else {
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
                _ = tokio::signal::ctrl_c() => {
                    eprintln!("Canceled generation");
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

                    self.history.push(ChatMessage::user(line));
                    self.start_generating().await?;
                }
                _ = tokio::signal::ctrl_c() => return Ok(ControlFlow::Break(())),
            )
        }
        Ok(ControlFlow::Continue(()))
    }

    async fn assistant_stream_finished(&mut self) -> Result<()> {
        let Some(stream) = self.response_stream.take() else {
            eprintln!("error_412143621, Can't stop if we're not streaming");
            return Ok(());
        };
        let assistant_msg = stream.close();
        let mut tool_results = self.handle_tool_calls(&assistant_msg.tool_calls).await?;
        let any_tool_calls = !tool_results.is_empty();
        self.history.push(assistant_msg);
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
        let assistant_msg = stream.close();
        self.history.push(assistant_msg);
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

/// Returns a secret test string that proves that the LLM can call tools
#[ollama_rs::function]
async fn get_secret() -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    eprintln!("called get_secret");
    Ok("tray petal smirk rank".to_string())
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

    let mut app = App {
        history,
        ollama,
        state: Default::default(),
        response_stream: None,
        rx,
        stdout: io::stdout(),
    };

    while let ControlFlow::Continue(_) = app.step().await? {}

    // Optional: clean-up

    Ok(())
}
