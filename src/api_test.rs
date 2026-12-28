//! End-to-end tests using a real Ollama API, helpful for optimizing the tools and prompts

use anyhow::{Result, bail};
use ollama_rs::{Ollama, generation::chat::ChatMessage};
use tokio::{io::AsyncWriteExt as _, time::Instant};

use crate::{ollama_api, state};

struct App {
    ollama: ollama_api::Api,
    state: state::StateMachine,
    timer: Instant,
}

impl App {
    async fn infer(&mut self) -> Result<()> {
        eprintln!("{:?} Sending request", self.timer.elapsed());
        assert!(self.ollama.is_idle());
        let ttfb_estimate = self
            .ollama
            .request_complex(self.state.history.clone(), vec![])?;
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

            self.state.handle_response(chunk);
        }
        eprintln!();
        eprintln!("{:?} Response finished", self.timer.elapsed());
        stdout.write_all(b"\n").await?;
        stdout.flush().await?;
        Ok(())
    }
}

pub(crate) async fn run() -> Result<()> {
    let timer = Instant::now();

    let ollama = Ollama::builder()
        .host("http://127.0.0.1")
        .port(11434)
        .build();
    let mut ollama = ollama_api::Api::new(ollama);
    ollama.seed = Some(36100525);

    let mut app = App {
        ollama,
        state: state::StateMachine::new(vec![]),
        timer,
    };

    app.state.history = vec![
        ChatMessage::system(crate::DEFAULT_SYS_PROMPT.into()),
        ChatMessage::system("You have no tools in this session.".into()),
        ChatMessage::user("What's your name?".into()),
    ];
    app.infer().await?;
    assert_eq!(app.state.history.len(), 4);
    assert_eq!(
        app.state.history.last().unwrap().content,
        "My name is Qwen. I'm a large language model developed by Tongyi Lab. How can I help you today?"
    );

    eprintln!();
    eprintln!("---- PASS ----");

    Ok(())
}
