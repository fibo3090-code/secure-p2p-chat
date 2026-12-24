use std::io::{Error, ErrorKind, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::MAX_PACKET_SIZE;

/// Send a packet framed as a 4-byte big-endian length, then the payload.
pub async fn send_packet<S>(stream: &mut S, payload: &[u8]) -> Result<()>
where
    S: AsyncWrite + Unpin,
{
    let len = payload.len();
    if len > MAX_PACKET_SIZE {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("payload too large: {} > {}", len, MAX_PACKET_SIZE),
        ));
    }

    // Header (4 bytes big-endian) and payload in ONE write. Two writes let
    // Nagle hold the payload until the header's segment is ACKed, and the
    // receiver delays that ACK: ~40 ms per small message on Linux, up to
    // 200 ms on Windows (audit NET-04). The copy costs less than the AEAD
    // that produced the payload.
    let mut frame = Vec::with_capacity(4 + len);
    frame.extend_from_slice(&(len as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await?;
    stream.flush().await?;

    tracing::trace!("Sent packet: {} bytes", len);
    Ok(())
}

/// Receive a packet framed by [`send_packet`]. Reachable before the handshake by
/// anyone who can connect, so the length is capped and the body read in chunks:
/// a forged prefix cannot make us allocate the whole claimed size up front.
pub async fn recv_packet<S>(stream: &mut S) -> Result<Vec<u8>>
where
    S: AsyncRead + Unpin,
{
    recv_packet_within(stream, MAX_PACKET_SIZE).await
}

/// [`recv_packet`] with a tighter cap, for exchanges whose honest packets are small.
pub async fn recv_packet_within<S>(stream: &mut S, max: usize) -> Result<Vec<u8>>
where
    S: AsyncRead + Unpin,
{
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let total_len = u32::from_be_bytes(header) as usize;

    if total_len > max {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!("packet size exceeds limit: {} > {}", total_len, max),
        ));
    }

    const CHUNK_SIZE: usize = 64 * 1024;
    let mut buf = Vec::with_capacity(CHUNK_SIZE.min(total_len));
    let mut remaining = total_len;

    while remaining > 0 {
        let to_read = remaining.min(CHUNK_SIZE);
        let start = buf.len();
        buf.resize(start + to_read, 0);

        stream.read_exact(&mut buf[start..]).await?;
        remaining -= to_read;
    }

    tracing::trace!("Received packet: {} bytes", total_len);
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NET-04: the header and the payload went out in two writes. With Nagle
    /// on, the payload then waits for the header's ACK, which the receiver
    /// holds on its delayed-ACK timer — about 40 ms per small message on
    /// Linux, up to 200 ms on Windows. One frame is one write.
    #[tokio::test]
    async fn a_frame_is_one_write() {
        struct Writes(Vec<Vec<u8>>);
        impl tokio::io::AsyncWrite for Writes {
            fn poll_write(
                mut self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
                buf: &[u8],
            ) -> std::task::Poll<std::io::Result<usize>> {
                self.0.push(buf.to_vec());
                std::task::Poll::Ready(Ok(buf.len()))
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Ok(()))
            }
            fn poll_shutdown(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Ready(Ok(()))
            }
        }
        let mut w = Writes(Vec::new());
        send_packet(&mut w, b"hello").await.unwrap();
        assert_eq!(w.0, vec![[&5u32.to_be_bytes()[..], b"hello"].concat()]);
    }

    #[tokio::test]
    async fn test_framing_roundtrip() {
        let (mut client, mut server) = tokio::io::duplex(1024);

        let payload = b"Hello, world!";
        tokio::spawn(async move {
            send_packet(&mut client, payload).await.unwrap();
        });
        let received = recv_packet(&mut server).await.unwrap();
        assert_eq!(payload, &received[..]);
    }

    /// The cap is inclusive on both ends: a payload of exactly
    /// `MAX_PACKET_SIZE` is sent and received. A sender stricter than the
    /// receiver (or the reverse) would refuse frames the other side produces.
    #[tokio::test]
    async fn a_payload_of_exactly_the_cap_round_trips() {
        let (mut client, mut server) = tokio::io::duplex(1024 * 1024);

        let payload: Vec<u8> = (0..MAX_PACKET_SIZE).map(|i| i as u8).collect();
        let payload_clone = payload.clone();
        tokio::spawn(async move {
            send_packet(&mut client, &payload_clone).await.unwrap();
        });

        let received = recv_packet(&mut server).await.unwrap();
        assert!(payload == received, "the payload changed in transit");
    }

    #[tokio::test]
    async fn test_framing_reject_oversized() {
        let (mut client, mut _server) = tokio::io::duplex(1024);

        let payload = vec![0u8; MAX_PACKET_SIZE + 1];
        let result = send_packet(&mut client, &payload).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_framing_recv_reject_oversized_header() {
        let (mut client, mut server) = tokio::io::duplex(1024);

        // A header claiming an oversized payload, with no body: recv must
        // refuse it from the header alone. The writer stays open, so an
        // implementation that waited for the body would hang (and time out)
        // instead of passing on an end-of-stream error.
        let oversized_len = (MAX_PACKET_SIZE as u32 + 1).to_be_bytes();
        client.write_all(&oversized_len).await.unwrap();

        let err = tokio::time::timeout(std::time::Duration::from_secs(5), recv_packet(&mut server))
            .await
            .expect("recv_packet waited for the body of an oversized frame")
            .expect_err("recv_packet should reject oversized header");
        assert_eq!(err.kind(), ErrorKind::InvalidData, "{err}");
        drop(client);
    }

    #[tokio::test]
    async fn test_framing_multiple_packets() {
        let (mut client, mut server) = tokio::io::duplex(4096);

        let payloads = vec![b"first".to_vec(), b"second".to_vec(), b"third".to_vec()];
        let payloads_clone = payloads.clone();

        tokio::spawn(async move {
            for payload in payloads_clone {
                send_packet(&mut client, &payload).await.unwrap();
            }
        });

        for expected in payloads {
            let received = recv_packet(&mut server).await.unwrap();
            assert_eq!(expected, received);
        }
    }
}
