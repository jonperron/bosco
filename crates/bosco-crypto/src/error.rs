use std::borrow::Cow;
use std::fmt;

/// The failure categories of `@bosco/crypto`, kept apart because callers act on them differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A key, setup or format failure (`CryptoError` in TypeScript).
    Crypto,
    /// `decrypt` only: the manager key unwrapped, but the ciphertext does not open with it
    /// (another manager's, another purpose, tampered or truncated).
    CiphertextNotOpened,
    /// The leading format byte is missing or names a version this code does not read. The data
    /// may well be intact, so a caller that drops what does not open must fail instead.
    UnsupportedFormat,
}

/// Every error of this crate. Messages never carry key material or plaintext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptoError {
    kind: ErrorKind,
    message: Cow<'static, str>,
}

impl CryptoError {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub(crate) fn crypto(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(ErrorKind::Crypto, message)
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CryptoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CryptoError {}

pub type Result<T> = std::result::Result<T, CryptoError>;
