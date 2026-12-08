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
            let size = encoded_len(chunk);
            if !selected.is_empty() && bytes + size > byte_limit {
                return (selected, true);
            }
            bytes += size;
            selected.push(chunk.clone());
        }
        (selected, false)
    }
}

/// Bytes `chunk` adds to a serialized attach reply: its whole JSON object plus
/// the separating comma. Budgeting only the base64 payload ignores the
/// per-chunk `sessionId`/`seq` envelope, which dominates when a TUI emits
/// thousands of tiny redraws and pushed attach pages past the IPC frame limit.
fn encoded_len(chunk: &ShellDataChunk) -> usize {
    serde_json::to_vec(chunk).map_or(chunk.data_base64.len() + 128, |encoded| encoded.len()) + 1
}

#[cfg(test)]
mod attach_page_tests {
    use base64::Engine as _;
    use console_proto::{MAX_FRAME_BYTES, ShellSessionId};

    use super::*;

    /// Tiny redraw bursts like a TUI spinner/status line: cursor moves,
    /// truecolor SGR, a braille glyph and a reset, a few dozen bytes each.
    fn spinner_frame(seq: u64) -> ShellDataChunk {
        const GLYPHS: [&str; 4] = ["\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}"];
        let frame = format!(
            "\x1b[?25l\x1b[{row};1H\x1b[2K\x1b[38;2;120;200;255m{glyph}\x1b[0m \x1b[1;38;5;214mThinking\x1b[0m\x1b[?25h",
            row = 20 + seq % 5,
            glyph = GLYPHS[(seq % 4) as usize],
        );
        ShellDataChunk {
            session_id: ShellSessionId::new("0f6c2a8e-6a3b-4b0e-9c41-2d6f1e9b7a55"),
            seq,
            data_base64: base64::engine::general_purpose::STANDARD.encode(frame),
        }
    }

    #[test]
    fn attach_pages_of_tiny_ansi_redraws_stay_under_the_frame_limit() {
        let limit = MAX_FRAME_BYTES / 2;
        let mut buffer = ScrollbackBuffer::new(2 * 1024 * 1024);
        let mut seq = 0;
        while buffer.first_available_seq() != Some(2) {
            seq += 1;
            buffer.push(spinner_frame(seq));
        }

        let mut after = None;
        let mut next_expected = 2;
        let mut pages = 0;
        loop {
            let (page, more) = buffer.chunks_after(after, limit);
            pages += 1;
            let encoded = serde_json::to_vec(&page).unwrap().len();
            assert!(
                encoded <= limit,
                "page {pages} serialized to {encoded} bytes"
            );
            for chunk in &page {
                assert_eq!(chunk.seq, next_expected, "pages must be contiguous");
                next_expected += 1;
            }
            after = page.last().map(|chunk| chunk.seq);
            if !more {
                break;
            }
        }
        assert_eq!(next_expected, seq + 1, "every retained chunk is replayed");
        assert!(pages > 4, "a 2 MiB ring of tiny chunks spans several pages");

        // The old base64-only budget packed enough chunks to overshoot it.
        let mut payload = 0;
        let old_page: Vec<_> = buffer
            .chunks
            .iter()
            .take_while(|chunk| {
                payload += chunk.data_base64.len();
                payload <= limit
            })
            .cloned()
            .collect();
        assert!(serde_json::to_vec(&old_page).unwrap().len() > limit);
    }
}
