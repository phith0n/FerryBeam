//! Error type shared by the whole core library.
//!
//! Every variant maps to a stable machine readable [`Error::code`] so that the
//! UI layer can show a localized, user understandable reason without parsing
//! English messages.

use std::fmt;

/// Result alias used across the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// All failures the core library reports to its callers.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// A caller supplied value is malformed (bad id, empty text, bad path...).
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// The pairing ticket string cannot be parsed.
    #[error("the pairing ticket is not valid")]
    InvalidTicket,
    /// The pairing ticket is past its expiry time.
    #[error("the pairing ticket has expired")]
    TicketExpired,
    /// The other device refused the ticket (wrong secret, already used,
    /// voided: the page that showed it was closed).
    #[error("the pairing ticket was refused by the other device")]
    TicketRefused,
    /// The user on the host device declined the join request.
    #[error("the other device declined the join request")]
    PairingRejected,
    /// Nobody answered the join request in time.
    #[error("the join request was not answered in time")]
    PairingTimeout,
    /// The host could not be reached with the addresses in the ticket.
    #[error("could not reach the other device: {0}")]
    PairingUnreachable(String),
    /// The other device was reached, but the connection broke before the
    /// pairing finished (it shut down, lost its network, ...). Nothing was
    /// changed on this device; try again with a new ticket.
    #[error("the pairing was interrupted: {0}")]
    PairingInterrupted(String),
    /// Both devices share a circle with other devices already, and not the
    /// same one: neither can move to the other's. Nothing was changed; one
    /// of them has to leave its circle first.
    #[error("both devices already belong to a circle with other devices")]
    BothInCircles,
    /// The two devices are in the same circle already. Nothing was changed.
    #[error("the two devices are in the same circle already")]
    AlreadyPaired,
    /// One of the two devices cannot pair right now: another pairing is
    /// under way on it, or it is joining or leaving a circle. Nothing was
    /// changed; trying again a little later works (with the same ticket
    /// while it is valid).
    #[error("a device is busy with another pairing; try again in a moment")]
    PairingBusy,
    /// The referenced device is not a member of the circle.
    #[error("the device is not a member of this circle")]
    NotMember,
    /// A message has nobody to go to: no other member (sending to all
    /// devices), or only this device was named.
    #[error("there is no other device to send to")]
    NoRecipients,
    /// Another member refuses this device, and nothing it holds explains
    /// why (event only): the member lists of the two differ. Pairing again
    /// repairs it.
    #[error("another member does not recognize this device")]
    NotRecognized,
    /// Another device holds more of this device's own log than this device
    /// does (event only): the data directory was restored from a copy.
    /// Writing on would sign different operations for positions already
    /// used; the device should be reset and paired again.
    #[error("the log of this device was rolled back")]
    LogRewound,
    /// A member signed two different operations for one position of its
    /// log (event only): it does not follow the rules and should be
    /// removed.
    #[error("a member showed different logs to different devices")]
    MemberForked,
    /// The referenced timeline item, request or device does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The operation does not apply to the current state of the item.
    #[error("invalid state: {0}")]
    InvalidState(String),
    /// Another process already runs a node on this data directory.
    #[error("the data directory is already in use by another running instance")]
    DataDirLocked,
    /// Text or metadata exceeds a protocol limit.
    #[error("too large: {0}")]
    TooLarge(String),
    /// The source file of a transfer was modified or removed.
    #[error("the source file is no longer available")]
    SourceUnavailable,
    /// A downloaded file failed the BLAKE3 integrity check.
    #[error("the received file failed the integrity check")]
    HashMismatch,
    /// Not enough free space on the volume of the download directory (or
    /// the volume ran full while writing). The partial file is removed.
    #[error("not enough free disk space: {0}")]
    InsufficientSpace(String),
    /// The key protector failed to wrap or unwrap the device key.
    #[error("device key protection failed: {0}")]
    KeyProtector(String),
    /// Local database failure.
    #[error("storage error: {0}")]
    Storage(String),
    /// Local file system failure.
    #[error("file error: {0}")]
    Io(String),
    /// Network level failure (cannot bind, cannot connect, connection lost).
    #[error("network error: {0}")]
    Network(String),
    /// The remote peer violated the protocol or sent invalid data.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// Signature or envelope cryptography failed.
    #[error("cryptographic check failed: {0}")]
    Crypto(String),
    /// The feature is reserved for a later phase.
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// The node is shutting down or already shut down.
    #[error("the node has been shut down")]
    Shutdown,
}

impl Error {
    /// Stable machine readable code for this error.
    pub fn code(&self) -> ErrorCode {
        match self {
            Error::InvalidArgument(_) => ErrorCode::InvalidArgument,
            Error::InvalidTicket => ErrorCode::InvalidTicket,
            Error::TicketExpired => ErrorCode::TicketExpired,
            Error::TicketRefused => ErrorCode::TicketRefused,
            Error::PairingRejected => ErrorCode::PairingRejected,
            Error::PairingTimeout => ErrorCode::PairingTimeout,
            Error::PairingUnreachable(_) => ErrorCode::PairingUnreachable,
            Error::PairingInterrupted(_) => ErrorCode::PairingInterrupted,
            Error::BothInCircles => ErrorCode::BothInCircles,
            Error::AlreadyPaired => ErrorCode::AlreadyPaired,
            Error::PairingBusy => ErrorCode::PairingBusy,
            Error::NotMember => ErrorCode::NotMember,
            Error::NoRecipients => ErrorCode::NoRecipients,
            Error::NotRecognized => ErrorCode::NotRecognized,
            Error::MemberForked => ErrorCode::MemberForked,
            Error::LogRewound => ErrorCode::LogRewound,
            Error::NotFound(_) => ErrorCode::NotFound,
            Error::InvalidState(_) => ErrorCode::InvalidState,
            Error::DataDirLocked => ErrorCode::DataDirLocked,
            Error::TooLarge(_) => ErrorCode::TooLarge,
            Error::SourceUnavailable => ErrorCode::SourceUnavailable,
            Error::HashMismatch => ErrorCode::HashMismatch,
            Error::InsufficientSpace(_) => ErrorCode::InsufficientSpace,
            Error::KeyProtector(_) => ErrorCode::KeyProtector,
            Error::Storage(_) => ErrorCode::Storage,
            Error::Io(_) => ErrorCode::Io,
            Error::Network(_) => ErrorCode::Network,
            Error::Protocol(_) => ErrorCode::Protocol,
            Error::Crypto(_) => ErrorCode::Crypto,
            Error::Unsupported(_) => ErrorCode::Unsupported,
            Error::Shutdown => ErrorCode::Shutdown,
        }
    }
}

/// Machine readable error codes. `as_str` gives the stable wire/UI name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// See [`Error::InvalidArgument`].
    InvalidArgument,
    /// See [`Error::InvalidTicket`].
    InvalidTicket,
    /// See [`Error::TicketExpired`].
    TicketExpired,
    /// See [`Error::TicketRefused`].
    TicketRefused,
    /// See [`Error::PairingRejected`].
    PairingRejected,
    /// See [`Error::PairingTimeout`].
    PairingTimeout,
    /// See [`Error::PairingUnreachable`].
    PairingUnreachable,
    /// See [`Error::PairingInterrupted`]. Also sent as an event on the host
    /// when a device it accepted did not confirm that it joined.
    PairingInterrupted,
    /// See [`Error::BothInCircles`].
    BothInCircles,
    /// See [`Error::AlreadyPaired`].
    AlreadyPaired,
    /// See [`Error::PairingBusy`].
    PairingBusy,
    /// See [`Error::NotMember`].
    NotMember,
    /// See [`Error::NoRecipients`].
    NoRecipients,
    /// See [`Error::NotRecognized`].
    NotRecognized,
    /// See [`Error::MemberForked`].
    MemberForked,
    /// See [`Error::LogRewound`].
    LogRewound,
    /// See [`Error::NotFound`].
    NotFound,
    /// See [`Error::InvalidState`].
    InvalidState,
    /// See [`Error::DataDirLocked`].
    DataDirLocked,
    /// See [`Error::TooLarge`].
    TooLarge,
    /// See [`Error::SourceUnavailable`].
    SourceUnavailable,
    /// See [`Error::HashMismatch`].
    HashMismatch,
    /// See [`Error::InsufficientSpace`].
    InsufficientSpace,
    /// See [`Error::KeyProtector`].
    KeyProtector,
    /// See [`Error::Storage`].
    Storage,
    /// See [`Error::Io`].
    Io,
    /// See [`Error::Network`].
    Network,
    /// See [`Error::Protocol`].
    Protocol,
    /// See [`Error::Crypto`].
    Crypto,
    /// See [`Error::Unsupported`].
    Unsupported,
    /// See [`Error::Shutdown`].
    Shutdown,
    /// This device was removed from its circle by another member (event only).
    RemovedFromCircle,
    /// No member that holds the file is reachable right now (event only).
    NoSource,
    /// The recipient's server mailbox is full; delivery is retried later
    /// (event only).
    MailboxFull,
    /// The server keeps refusing delivery to a member: it is not
    /// registered or does not allow this device (event only). Delivery is
    /// retried; a direct connection delivers as well.
    MailboxForbidden,
}

impl ErrorCode {
    /// Stable snake_case name.
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::InvalidArgument => "invalid_argument",
            ErrorCode::InvalidTicket => "invalid_ticket",
            ErrorCode::TicketExpired => "ticket_expired",
            ErrorCode::TicketRefused => "ticket_refused",
            ErrorCode::PairingRejected => "pairing_rejected",
            ErrorCode::PairingTimeout => "pairing_timeout",
            ErrorCode::PairingUnreachable => "pairing_unreachable",
            ErrorCode::PairingInterrupted => "pairing_interrupted",
            ErrorCode::BothInCircles => "both_in_circles",
            ErrorCode::AlreadyPaired => "already_paired",
            ErrorCode::PairingBusy => "pairing_busy",
            ErrorCode::NotMember => "not_member",
            ErrorCode::NoRecipients => "no_recipients",
            ErrorCode::NotRecognized => "not_recognized",
            ErrorCode::MemberForked => "member_forked",
            ErrorCode::LogRewound => "log_rewound",
            ErrorCode::NotFound => "not_found",
            ErrorCode::InvalidState => "invalid_state",
            ErrorCode::DataDirLocked => "data_dir_locked",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::SourceUnavailable => "source_unavailable",
            ErrorCode::HashMismatch => "hash_mismatch",
            ErrorCode::InsufficientSpace => "insufficient_space",
            ErrorCode::KeyProtector => "key_protector",
            ErrorCode::Storage => "storage",
            ErrorCode::Io => "io",
            ErrorCode::Network => "network",
            ErrorCode::Protocol => "protocol",
            ErrorCode::Crypto => "crypto",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::Shutdown => "shutdown",
            ErrorCode::RemovedFromCircle => "removed_from_circle",
            ErrorCode::NoSource => "no_source",
            ErrorCode::MailboxFull => "mailbox_full",
            ErrorCode::MailboxForbidden => "mailbox_forbidden",
        }
    }
}

impl ErrorCode {
    /// Parses a name produced by [`ErrorCode::as_str`].
    pub fn parse(s: &str) -> Option<ErrorCode> {
        const ALL: &[ErrorCode] = &[
            ErrorCode::InvalidArgument,
            ErrorCode::InvalidTicket,
            ErrorCode::TicketExpired,
            ErrorCode::TicketRefused,
            ErrorCode::PairingRejected,
            ErrorCode::PairingTimeout,
            ErrorCode::PairingUnreachable,
            ErrorCode::PairingInterrupted,
            ErrorCode::BothInCircles,
            ErrorCode::AlreadyPaired,
            ErrorCode::PairingBusy,
            ErrorCode::NotMember,
            ErrorCode::NoRecipients,
            ErrorCode::NotRecognized,
            ErrorCode::MemberForked,
            ErrorCode::LogRewound,
            ErrorCode::NotFound,
            ErrorCode::InvalidState,
            ErrorCode::DataDirLocked,
            ErrorCode::TooLarge,
            ErrorCode::SourceUnavailable,
            ErrorCode::HashMismatch,
            ErrorCode::InsufficientSpace,
            ErrorCode::KeyProtector,
            ErrorCode::Storage,
            ErrorCode::Io,
            ErrorCode::Network,
            ErrorCode::Protocol,
            ErrorCode::Crypto,
            ErrorCode::Unsupported,
            ErrorCode::Shutdown,
            ErrorCode::RemovedFromCircle,
            ErrorCode::NoSource,
            ErrorCode::MailboxFull,
            ErrorCode::MailboxForbidden,
        ];
        ALL.iter().copied().find(|c| c.as_str() == s)
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Storage(e.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if is_disk_full(&e) {
            Error::InsufficientSpace(e.to_string())
        } else {
            Error::Io(e.to_string())
        }
    }
}

/// True when `e` says that the volume (or the user's quota on it) is full.
pub(crate) fn is_disk_full(e: &std::io::Error) -> bool {
    if matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) {
        return true;
    }
    match e.raw_os_error() {
        // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL
        #[cfg(windows)]
        Some(39) | Some(112) => true,
        // ENOSPC, EDQUOT (Linux / Android)
        #[cfg(any(target_os = "linux", target_os = "android"))]
        Some(28) | Some(122) => true,
        _ => false,
    }
}

impl From<prost::DecodeError> for Error {
    fn from(e: prost::DecodeError) -> Self {
        Error::Protocol(format!("malformed message: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_disk_is_reported_as_insufficient_space() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert_eq!(Error::from(full).code(), ErrorCode::InsufficientSpace);
        #[cfg(windows)]
        let raw = std::io::Error::from_raw_os_error(112); // ERROR_DISK_FULL
        #[cfg(unix)]
        let raw = std::io::Error::from_raw_os_error(28); // ENOSPC
        assert_eq!(Error::from(raw).code(), ErrorCode::InsufficientSpace);
        let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(Error::from(other).code(), ErrorCode::Io);
        assert_eq!(
            ErrorCode::parse("insufficient_space"),
            Some(ErrorCode::InsufficientSpace)
        );
    }
}
