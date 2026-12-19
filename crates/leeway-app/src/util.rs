//! Small helpers the backend's modules share.

/// An error as the window shows it: its message.
pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Bytes as base64, for the window (a PDF for its viewer, a terminal's output).
pub(crate) fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
