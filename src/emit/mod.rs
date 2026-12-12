//! IR → target language emitters.
//!
//! Each emitter takes an `&App` and produces a set of files (`EmittedFile`s).
//! Emitters are pure: no I/O, no filesystem — the caller decides where to write.

pub mod audit;
mod controller_ivars;
pub mod cgi_entry;
pub mod crystal;
pub mod csharp;
pub mod diagnostics;
// Out of order on purpose: the other wasi passes append after `typescript`.
pub mod wasi_tzdata;
pub mod elixir;
pub mod fractal;
pub mod futamura;
pub mod go;
pub mod host_sql;
pub mod kotlin;
pub mod python;
pub mod roda;
pub mod ruby;
pub mod rust;
pub mod shared;
pub mod swift;
pub mod typescript;
pub mod wasi_concurrency;
pub mod wasi_host_cable;
pub mod wasi_host_crypto;

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmittedFile {
    pub path: PathBuf,
    pub content: String,
}
