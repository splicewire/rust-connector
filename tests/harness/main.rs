//! Tests of the replay itself: how it compares two JSON bodies, and how it reads a file of the corpus.
//!
//! `replay.rs` is the file `tests/conformance/` compiles, taken from there by its path. These tests are a binary of
//! their own because that one holds one test for each domain and nothing else: `splicewire/laravel-beam` counts its
//! tests against the files of the corpus, so a test added there would be counted as a domain. Every test here feeds
//! the replay text of its own. None reads `conformance/cases/`, and none calls the generated table.

// The generated table is what calls most of the replay, and it is not compiled here.
#[allow(dead_code)]
#[path = "../conformance/replay.rs"]
mod replay;

mod bodies;
mod corpus;
