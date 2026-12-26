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

mod app;
mod ollama_api;
mod state;
mod tools;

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

    let (tx, stdin_rx) = mpsc::channel(1);
    let _stdin_thread = std::thread::spawn(move || pump_stdin(tx));

    let (tx, sig_rx) = mpsc::channel(1);
    let _ctrl_c_task: tokio::task::JoinHandle<Result<(), anyhow::Error>> =
        tokio::task::spawn(async move {
            loop {
                tokio::signal::ctrl_c().await?;
                let _ = tx.try_send(());
            }
        });

    let state = state::StateMachine {
        history,
        output_buf: vec![],
        partial_resp: None,
    };

    let mut app = app::App {
        ollama: ollama_api::Api::new(ollama),
        state,
        stdin_rx,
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
