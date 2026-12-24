//! What went wrong: a sentence for a person, and the technical side of it.

#[derive(Debug)]
pub struct Error {
    pub message: &'static str,
    pub detail: String,
}

impl Error {
    pub(crate) fn new(message: &'static str, detail: impl std::fmt::Display) -> Self {
        Self { message, detail: detail.to_string() }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for Error {}
