//! Handles I/O and cancellation for calls to the Ollama API

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use ollama_rs::generation::chat::{
    ChatMessageResponse, ChatMessageResponseStream, request::ChatMessageRequest,
};
use ollama_rs::{Ollama, error::OllamaError};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tokio_stream::StreamExt;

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
    async fn event(&mut self) -> Result<Option<Result<ChatMessageResponse, OllamaError>>> {
        match self {
            State::Idle => std::future::pending().await,
            State::Requesting { rx, start_time } => {
                let x = rx.await??;
                dbg!(start_time.elapsed());
                *self = State::Responding(x);
                // dumb little hack
                match self {
                    State::Responding(stream) => Ok(stream.next().await),
                    _ => bail!(
                        "error_561529614, impossible, set state to Responding but then it wasn't Responding"
                    ),
                }
            }
            State::Responding(stream) => {
                let chunk = stream.next().await;
                if chunk.is_none() {
                    *self = State::Idle;
                }
                Ok(chunk)
            }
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
    ollama: Ollama,
    state: State,
    time_estimator: TimeEstimator,
}

impl Api {
    pub(crate) fn new(ollama: Ollama) -> Self {
        Self {
            ollama,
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
        matches!(self.state, State::Idle)
    }

    /// Starts a request if possible
    pub(crate) fn request(&mut self, req: ChatMessageRequest) -> Result<()> {
        ensure!(self.is_idle());

        let (tx, rx) = oneshot::channel();
        let ollama = self.ollama.clone();
        let req_len = serde_json::to_string(&req)?.len();
        let ttfb_estimate = self.time_estimator.handle_request(req_len);
        dbg!(req_len, ttfb_estimate);
        tokio::task::spawn(async move {
            let resp = ollama.send_chat_messages_stream(req).await;
            let _ = tx.send(resp);
        });
        self.state = State::Requesting {
            rx,
            start_time: Instant::now(),
        };
        Ok(())
    }

    /// Waits for any event - HTTP status, response chunk, error, etc.
    pub(crate) async fn event(
        &mut self,
    ) -> Result<Option<Result<ChatMessageResponse, OllamaError>>> {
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
