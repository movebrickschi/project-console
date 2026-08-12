//! Length-limited newline-delimited JSON framing for the client side.

use console_proto::MAX_FRAME_BYTES;
use serde::Serialize;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::ClientError;

/// Reads one NDJSON frame without allowing an unbounded allocation.
pub(crate) async fn read_frame<R>(reader: &mut R) -> Result<Option<Vec<u8>>, ClientError>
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
                Err(ClientError::Protocol(
                    "daemon stream ended in the middle of a frame".to_owned(),
                ))
            };
        }

        if let Some(newline_index) = available.iter().position(|byte| *byte == b'\n') {
            if frame.len() + newline_index > MAX_FRAME_BYTES {
                return Err(ClientError::Protocol(format!(
                    "daemon frame exceeds the {MAX_FRAME_BYTES}-byte limit"
                )));
            }
            frame.extend_from_slice(&available[..newline_index]);
            reader.consume(newline_index + 1);
            if frame.last() == Some(&b'\r') {
                frame.pop();
            }
            return Ok(Some(frame));
        }

        if frame.len() + available.len() > MAX_FRAME_BYTES {
            return Err(ClientError::Protocol(format!(
                "daemon frame exceeds the {MAX_FRAME_BYTES}-byte limit"
            )));
        }
        let consumed = available.len();
        frame.extend_from_slice(available);
        reader.consume(consumed);
    }
}

/// Serializes one value into a single NDJSON frame.
pub(crate) fn encode_frame<T>(value: &T) -> Result<Vec<u8>, ClientError>
where
    T: Serialize + ?Sized,
{
    let mut encoded = serde_json::to_vec(value)?;
    if encoded.len() >= MAX_FRAME_BYTES {
        return Err(ClientError::Protocol(format!(
            "request exceeds the {MAX_FRAME_BYTES}-byte frame limit"
        )));
    }
    encoded.push(b'\n');
    Ok(encoded)
}

/// Writes an already encoded frame.
pub(crate) async fn write_frame<W>(writer: &mut W, frame: &[u8]) -> Result<(), ClientError>
where
    W: AsyncWrite + Unpin,
{
    writer.write_all(frame).await?;
    writer.flush().await?;
    Ok(())
}
