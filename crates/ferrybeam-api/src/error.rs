//! Error envelope and machine readable error codes ("Errors" in
//! `docs/reference/server-api.md`).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Machine readable error code.
///
/// [`ErrorCode::BadRequest`] and [`ErrorCode::Internal`] cover malformed
/// input and server faults. [`ErrorCode::Unknown`] is what a
/// client sees when a newer server sends a code it does not know yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    /// 401 – missing or malformed auth headers, timestamp outside the window,
    /// replayed nonce, or bad signature. Also a wrong bearer token on the
    /// relay callback.
    Unauthorized,
    /// 403 – the sender is not in the recipient's `allow` list.
    Forbidden,
    /// 404 – the recipient (or, for mailbox reads, the caller) is not registered.
    NotFound,
    /// 413 – envelope larger than the envelope limit, or request body larger
    /// than the server accepts.
    TooLarge,
    /// 409 – the recipient's mailbox would exceed its size limit.
    MailboxFull,
    /// 429 – per-device or per-IP rate limit hit.
    RateLimited,
    /// 400 – malformed JSON, malformed recipient id, invalid field value.
    BadRequest,
    /// 404 – the activation code does not exist, has expired or was used up.
    InvalidCode,
    /// 500 – server side fault.
    Internal,
    /// A code this version of the crate does not know.
    Unknown,
}

impl ErrorCode {
    /// The wire representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::Unauthorized => "unauthorized",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::NotFound => "not_found",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::MailboxFull => "mailbox_full",
            ErrorCode::RateLimited => "rate_limited",
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::InvalidCode => "invalid_code",
            ErrorCode::Internal => "internal",
            ErrorCode::Unknown => "unknown",
        }
    }

    /// Parses the wire representation; unknown strings map to [`ErrorCode::Unknown`].
    pub fn parse(s: &str) -> Self {
        match s {
            "unauthorized" => ErrorCode::Unauthorized,
            "forbidden" => ErrorCode::Forbidden,
            "not_found" => ErrorCode::NotFound,
            "too_large" => ErrorCode::TooLarge,
            "mailbox_full" => ErrorCode::MailboxFull,
            "rate_limited" => ErrorCode::RateLimited,
            "bad_request" => ErrorCode::BadRequest,
            "invalid_code" => ErrorCode::InvalidCode,
            "internal" => ErrorCode::Internal,
            _ => ErrorCode::Unknown,
        }
    }

    /// The HTTP status the server uses for this code.
    pub fn http_status(&self) -> u16 {
        match self {
            ErrorCode::Unauthorized => 401,
            ErrorCode::Forbidden => 403,
            ErrorCode::NotFound | ErrorCode::InvalidCode => 404,
            ErrorCode::TooLarge => 413,
            ErrorCode::MailboxFull => 409,
            ErrorCode::RateLimited => 429,
            ErrorCode::BadRequest => 400,
            ErrorCode::Internal | ErrorCode::Unknown => 500,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The JSON error envelope: `{"error": {"code": "...", "message": "..."}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// The error itself.
    pub error: ErrorDetail,
}

/// Inner object of [`ErrorBody`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// Machine readable code, see [`ErrorCode`].
    pub code: String,
    /// Human readable explanation. Not stable, do not match on it.
    pub message: String,
}

impl ErrorBody {
    /// Builds an error envelope.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ErrorBody {
            error: ErrorDetail {
                code: code.as_str().to_string(),
                message: message.into(),
            },
        }
    }

    /// The parsed error code.
    pub fn code(&self) -> ErrorCode {
        ErrorCode::parse(&self.error.code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_match_spec_statuses() {
        let spec = [
            (ErrorCode::Unauthorized, "unauthorized", 401),
            (ErrorCode::Forbidden, "forbidden", 403),
            (ErrorCode::NotFound, "not_found", 404),
            (ErrorCode::TooLarge, "too_large", 413),
            (ErrorCode::MailboxFull, "mailbox_full", 409),
            (ErrorCode::RateLimited, "rate_limited", 429),
            (ErrorCode::BadRequest, "bad_request", 400),
            (ErrorCode::InvalidCode, "invalid_code", 404),
            (ErrorCode::Internal, "internal", 500),
        ];
        for (code, text, status) in spec {
            assert_eq!(code.as_str(), text);
            assert_eq!(ErrorCode::parse(text), code);
            assert_eq!(code.http_status(), status);
        }
        assert_eq!(ErrorCode::parse("something_new"), ErrorCode::Unknown);
    }

    #[test]
    fn envelope_shape() {
        let body = ErrorBody::new(ErrorCode::MailboxFull, "full");
        let json = serde_json::to_string(&body).unwrap();
        assert_eq!(
            json,
            r#"{"error":{"code":"mailbox_full","message":"full"}}"#
        );
        let back: ErrorBody = serde_json::from_str(&json).unwrap();
        assert_eq!(back.code(), ErrorCode::MailboxFull);
    }
}
