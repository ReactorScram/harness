use anyhow::{Context as _, Result};
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::{
    chat::{
        ChatMessage, ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
    },
    parameters::{KeepAlive, ThinkType, TimeUnit},
    tools::Tool,
};
use std::io::BufRead as _;
use std::sync::{Arc, Mutex};
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};
use tokio_stream::StreamExt;

const MODEL: &str = "qwen4:35b-a3b";

#[derive(Parser)]
#[command(name = "harness", about = "Ask LLMs about stuff")]
struct Cli {}

struct App {
    history: Arc<Mutex<Vec<ChatMessage>>>,
    ollama: Ollama,
    output_buf: Vec<String>,
    response_stream: Option<ChatMessageResponseStream>,
}

impl App {
    async fn send_msg(&mut self, msg: ChatMessage) -> Result<()> {
        assert!(self.response_stream.is_none());

        let req = ChatMessageRequest::new(MODEL.to_string(), vec![msg])
            .keep_alive(KeepAlive::Until {
                time: 12,
                unit: TimeUnit::Hours,
            })
            .think(ThinkType::Low)
            .add_tool(get_secret);

        let stream = self
            .ollama
            .send_chat_messages_with_history_stream(Arc::clone(&self.history), req)
            .await?;

        self.response_stream = Some(stream);
        Ok(())
    }

    fn write(&mut self, s: String) {
        self.output_buf.push(s);
    }

    async fn handle_response(&mut self, resp: ChatMessageResponse) -> Result<()> {
        if resp.done_reason.is_some() {
            self.response_stream = None;
            self.write("\n".to_string());
        } else {
            let msg = resp.message;
            if let Some(thought) = msg.thinking {
                self.write(thought);
            } else {
                self.write(msg.content);
            }
            if !msg.tool_calls.is_empty() {
                dbg!(&msg.tool_calls);
                for call in msg.tool_calls {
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
                            self.response_stream = None;

                            self.send_msg(msg).await?;
                        }
                        _ => panic!(),
                    }
                }
            }
        }

        Ok(())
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

    let mut stdout = io::stdout();
    let history = vec![
        ChatMessage::system("You are a helpful assistant using the qwen4 model. qwen4 is past your own learning cutoff. The date is December 2026. The user is building a harness in Rust with ollama_rs to learn about LLMs. You are helping her bootstrap the harness. Right now we're trying to add tools.".to_string()),
    ];
    let mut app = App {
        history: Arc::new(Mutex::new(history)),
        ollama,
        output_buf: Default::default(),
        response_stream: None,
    };

    let (tx, mut rx) = mpsc::channel(1);
    let _stdin_thread = std::thread::spawn(move || pump_stdin(tx));

    loop {
        let output_buf = std::mem::take(&mut app.output_buf);
        for s in output_buf {
            stdout.write_all(s.as_bytes()).await?;
            stdout.flush().await?;
        }

        if let Some(stream) = &mut app.response_stream {
            // Waiting on assistant
            tokio::select!(
                resp = stream.next() => {
                    let Some(resp) = resp else {
                        app.response_stream = None;
                        app.write("\n".to_string());
                        continue;
                    };
                    let resp = resp?;

                    app.handle_response(resp).await?;
                }
                _ = tokio::signal::ctrl_c() => {
                    eprintln!("Canceled generation");
                    app.response_stream = None;
                }
            )
        } else {
            // Waiting on user
            dbg!(app.history.lock().unwrap());
            stdout.write_all(b"> ").await?;
            stdout.flush().await?;

            tokio::select!(
                line = rx.recv() => {
                    let line = line.context("stdin ran dry somehow")?;

                    app.send_msg(ChatMessage::user(line)).await?;
                }
                _ = tokio::signal::ctrl_c() => break,
            )
        }
    }

    Ok(())
}
