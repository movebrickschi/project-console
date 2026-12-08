//! Bounded per-session terminal scrollback used for GUI re-attachment.
//!
//! The buffer keeps the newest chunks within a byte budget. Sequence numbers
//! stay monotonic, so a client can detect what it missed and replay from the
//! oldest retained chunk.

use std::collections::VecDeque;

use console_proto::SshDataChunk;

pub(crate) struct ScrollbackBuffer {
    chunks: VecDeque<SshDataChunk>,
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

    /// Appends a chunk and evicts the oldest ones beyond the byte budget.
    pub(crate) fn push(&mut self, chunk: SshDataChunk) {
        self.total_bytes += chunk.data_base64.len();
        self.chunks.push_back(chunk);
        while self.total_bytes > self.limit_bytes && self.chunks.len() > 1 {
            if let Some(evicted) = self.chunks.pop_front() {
                self.total_bytes -= evicted.data_base64.len();
            }
        }
    }

    /// Oldest sequence number that can still be replayed.
    pub(crate) fn first_available_seq(&self) -> Option<u64> {
        self.chunks.front().map(|chunk| chunk.seq)
    }

    /// Lowers the budget to `limit_bytes` and evicts down to it right away.
    ///
    /// A session that has ended will never produce another byte, but its tab
    /// stays until the operator dismisses it, so the full buffer would sit in
    /// the daemon indefinitely. Keeping the tail preserves what the terminal
    /// needs to show — the last screens and the error that ended it.
    pub(crate) fn shrink_to(&mut self, limit_bytes: usize) {
        self.limit_bytes = self.limit_bytes.min(limit_bytes);
        while self.total_bytes > self.limit_bytes && self.chunks.len() > 1 {
            if let Some(evicted) = self.chunks.pop_front() {
                self.total_bytes -= evicted.data_base64.len();
            }
        }
        self.chunks.shrink_to_fit();
    }

    /// Returns retained chunks after `after_seq`, capped to `byte_limit` of
    /// encoded payload per call. The boolean reports whether more remain.
    pub(crate) fn chunks_after(
        &self,
        after_seq: Option<u64>,
        byte_limit: usize,
    ) -> (Vec<SshDataChunk>, bool) {
        let mut selected = Vec::new();
        let mut bytes = 0_usize;
        for chunk in &self.chunks {
            if let Some(after) = after_seq
                && chunk.seq <= after
            {
                continue;
            }
            // Always return at least one chunk so a single oversized chunk
            // cannot stall the replay loop.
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
fn encoded_len(chunk: &SshDataChunk) -> usize {
    serde_json::to_vec(chunk).map_or(chunk.data_base64.len() + 128, |encoded| encoded.len()) + 1
}

#[cfg(test)]
mod tests {
    use console_proto::SshSessionId;

    use super::*;

    fn chunk(seq: u64, payload: &str) -> SshDataChunk {
        SshDataChunk {
            session_id: SshSessionId::new("session"),
            seq,
            data_base64: payload.to_owned(),
        }
    }

    #[test]
    fn evicts_oldest_chunks_beyond_the_budget() {
        let mut buffer = ScrollbackBuffer::new(8);
        buffer.push(chunk(1, "aaaa"));
        buffer.push(chunk(2, "bbbb"));
        buffer.push(chunk(3, "cccc"));
        assert_eq!(buffer.first_available_seq(), Some(2));
        let (chunks, more) = buffer.chunks_after(None, usize::MAX);
        assert_eq!(
            chunks.iter().map(|chunk| chunk.seq).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert!(!more);
    }

    #[test]
    fn keeps_the_newest_chunk_even_when_it_exceeds_the_budget() {
        let mut buffer = ScrollbackBuffer::new(4);
        buffer.push(chunk(1, "aaaa"));
        buffer.push(chunk(2, "bbbbbbbbbb"));
        assert_eq!(buffer.first_available_seq(), Some(2));
    }

    #[test]
    fn shrinking_keeps_the_tail_and_holds_the_smaller_budget() {
        let mut buffer = ScrollbackBuffer::new(usize::MAX);
        buffer.push(chunk(1, "aaaa"));
        buffer.push(chunk(2, "bbbb"));
        buffer.push(chunk(3, "cccc"));

        buffer.shrink_to(4);
        assert_eq!(buffer.first_available_seq(), Some(3));

        // The lowered budget stays lowered; a later shrink cannot raise it.
        buffer.shrink_to(usize::MAX);
        buffer.push(chunk(4, "dddd"));
        assert_eq!(buffer.first_available_seq(), Some(4));
    }

    #[test]
    fn replays_after_a_watermark_with_a_byte_limit() {
        let mut buffer = ScrollbackBuffer::new(usize::MAX);
        buffer.push(chunk(1, "aaaa"));
        buffer.push(chunk(2, "bbbb"));
        buffer.push(chunk(3, "cccc"));
        buffer.push(chunk(4, "dddd"));

        let two = encoded_len(&chunk(2, "bbbb")) * 2;
        let (chunks, more) = buffer.chunks_after(Some(1), two);
        assert_eq!(
            chunks.iter().map(|chunk| chunk.seq).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert!(more);

        let (chunks, more) = buffer.chunks_after(Some(3), two);
        assert_eq!(
            chunks.iter().map(|chunk| chunk.seq).collect::<Vec<_>>(),
            vec![4]
        );
        assert!(!more);
    }

    #[test]
    fn returns_an_oversized_chunk_alone() {
        let mut buffer = ScrollbackBuffer::new(usize::MAX);
        buffer.push(chunk(1, "aaaaaaaaaaaaaaaa"));
        buffer.push(chunk(2, "bb"));
        let (chunks, more) = buffer.chunks_after(None, 4);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].seq, 1);
        assert!(more);
    }
}

#[cfg(test)]
mod attach_page_tests {
    use base64::Engine as _;
    use console_proto::{MAX_FRAME_BYTES, SshSessionId};

    use super::*;

    /// Tiny redraw bursts like a TUI spinner/status line: cursor moves,
    /// truecolor SGR, a braille glyph and a reset, a few dozen bytes each.
    fn spinner_frame(seq: u64) -> SshDataChunk {
        const GLYPHS: [&str; 4] = ["\u{280b}", "\u{2819}", "\u{2839}", "\u{2838}"];
        let frame = format!(
            "\x1b[?25l\x1b[{row};1H\x1b[2K\x1b[38;2;120;200;255m{glyph}\x1b[0m \x1b[1;38;5;214mThinking\x1b[0m\x1b[?25h",
            row = 20 + seq % 5,
            glyph = GLYPHS[(seq % 4) as usize],
        );
        SshDataChunk {
            session_id: SshSessionId::new("0f6c2a8e-6a3b-4b0e-9c41-2d6f1e9b7a55"),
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
