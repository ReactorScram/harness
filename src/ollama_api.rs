//! Handles I/O and cancellation for calls to the Ollama API
//!
//! Shared between interactive mode and test modes

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use ollama_rs::generation::chat::ChatMessage;
use ollama_rs::generation::chat::{
    ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
};
use ollama_rs::generation::parameters::{KeepAlive, ThinkType, TimeUnit};
use ollama_rs::generation::tools::ToolInfo;
use ollama_rs::models::ModelOptions;
use ollama_rs::{Ollama, error::OllamaError};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_stream::StreamExt;

const MODEL: &str = "qwen4:35b-a3b";

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Requesting {
        rx: oneshot::Receiver<Result<ChatMessageResponseStream, OllamaError>>,
        start_time: Instant,
    },
    Responding(ChatMessageResponseStream),
}

impl State {
    /// True if the API is idle and `Self::event()` would always immediately return `Ok(None)`
    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    async fn event_requesting(&mut self) -> Result<Option<ChatMessageResponse>> {
        let Self::Requesting { rx, start_time } = self else {
            bail!("error_818758445");
        };
        let x = rx.await??;
        dbg!(start_time.elapsed());
        *self = Self::Responding(x);
        // dumb little hack
        match self {
            Self::Responding(stream) => Ok(stream.next().await.transpose()?),
            _ => bail!(
                "error_561529614, impossible, set state to Responding but then it wasn't Responding"
            ),
        }
    }

    async fn event_responding(&mut self) -> Result<Option<ChatMessageResponse>> {
        // Goofy way of satisfying the borrow checker
        let Self::Responding(stream) = self else {
            bail!("error_682039592");
        };
        let chunk = stream.next().await;
        let chunk = chunk.transpose()?;

        match &chunk {
            Some(chunk) => {
                if chunk.done_reason.is_some() {
                    *self = Self::Idle;
                }
            }
            None => *self = Self::Idle,
        }
        Ok(chunk)
    }

    async fn event(&mut self) -> Result<Option<ChatMessageResponse>> {
        match self {
            Self::Idle => Ok(None),
            Self::Requesting { .. } => self.event_requesting().await,
            Self::Responding(_) => self.event_responding().await,
        }
    }
}

/// Estimates the time-to-first-byte so the user doesn't think the harness hanged
#[derive(Default)]
struct TimeEstimator {
    last_request: usize,
    in_flight_request: Option<usize>,
}

impl TimeEstimator {
    /// Estimates the time-to-first-byte of a new request, and integrates the request into future estimates
    fn handle_request(&mut self, request_len: usize) -> Duration {
        self.in_flight_request = Some(request_len);

        let new_bytes = (request_len - self.last_request) as u64;

        let constant_us = 0u64;
        let cache_factor_us = 954;
        let new_factor_us = 8045;

        Duration::from_micros(
            constant_us + cache_factor_us * self.last_request as u64 + new_factor_us * new_bytes,
        )
    }

    fn handle_response(&mut self) -> Result<()> {
        self.last_request = std::mem::take(&mut self.in_flight_request)
            .context("Can't do handle_response if we had no in_flight_request")?;
        Ok(())
    }
}

pub(crate) struct Api {
    pub(crate) num_ctx: u64,
    ollama: Ollama,
    pub(crate) seed: Option<i32>,
    state: State,
    time_estimator: TimeEstimator,
}

impl Api {
    pub(crate) fn new(ollama: Ollama) -> Self {
        Self {
            num_ctx: 16_384,
            ollama,
            seed: None,
            state: Default::default(),
            time_estimator: Default::default(),
        }
    }

    /// Cancels any ongoing I/O and returns to Idle state.
    pub(crate) fn cancel(&mut self) {
        match self.state {
            State::Idle => {}
            State::Requesting { rx: _, start_time } => {
                eprintln!("Canceled after {:?}", start_time.elapsed());
                self.state = State::Idle;
            }
            State::Responding(_) => {
                self.state = State::Idle;
            }
        }
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.state.is_idle()
    }

    /// Starts a request if possible, returns the Time-To-First-Byte estimate
    pub(crate) fn request(&mut self, req: ChatMessageRequest) -> Result<Duration> {
        ensure!(self.is_idle());

        let (tx, rx) = oneshot::channel();
        let ollama = self.ollama.clone();
        let req_len = serde_json::to_string(&req)?.len();
        let ttfb_estimate = self.time_estimator.handle_request(req_len);
        tokio::task::spawn(async move {
            let resp = ollama.send_chat_messages_stream(req).await;
            let _ = tx.send(resp);
        });
        self.state = State::Requesting {
            rx,
            start_time: Instant::now(),
        };
        Ok(ttfb_estimate)
    }

    pub(crate) fn build_request(
        &self,
        history: Vec<ChatMessage>,
        tools: Vec<ToolInfo>,
    ) -> ChatMessageRequest {
        let opts = ModelOptions::default().num_ctx(self.num_ctx);
        let opts = if let Some(seed) = self.seed {
            opts.seed(seed)
        } else {
            opts
        };

        ChatMessageRequest::new(MODEL.to_string(), history)
            .keep_alive(KeepAlive::Until {
                time: 2,
                unit: TimeUnit::Hours,
            })
            .options(opts)
            .think(ThinkType::False)
            .tools(tools)
    }

    /// Sets the correct model options and everything for you
    pub(crate) fn request_complex(
        &mut self,
        history: Vec<ChatMessage>,
        tools: Vec<ToolInfo>,
    ) -> Result<Duration> {
        self.request(self.build_request(history, tools))
    }

    /// Waits for any event - HTTP status, response chunk, error, etc.
    ///
    /// Errors are bubbled, HTTP state is handled internally, and response chunks are returned.
    pub(crate) async fn next(&mut self) -> Result<Option<ChatMessageResponse>> {
        let was_requesting = matches!(self.state, State::Requesting { .. });
        let result = self.state.event().await;
        let now_responding = matches!(self.state, State::Responding(_));

        if was_requesting && now_responding {
            self.time_estimator.handle_response()?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn event() {
        let (tx, rx) = oneshot::channel();
        let mut state = State::Requesting {
            rx,
            start_time: Instant::now(),
        };
        let _ = tx.send(Err(OllamaError::Other(":V".to_string())));
        let actual = state.event().await;
        assert!(actual.is_err());

        let (tx, rx) = oneshot::channel();
        let mut state = State::Requesting {
            rx,
            start_time: Instant::now(),
        };
        drop(tx);
        let actual = state.event().await;
        assert!(actual.is_err());
    }
}
