//! Sans-I/O state machine and logic
//!
//! Mostly for gathering response chunks into a full response and then storing that into history

use ollama_rs::generation::{
    chat::{ChatMessage, ChatMessageResponse},
    tools::ToolCall,
};

#[derive(Default)]
pub(crate) struct PartialResponse {
    pub(crate) content: String,
    pub(crate) thinking: String,
    pub(crate) tool_calls: Vec<ToolCall>,
}

impl PartialResponse {
    fn is_empty(&self) -> bool {
        self.content.is_empty() && self.thinking.is_empty() && self.tool_calls.is_empty()
    }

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
    partial_resp: PartialResponse,
}

impl StateMachine {
    pub(crate) fn new(history: Vec<ChatMessage>) -> Self {
        Self {
            history,
            output_buf: Default::default(),
            partial_resp: Default::default(),
        }
    }

    pub(crate) fn end_generation(&mut self) -> Option<&ChatMessage> {
        if self.partial_resp.is_empty() {
            eprintln!(
                "(Experimental: Removing the last message from history because generation was canceled before any response chunks came back)"
            );
            self.history.pop();
            return None;
        }

        let msg = std::mem::take(&mut self.partial_resp).close();
        if let Some(msg) = msg {
            self.history.push(msg);
        }
        self.history.last()
    }

    pub(crate) fn handle_response(&mut self, mut msg: ChatMessageResponse) -> Option<&ChatMessage> {
        let is_done = msg.done_reason.is_some();
        self.partial_resp.push(&mut msg.message);
        if is_done { self.end_generation() } else { None }
    }
}
