//! End-to-end tests using a real Ollama API, helpful for optimizing the tools and prompts

use anyhow::{Result, bail};
use clap::Parser;
use ollama_rs::{
    Ollama,
    generation::{chat::ChatMessage, images::Image},
};
use tokio::{io::AsyncWriteExt as _, time::Instant};

use crate::{ollama_api, state};

#[derive(Parser)]
pub(crate) struct Cli {
    /// Ollama API host
    #[arg(long)]
    host: Option<String>,
}

struct App {
    ollama: ollama_api::Api,
    state: state::StateMachine,
    timer: Instant,
}

impl App {
    async fn infer(&mut self) -> Result<()> {
        eprintln!("{:?} Sending request", self.timer.elapsed());
        assert!(self.ollama.is_idle());
        let req = self
            .ollama
            .build_request(self.state.history.clone(), vec![]);
        let ttfb_estimate = self.ollama.request(req)?;
        assert!(!self.ollama.is_idle());
        dbg!(ttfb_estimate);

        let mut was_thinking = false;
        let mut stdout = tokio::io::stdout();
        while let Some(chunk) = self.ollama.next().await? {
            let msg = &chunk.message;
            if msg.thinking.is_some() && !msg.content.is_empty() {
                bail!(
                    "error_967115230, ReactorScram never saw a message chunk with both thinking and content"
                );
            }

            if let Some(thinking) = msg.thinking.as_deref() {
                was_thinking = true;
                stdout.write_all(thinking.as_bytes()).await?;
                stdout.flush().await?;
            } else {
                if was_thinking {
                    was_thinking = false;
                    stdout.write_all(b"\n(Done thinking)\n").await?;
                }
                stdout.write_all(msg.content.as_bytes()).await?;
                stdout.flush().await?;
            }

            if let Some(final_data) = &chunk.final_data {
                dbg!(final_data);
            }

            self.state.handle_response(chunk);
        }
        eprintln!();
        eprintln!("{:?} Response finished", self.timer.elapsed());
        stdout.write_all(b"\n").await?;
        stdout.flush().await?;
        Ok(())
    }
}

pub(crate) async fn run(cli: Cli) -> Result<()> {
    let timer = Instant::now();

    let ollama = Ollama::builder()
        .host(cli.host.as_deref().unwrap_or("http://127.0.0.1"))
        .port(11434)
        .build();
    let mut ollama = ollama_api::Api::new(ollama);
    ollama.seed = Some(36100525);

    let mut app = App {
        ollama,
        state: state::StateMachine::new(vec![]),
        timer,
    };

    let img_msg = ChatMessage::user("What's in this image? Just the facts, no speculation.".into()).add_image(Image::from_base64(r#"UklGRtQAAABXRUJQVlA4TMgAAAAvV4AHABcw//M///MfKAXHjSTHzeqW9r85EBuFz//Fycfwk1EQfAmbJilakBOI6P8E0LH1w8wWlJ1FW0ldUCaypJqpZsFKIalxJDZlYpe1BVeXSha3jHj9Jhc0Sxqy4LJgpZCUM3ZM7IKtoS24ulSywkfZWSF+1Yg07rM3ngLCcIKc0PjhAX9HqcHggTMa/IQBAxrIQyqGHfxpqBggXh6NUA6po82Ku9Sh5O8CP1TcDzVsDf4IvvDA4NHUeaD57TGcIPRA86j5dw=="#));

    app.state.history = vec![
        ChatMessage::system(
            [
                crate::DEFAULT_SYS_PROMPT,
                "You have no tools in this session.",
            ]
            .join("\n"),
        ),
        img_msg,
    ];
    app.infer().await?;

    eprintln!();
    eprintln!("---- PASS ----");

    Ok(())
}
