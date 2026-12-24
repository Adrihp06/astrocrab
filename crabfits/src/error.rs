use std::fmt;

/// Why something could not be read.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The file or the network failed.
    Io(std::io::Error),
    /// The file breaks the standard, or it is damaged.
    Damaged(String),
    /// The file is right, but this library does not read that.
    Unsupported(String),
    /// What was asked for is not there, or does not fit in the type asked for.
    Request(String),
}

/// Result with this library's [`Error`].
pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read: {e}"),
            Self::Damaged(m) => write!(f, "damaged file: {m}"),
            Self::Unsupported(m) => write!(f, "not supported: {m}"),
            Self::Request(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if let Self::Io(e) = self { Some(e) } else { None }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) fn damaged<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Damaged(m.into()))
}
pub(crate) fn unsupported<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Unsupported(m.into()))
}
pub(crate) fn request<T>(m: impl Into<String>) -> Result<T> {
    Err(Error::Request(m.into()))
}
