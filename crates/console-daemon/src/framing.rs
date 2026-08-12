//! Length-limited newline-delimited JSON framing.

use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::{DaemonError, DaemonResult};
use console_proto::MAX_FRAME_BYTES;

/// Reads one NDJSON frame without allowing an unbounded allocation.
pub(crate) async fn read_frame<R>(reader: &mut R) -> DaemonResult<Option<Vec<u8>>>
where
    R: AsyncBufRead + Unpin,
{
    let mut frame = Vec::new();

    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if frame.is_empty() {
                Ok(None)
            } else {
                Err(DaemonError::UnterminatedFrame)
            };
        }

        if let Some(newline_index) = available.iter().position(|byte| *byte == b'\n') {
            if frame.len() + newline_index > MAX_FRAME_BYTES {
                return Err(DaemonError::FrameTooLarge(MAX_FRAME_BYTES));
            }
            frame.extend_from_slice(&available[..newline_index]);
            reader.consume(newline_index + 1);
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            return Ok(Some(frame));
        }

        if frame.len() + available.len() > MAX_FRAME_BYTES {
            return Err(DaemonError::FrameTooLarge(MAX_FRAME_BYTES));
        }
        let consumed = available.len();
        frame.extend_from_slice(available);
        reader.consume(consumed);
    }
}

/// Serializes and writes one NDJSON frame.
pub(crate) async fn write_frame<W, T>(writer: &mut W, value: &T) -> DaemonResult<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize + ?Sized,
{
    let encoded = serde_json::to_vec(value)?;
    if encoded.len() > MAX_FRAME_BYTES {
        return Err(DaemonError::FrameTooLarge(MAX_FRAME_BYTES));
    }
    writer.write_all(&encoded).await?;
    writer.write_all(b"\n").await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::io::BufReader;

    use super::*;

    #[tokio::test]
    async fn enforces_the_frame_size_limit() {
        let mut allowed = vec![b'x'; MAX_FRAME_BYTES];
        allowed.push(b'\n');
        let mut allowed_reader = BufReader::new(allowed.as_slice());
        let frame = read_frame(&mut allowed_reader)
            .await
            .expect("a frame at the limit should be accepted")
            .expect("one frame should be present");
        assert_eq!(frame.len(), MAX_FRAME_BYTES);

        let mut oversized = vec![b'x'; MAX_FRAME_BYTES + 1];
        oversized.push(b'\n');
        let mut oversized_reader = BufReader::new(oversized.as_slice());
        assert!(matches!(
            read_frame(&mut oversized_reader).await,
            Err(DaemonError::FrameTooLarge(MAX_FRAME_BYTES))
        ));
    }
}
