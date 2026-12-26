//! Handles I/O and cancellation for calls to the Ollama API

use anyhow::{Result, bail, ensure};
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

pub(crate) struct Api {
    ollama: Ollama,
    state: State,
}

impl Api {
    pub(crate) fn new(ollama: Ollama) -> Self {
        Self {
            ollama,
            state: State::Idle,
        }
    }

    /// Cancels any ongoing I/O and returns to Idle state.
    pub(crate) fn cancel(&mut self) {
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

    pub(crate) fn is_idle(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    /// Starts a request if possible
    pub(crate) fn request(&mut self, req: ChatMessageRequest) -> Result<()> {
        ensure!(self.is_idle());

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
    pub(crate) async fn event(
        &mut self,
    ) -> Result<Option<Result<ChatMessageResponse, OllamaError>>> {
        match &mut self.state {
            State::Idle => std::future::pending().await,
            State::Requesting(rx) => {
                let x = rx.await??;
                self.state = State::Responding(x);
                // dumb little hack
                match &mut self.state {
                    State::Responding(stream) => Ok(stream.next().await),
                    _ => bail!(
                        "error_561529614, impossible, set state to Responding but then it wasn't Responding"
                    ),
                }
            }
            State::Responding(stream) => {
                let chunk = stream.next().await;
                if chunk.is_none() {
                    self.state = State::Idle;
                }
                Ok(chunk)
            }
        }
    }
}
