use anyhow::{Result, bail};
use clap::Parser;
use ollama_rs::Ollama;
use ollama_rs::generation::chat::ChatMessage;
use std::io::BufRead as _;
use std::ops::ControlFlow;
use tokio::{
    io::{self},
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

    /// Enable planning tools like web fetch and file reading
    #[arg(long)]
    plan: bool,

    /// Enable building tools like file editing. Build and plan cannot both be enabled.
    #[arg(long)]
    build: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.plan && cli.build {
        bail!("You must pick build XOR plan, not both");
    }

    let ollama = Ollama::builder()
        .host("http://192.168.1.21")
        .port(11434)
        .build();

    let system_prompt = std::fs::read_to_string("reference/README.md").unwrap_or_else(|_| "You are a helpful assistant using the qwen4 model with 16k token context. (About 55 KB of text)".to_string());

    let tool_prompt = if cli.plan {
        "The user has selected Plan Mode, so you can read local files and fetch web pages, but you cannot edit or compile code."
    } else if cli.build {
        "The user has selected Build Mode, so you can edit local files, but you cannot fetch web pages nor compile code."
    } else {
        "The user hasn't selected Plan Mode nor Build Mode, so you may not have any tools."
    };

    let history = vec![
        ChatMessage::system(system_prompt),
        ChatMessage::system(tool_prompt.into()),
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

    let tools = tools::ToolSpace {
        enable_plan: cli.plan,
        enable_build: cli.build,
    };

    let mut app = app::App {
        ollama: ollama_api::Api::new(ollama),
        state,
        stdin_rx,
        sig_rx,
        stdout: io::stdout(),
        tools,
    };

    if let Some(prompt) = cli.prompt {
        app.handle_stdin(prompt)?;
    }

    while let ControlFlow::Continue(_) = app.step().await? {}

    // Optional: clean-up
    eprintln!("Exited main loop");

    Ok(())
}
