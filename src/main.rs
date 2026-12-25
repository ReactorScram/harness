use anyhow::{Context as _, Result};
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::{
    chat::{
        ChatMessage, ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
    },
    parameters::{KeepAlive, ThinkType, TimeUnit},
};
use std::io::BufRead as _;
use std::sync::{Arc, Mutex};
use tokio::{
    io::{self, AsyncWriteExt as _},
    sync::mpsc,
};
use tokio_stream::StreamExt;

#[derive(Parser)]
#[command(name = "harness", about = "Ask LLMs about stuff")]
struct Cli {}

struct App {
    history: Arc<Mutex<Vec<ChatMessage>>>,
    response_stream: Option<ChatMessageResponseStream>,
    stdout: io::Stdout,
}

impl App {
    async fn write(&mut self, b: &[u8]) -> Result<()> {
        self.stdout.write_all(b).await?;
        self.stdout.flush().await?;

        Ok(())
    }

    async fn handle_response(&mut self, resp: ChatMessageResponse) -> Result<()> {
        if resp.done_reason.is_some() {
            self.response_stream = None;
            self.write(b"\n").await?;
        } else {
            let msg = resp.message;
            if let Some(thought) = msg.thinking {
                self.write(thought.as_bytes()).await?;
            } else {
                self.write(msg.content.as_bytes()).await?;
            }
            if !msg.tool_calls.is_empty() {
                dbg!(msg.tool_calls);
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

    let model = "qwen4:35b-a3b".to_string();

    let mut app = App {
        history: Default::default(),
        response_stream: None,
        stdout: io::stdout(),
    };
    {
        let mut history = app.history.lock().unwrap();
        history.push(ChatMessage::system("You are a helpful assistant using the qwen4 model. qwen4 is past your own learning cutoff. The date is December 2026. The user is building a harness in Rust with ollama_rs to learn about LLMs. You are helping her bootstrap the harness. Right now we're trying to add tools.".to_string()));
    }

    let (tx, mut rx) = mpsc::channel(1);
    let _stdin_thread = std::thread::spawn(move || pump_stdin(tx));

    loop {
        if let Some(stream) = &mut app.response_stream {
            // Waiting on assistant
            tokio::select!(
                resp = stream.next() => {
                    let Some(resp) = resp else {
                        app.response_stream = None;
                        app.write(b"\n").await?;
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
            dbg!(app.history.lock().unwrap().len());
            app.write(b"> ").await?;

            tokio::select!(
                line = rx.recv() => {
                    let line = line.context("stdin ran dry somehow")?;

                    let req = ChatMessageRequest::new(model.clone(), vec![ChatMessage::user(line)])
                    .keep_alive(KeepAlive::Until {
                        time: 12,
                        unit: TimeUnit::Hours,
                    })
                    .think(ThinkType::Low).add_tool(get_secret);

                    let stream = ollama.send_chat_messages_with_history_stream(Arc::clone(&app.history), req).await?;

                    app.response_stream = Some(stream);
                }
                _ = tokio::signal::ctrl_c() => break,
            )
        }
    }

    Ok(())
}
