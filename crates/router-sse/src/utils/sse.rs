//! SSE constants and framing.
//!
//! Frames are byte-compared downstream, so the two `\n\n` terminators and the
//! `"data: "` prefix (space included) are part of the contract, not cosmetics.
//!
//! `chat_chunk_sse` is deliberately a thin wrapper over
//! `translator::concerns::primitives::build_chunk`: both emit exactly the same
//! object, and a second hand-rolled copy is a key-order divergence waiting to
//! happen.

use crate::executors::executor::ByteStream;
use bytes::Bytes;
use futures::StreamExt;
use std::io;

/// Bounds the unfinished record retained while reading upstream SSE.
pub(crate) const MAX_SSE_RECORD_BYTES: usize = 16 * 1024 * 1024;

/// Only applies to streams being assembled into a single JSON response.
/// Live stream forwarding has separate record and idle limits.
pub(crate) struct BufferedSse {
    stream: ByteStream,
    remaining: usize,
}

impl BufferedSse {
    pub(crate) fn new(stream: ByteStream) -> Self {
        Self {
            stream,
            remaining: 128 * 1024 * 1024,
        }
    }

    pub(crate) async fn next_chunk(&mut self) -> io::Result<Option<Bytes>> {
        let chunk = tokio::time::timeout(
            crate::runtime_config::RESPONSES_JSON_IDLE_TIMEOUT,
            self.stream.next(),
        )
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "upstream SSE stream stalled"))?
        .transpose()?;
        if let Some(bytes) = &chunk {
            self.remaining = self.remaining.checked_sub(bytes.len()).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "buffered SSE response too large",
                )
            })?;
        }
        Ok(chunk)
    }
}

/// `SSE_DONE`.
pub const SSE_DONE: &str = "data: [DONE]\n\n";

/// `SSE_HEADERS_CORS`: the client-facing variant, permissive origin added.
pub const SSE_HEADERS_CORS: [(&str, &str); 4] = [
    ("Content-Type", "text/event-stream"),
    ("Cache-Control", "no-cache"),
    ("Connection", "keep-alive"),
    ("Access-Control-Allow-Origin", "*"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn assembled_sse_counts_bytes_across_events() {
        let chunks =
            futures::stream::iter([Ok(Bytes::from_static(b"abc")), Ok(Bytes::from_static(b"x"))]);
        let mut stream = BufferedSse {
            stream: Box::pin(chunks),
            remaining: 3,
        };
        assert_eq!(stream.next_chunk().await.unwrap().unwrap().as_ref(), b"abc");
        assert_eq!(
            stream.next_chunk().await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn done_sentinel_is_byte_exact() {
        assert_eq!(SSE_DONE, "data: [DONE]\n\n");
    }

    #[test]
    fn header_lists_keep_the_expected_order_and_casing() {
        assert_eq!(SSE_HEADERS_CORS[0], ("Content-Type", "text/event-stream"));
        assert_eq!(SSE_HEADERS_CORS[1], ("Cache-Control", "no-cache"));
        assert_eq!(SSE_HEADERS_CORS[2], ("Connection", "keep-alive"));
        assert_eq!(SSE_HEADERS_CORS[3], ("Access-Control-Allow-Origin", "*"));
    }
}
