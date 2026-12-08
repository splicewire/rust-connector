//! Wire conformance: the client sends what the PHP client sends (the client contract, section 9, in
//! `splicewire/laravel-beam`, `docs/go-and-rust-client-contract.md`).
//!
//! `conformance/cases/` holds one file for each domain: the arguments of each case, and the request the PHP client
//! put on the wire for them. Each test replays one domain's cases through a recorder and fails, naming every case
//! that differs and how. Nothing leaves the process.
//!
//! `table.rs` is generated: it says how each method is called with a case's arguments. `replay.rs` and this file are
//! written by hand.
//!
//! This binary holds one test for each domain and nothing else. A test of the replay itself goes in `tests/harness/`.

mod replay;
mod table;
