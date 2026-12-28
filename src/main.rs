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

mod api_test;
mod app;
mod ollama_api;
mod state;
mod tools;

fn pump_stdin(tx: mpsc::Sender<app::Input>) -> Result<()> {
    let mut stdin = std::io::BufReader::new(std::io::stdin());

    loop {
        let mut line = String::default();
        stdin.read_line(&mut line)?;
        tx.blocking_send(app::Input::Stdin(line))?;
    }
}

#[derive(Parser)]
struct RunCli {
    /// An initial prompt to send before interactive input
    prompt: Option<String>,

    /// Enable planning tools like web fetch and file reading
    #[arg(long)]
    plan: bool,

    /// Enable building tools like file editing. Build and plan cannot both be enabled.
    #[arg(long)]
    build: bool,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Run interactively with stdin and stdout
    Run(RunCli),
    /// Run self-tests using the Ollama API and then exit
    Test,
}

#[derive(Parser)]
#[command(
    name = "harness",
    about = "Ask LLMs about stuff",
    subcommand_required(false)
)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

const DEFAULT_SYS_PROMPT: &str = "You are a helpful assistant using the qwen4 model with 16k token context. (About 55 KB of text)";

const NO_TOOLS: &str =
    "The user hasn't selected Plan Mode nor Build Mode, so you may not have any tools.";

async fn main_run(cli: RunCli) -> Result<()> {
    if cli.plan && cli.build {
        bail!("You must pick build XOR plan, not both");
    }

    let ollama = Ollama::builder()
        .host("http://192.168.1.21")
        .port(11434)
        .build();

    let system_prompt = std::fs::read_to_string("reference/README.md")
        .unwrap_or_else(|_| DEFAULT_SYS_PROMPT.to_string());

    let tool_prompt = if cli.plan {
        "The user has selected Plan Mode, so you can read local files and fetch web pages, but you cannot edit or compile code."
    } else if cli.build {
        "The user has selected Build Mode, so you can edit local files, but you cannot fetch web pages nor compile code."
    } else {
        NO_TOOLS
    };

    let history = vec![
        ChatMessage::system(system_prompt),
        ChatMessage::system(tool_prompt.into()),
    ];

    let (input_tx, mut input_rx) = mpsc::channel(1);
    let signal_tx = input_tx.clone();

    let _stdin_thread = std::thread::spawn(move || pump_stdin(input_tx));

    let _ctrl_c_task: tokio::task::JoinHandle<Result<(), anyhow::Error>> =
        tokio::task::spawn(async move {
            loop {
                tokio::signal::ctrl_c().await?;
                let _ = signal_tx.try_send(app::Input::Interrupt);
            }
        });

    let state = state::StateMachine::new(history);

    let tools = if cli.plan {
        tools::ToolSpace::new_plan()
    } else if cli.build {
        tools::ToolSpace::new_build()
    } else {
        tools::ToolSpace::default()
    };

    let mut app = app::App {
        ollama: ollama_api::Api::new(ollama),
        state,
        stdout: io::stdout(),
        tools,
    };

    if let Some(prompt) = cli.prompt {
        app.handle_stdin(prompt)?;
    }

    while let ControlFlow::Continue(_) = app.step(&mut input_rx).await? {}

    // Optional: clean-up
    println!();

    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Command::Run(cli) => main_run(cli).await,
        Command::Test => api_test::run().await,
    }
}
