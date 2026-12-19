//! Length-prefixed Protobuf frames on QUIC streams.
//!
//! Frame = `u32` big endian length, then that many bytes of one encoded
//! message. The reader always enforces a maximum length before allocating.

use std::time::Duration;

use iroh::endpoint::{ReadExactError, RecvStream, SendStream};
use prost::Message;

use crate::error::{Error, Result};

/// ALPN of the pairing protocol.
pub const ALPN_PAIR: &[u8] = b"ferrybeam/pair/4";
/// ALPN of the sync protocol.
pub const ALPN_SYNC: &[u8] = b"ferrybeam/sync/3";
/// ALPN of the file transfer protocol.
pub const ALPN_XFER: &[u8] = b"ferrybeam/xfer/3";

/// Close code: normal shutdown.
pub const CLOSE_OK: u32 = 0;
/// Close code: the remote is not a member of this circle.
pub const CLOSE_NOT_MEMBER: u32 = 1;
/// Close code: a newer connection to the same peer replaced this one.
pub const CLOSE_DUPLICATE: u32 = 2;
/// Close code: protocol violation.
pub const CLOSE_PROTOCOL: u32 = 3;
/// Close code: the remote was removed from the circle.
pub const CLOSE_REMOVED: u32 = 4;
/// Close code: the remote has just been recognized as a member; it should
/// connect again for a full session.
pub const CLOSE_RETRY: u32 = 6;
/// Close code: the remote did not answer a liveness check in time (it is
/// gone; a new connection is dialed as usual).
pub const CLOSE_UNRESPONSIVE: u32 = 7;

/// Largest sync frame accepted.
pub const MAX_SYNC_FRAME: usize = 8 * 1024 * 1024;
/// Largest pairing frame accepted.
pub const MAX_PAIR_FRAME: usize = 256 * 1024;
/// Largest transfer control frame accepted.
pub const MAX_XFER_FRAME: usize = 4 * 1024;
/// Largest join request a host reads from a device that has not shown a
/// valid ticket yet (secret, name, platform: a few hundred bytes).
pub const MAX_PAIR_REQUEST_FRAME: usize = 4 * 1024;
/// Frame bodies are read in steps of this size.
const GROW_STEP: usize = 64 * 1024;

fn net(e: impl std::fmt::Display) -> Error {
    Error::Network(e.to_string())
}

/// Writes one frame.
pub async fn write_frame<M: Message>(send: &mut SendStream, msg: &M) -> Result<()> {
    let body = msg.encode_to_vec();
    let len =
        u32::try_from(body.len()).map_err(|_| Error::TooLarge("frame is too large".into()))?;
    send.write_all(&len.to_be_bytes()).await.map_err(net)?;
    send.write_all(&body).await.map_err(net)?;
    Ok(())
}

/// Writes one frame, with a deadline: a peer that does not read (its flow
/// control window stays closed) does not hold the writer for ever.
pub async fn write_frame_timeout<M: Message>(
    send: &mut SendStream,
    msg: &M,
    timeout: Duration,
) -> Result<()> {
    match tokio::time::timeout(timeout, write_frame(send, msg)).await {
        Ok(done) => done,
        Err(_) => Err(Error::Network("timed out sending to the peer".into())),
    }
}

/// Reads one frame. Returns `Ok(None)` when the peer finished the stream
/// cleanly before the next frame.
pub async fn read_frame<M: Message + Default>(
    recv: &mut RecvStream,
    max_len: usize,
) -> Result<Option<M>> {
    let mut len_buf = [0u8; 4];
    match recv.read_exact(&mut len_buf).await {
        Ok(()) => {}
        Err(ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(ReadExactError::FinishedEarly(_)) => {
            return Err(Error::Protocol("stream ended inside a frame header".into()))
        }
        Err(ReadExactError::ReadError(e)) => return Err(net(e)),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > max_len {
        return Err(Error::Protocol(format!(
            "frame of {len} bytes exceeds the limit of {max_len}"
        )));
    }
    // The buffer grows with the bytes that actually arrive: a peer that only
    // announces a large frame does not make us allocate it.
    let mut body = Vec::with_capacity(len.min(GROW_STEP));
    while body.len() < len {
        let start = body.len();
        body.resize(start + (len - start).min(GROW_STEP), 0);
        match recv.read_exact(&mut body[start..]).await {
            Ok(()) => {}
            Err(ReadExactError::FinishedEarly(_)) => {
                return Err(Error::Protocol("stream ended inside a frame".into()))
            }
            Err(ReadExactError::ReadError(e)) => return Err(net(e)),
        }
    }
    Ok(Some(M::decode(body.as_slice())?))
}

/// Reads one frame that must be present, with a deadline.
pub async fn read_frame_timeout<M: Message + Default>(
    recv: &mut RecvStream,
    max_len: usize,
    timeout: Duration,
) -> Result<M> {
    match tokio::time::timeout(timeout, read_frame(recv, max_len)).await {
        Ok(Ok(Some(m))) => Ok(m),
        Ok(Ok(None)) => Err(Error::Protocol("stream ended before a reply".into())),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(Error::Network("timed out waiting for the peer".into())),
    }
}
