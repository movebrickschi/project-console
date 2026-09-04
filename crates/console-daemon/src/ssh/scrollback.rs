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
            if !selected.is_empty() && bytes + chunk.data_base64.len() > byte_limit {
                return (selected, true);
            }
            bytes += chunk.data_base64.len();
            selected.push(chunk.clone());
        }
        (selected, false)
    }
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

        let (chunks, more) = buffer.chunks_after(Some(1), 8);
        assert_eq!(
            chunks.iter().map(|chunk| chunk.seq).collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert!(more);

        let (chunks, more) = buffer.chunks_after(Some(3), 8);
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
