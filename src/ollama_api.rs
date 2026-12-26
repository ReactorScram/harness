//! Handles I/O and cancellation for calls to the Ollama API

use anyhow::{Result, ensure};
use ollama_rs::generation::chat::{
    ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
};
use ollama_rs::{Ollama, error::OllamaError};
use tokio::sync::oneshot;
use tokio_stream::StreamExt;

enum State {
    Idle,
    Requesting(oneshot::Receiver<Result<ChatMessageResponseStream, OllamaError>>),
    Responding(ChatMessageResponseStream),
}

enum Event {
    /// FIXME: This way the business logic can handle history and partial responses entirely
    Chunk(Option<Result<ChatMessageResponse, OllamaError>>),
    Responding,
}

struct Api {
    ollama: Ollama,
    state: State,
}

impl Api {
    /// Cancels any ongoing I/O and returns to Idle state.
    fn cancel(&mut self) {
        match self.state {
            State::Idle => {}
            State::Requesting(_) => {
                self.state = State::Idle;
            }
            State::Responding(_) => {
                self.state = State::Idle;
            }
        }
    }

    /// Starts a request if possible
    fn request(&mut self, req: ChatMessageRequest) -> Result<()> {
        ensure!(matches!(self.state, State::Idle));
        // FIXME: Start request but do a `tokio::spawn` with a cloned Ollama instance so we don't await

        let (tx, rx) = oneshot::channel();
        let ollama = self.ollama.clone();
        tokio::task::spawn(async move {
            let resp = ollama.send_chat_messages_stream(req).await;
            let _ = tx.send(resp);
        });
        self.state = State::Requesting(rx);
        Ok(())
    }

    /// Waits for any event - HTTP status, response chunk, error, etc.
    async fn event(&mut self) -> Result<Event> {
        match &mut self.state {
            State::Idle => std::future::pending().await,
            State::Requesting(rx) => {
                let x = rx.await??;
                self.state = State::Responding(x);
                Ok(Event::Responding)
            }
            State::Responding(stream) => {
                let resp = stream.next().await;
                Ok(Event::Chunk(resp))
            }
        }
    }
}
