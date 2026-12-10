//! What several workbenches share. A workbench names a shared view in its panels (`files` for the explorer and the
//! file preview), the app draws it, and the backend serves it from here, so a workbench gets it without writing
//! any of it.
//!
//! * [`files`]: the open session's folders, listed, read, saved and searched by name, locally or on another
//!   computer.

pub mod files;
