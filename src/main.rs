use anyhow::Result;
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
        if line.is_empty() {
            return Ok(());
        }
        tx.blocking_send(app::Input::Stdin(line))?;
    }
}

#[derive(Parser)]
struct RunCli {
    /// An initial prompt to send before interactive input
    prompt: Option<String>,

    /// Enable web fetch tools. Think hard about opsec. A sufficiently evil AI can exfiltrate data through GET requests alone. A very evil AI can break a lot if `web` and `disk_write` are both enabled.
    #[arg(long)]
    web: bool,

    /// Enable disk read tools like `grep`, `ls`, `read_lines` needed for the AI to read code or other text files.
    #[arg(long)]
    disk_read: bool,

    /// Enable disk write tools like `edit_lines` needed for code writing. This implicitly enables `disk_read`. I recommend to keep web access OFF if disk writes are on.
    #[arg(long)]
    disk_write: bool,

    /// Ollama API host
    #[arg(long)]
    host: Option<String>,

    /// Path to system prompt file.
    #[arg(long)]
    sys_prompt_path: Option<String>,
}

#[derive(Parser)]
struct LsCli {
    #[arg(long)]
    after: Option<String>,
    path: Option<String>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Runs the 'ls' tool for debugging
    Ls(LsCli),
    /// Run interactively with stdin and stdout
    Run(RunCli),
    /// Run self-tests using the Ollama API and then exit
    Test(api_test::Cli),
}

const GIT_VERSION: &str = env!("VERGEN_GIT_DESCRIBE");

#[derive(Parser)]
#[command(about = "Ask LLMs about stuff", version = GIT_VERSION)]
struct Cli {
    #[command(subcommand)]
    cmd: Command,
}

const DEFAULT_SYS_PROMPT: &str = "You are a helpful assistant using the qwen4 model in 'scram_harness' with 16k token context. Use grep with `fn |mod|struct ` to index Rust files (.rs) before reading small slices. Don't read the whole file, you'll run out of context. Never read an entire source file. Use grep to locate function or struct boundaries first, then read narrow slices around those line numbers to preserve your context window. Stop and give the user a turn after every tool call. At most 200 cumulative lines may be read from any single file in a session. Once you hit the 200 line budget, you must stop reading the file and check with the user or work from what you have. You may re-read a file only if you can state what new information you need that you didn't already have. Reading additional consecutive line ranges of the same file to consume it end-to-end requires user permission. Before each read, state which symbols or patterns you're looking for.";

async fn main_run(cli: RunCli) -> Result<()> {
    let ollama = Ollama::builder()
        .host(cli.host.as_deref().unwrap_or("http://127.0.0.1"))
        .port(11434)
        .build();

    let system_prompt = if let Some(path) = cli.sys_prompt_path {
        std::fs::read_to_string(path)?
    } else {
        DEFAULT_SYS_PROMPT.to_string()
    };

    let disk_prompt = if cli.disk_write {
        "You can read and write files in the current directory."
    } else if cli.disk_read {
        "You can read files in the current directory. To write or edit files, put the new content in a code block and the user will review and paste it in."
    } else {
        "Your file access is disabled."
    };
    let web_prompt = if cli.web {
        "You can GET web pages from an allowlist of domains."
    } else {
        "Your web access is disabled."
    };

    let history = vec![ChatMessage::system(
        [system_prompt.as_str(), disk_prompt, web_prompt].join("\n"),
    )];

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

    let mut tools = tools::ToolSpace::default();
    if cli.web {
        tools.enable_web();
    }
    if cli.disk_read {
        tools.enable_disk_read();
    }
    if cli.disk_write {
        tools.enable_disk_read();
        tools.enable_disk_write();
    }

    let mut app = app::App {
        ollama: ollama_api::Api::new(ollama),
        state,
        stdout: io::stdout(),
        tools,
    };

    if let Some(prompt) = cli.prompt {
        app.handle_stdin(&prompt)?;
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
        Command::Ls(cli) => {
            let s = tools::ls::call(tools::ls::Params {
                after: cli.after,
                path: cli.path,
            })?;
            println!("{s}");
            Ok(())
        }
        Command::Run(cli) => main_run(cli).await,
        Command::Test(cli) => api_test::run(cli).await,
    }
}
