//! What the app's own views share with workbenches. Every session's side panel has the Files view (the explorer and
//! the file preview), with or without a workbench; the app draws it and the backend serves it from here.
//!
//! * [`files`]: the open session's folders, listed, read, saved and searched by name, locally or on another
//!   computer.

pub mod files;
