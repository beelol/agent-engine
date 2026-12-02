//! Local models through Ollama, only ever addressed on loopback.
//!
//! - [`sys`]: the machine's memory (total, available now, the system's own pressure) and free disk,
//!   from the operating system; unknown is reported as unknown, never as zero.
//! - [`models`]: Ollama's installed and loaded models, the catalogue of coding models, the memory
//!   budget and the pick of what fits it, the guard every load goes through, and a load that
//!   watches memory and stops when it runs short.
//! - [`pull`]: downloads from the Ollama registry, with progress and cancellation.
//!
//! An app supplies what is its own: the Ollama address it was configured with (checked by
//! [`models::check_url`]), where to look for the program, its catalogue, its memory reading (a
//! fixture in tests) and its namespace for the tags it creates.

pub mod models;
pub mod pull;
pub mod sys;
