//! Tests of `src/models/`, one file per subject, built as one test program.

mod budget;
mod catalogue;
mod common;
#[path = "../fake_ollama/mod.rs"]
mod fake_ollama;
mod inventory;
mod load_guard;
mod measured_sizes;
mod pick;
mod runtime_variants;
