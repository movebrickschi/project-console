//! Bounded per-session local-console scrollback used for GUI re-attachment.

use std::collections::VecDeque;

use console_proto::ShellDataChunk;

pub(crate) struct ScrollbackBuffer {
    chunks: VecDeque<ShellDataChunk>,
    total_bytes: usize,
    limit_bytes: usize,
}

impl ScrollbackBuffer {
    pub(crate) fn new(limit_bytes: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            total_bytes: 0,
            limit_bytes,
        }
    }

    pub(crate) fn push(&mut self, chunk: ShellDataChunk) {
        self.total_bytes += chunk.data_base64.len();
        self.chunks.push_back(chunk);
        while self.total_bytes > self.limit_bytes && self.chunks.len() > 1 {
            if let Some(evicted) = self.chunks.pop_front() {
                self.total_bytes -= evicted.data_base64.len();
            }
        }
    }

    pub(crate) fn first_available_seq(&self) -> Option<u64> {
        self.chunks.front().map(|chunk| chunk.seq)
    }

    /// Lowers the budget to `limit_bytes` and evicts down to it right away.
    ///
    /// An ended console will never produce another byte, but its tab stays
    /// until the operator dismisses it. Keeping the tail preserves what the
    /// terminal needs to show without holding the full buffer.
    pub(crate) fn shrink_to(&mut self, limit_bytes: usize) {
        self.limit_bytes = self.limit_bytes.min(limit_bytes);
        while self.total_bytes > self.limit_bytes && self.chunks.len() > 1 {
            if let Some(evicted) = self.chunks.pop_front() {
                self.total_bytes -= evicted.data_base64.len();
            }
        }
        self.chunks.shrink_to_fit();
    }

    pub(crate) fn chunks_after(
        &self,
        after_seq: Option<u64>,
        byte_limit: usize,
    ) -> (Vec<ShellDataChunk>, bool) {
        let mut selected = Vec::new();
        let mut bytes = 0_usize;
        for chunk in &self.chunks {
            if let Some(after) = after_seq
                && chunk.seq <= after
            {
                continue;
            }
            if !selected.is_empty() && bytes + chunk.data_base64.len() > byte_limit {
                return (selected, true);
            }
            bytes += chunk.data_base64.len();
            selected.push(chunk.clone());
        }
        (selected, false)
    }
}
