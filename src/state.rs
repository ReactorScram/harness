//! Sans-I/O state machine and logic

use ollama_rs::generation::{chat::ChatMessage, tools::ToolCall};

pub(crate) struct PartialResponse {
    pub(crate) content: String,
    pub(crate) thinking: String,
    pub(crate) tool_calls: Vec<ToolCall>,
}

impl PartialResponse {
    pub(crate) fn close(self) -> Option<ChatMessage> {
        let Self {
            content,
            thinking,
            tool_calls,
        } = self;

        let thinking = if thinking.is_empty() {
            None
        } else {
            Some(thinking)
        };

        if content.is_empty() && tool_calls.is_empty() && thinking.is_none() {
            return None;
        }

        Some(ChatMessage {
            role: ollama_rs::generation::chat::MessageRole::Assistant,
            content,
            tool_calls,
            images: None,
            thinking,
            tool_name: None,
            tool_call_id: None,
        })
    }

    /// Append a message chunk to a partial response
    ///
    /// consumes the tool calls
    pub(crate) fn push(&mut self, msg: &mut ChatMessage) {
        self.content.push_str(&msg.content);
        if let Some(thinking) = msg.thinking.as_ref() {
            self.thinking.push_str(thinking);
        }
        self.tool_calls.append(&mut msg.tool_calls);
    }
}

/// Sans-I/O state machine for the harness
pub(crate) struct StateMachine {
    pub(crate) history: Vec<ChatMessage>,
    pub(crate) output_buf: Vec<String>,
    pub(crate) partial_resp: Option<PartialResponse>,
}

impl StateMachine {
    pub(crate) fn cancel_generation(&mut self) {
        let Some(response) = self.partial_resp.take() else {
            eprintln!("error_666834826, Can't cancel if we're not generating");
            return;
        };
        if let Some(msg) = response.close() {
            self.history.push(msg);
        }
    }
}
