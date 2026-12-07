//! The runtime's behaviour, one test per rule of the client contract (`splicewire/laravel-beam`
//! `docs/go-and-rust-client-contract.md`, sections 3, 4, 6 and 7).
//!
//! Every test but those in `loopback` sends through a [`Recorder`], so nothing leaves the process. `loopback` sends
//! the default transport's bytes to a listener on `127.0.0.1` and reads them back.

mod building;
mod clients;
mod errors;
mod loopback;
mod responses;
mod wire;

use std::sync::Arc;

use splicewire_connector::{Client, Recorder, Request};

/// The base URL every recorded test uses. The trailing `/` is there to be removed.
const BASE_URL: &str = "https://api.example.test/";

/// A bearer client that sends through a new recorder.
fn recorded() -> (Client, Arc<Recorder>) {
    let recorder = Arc::new(Recorder::new());
    let client = Client::builder(BASE_URL)
        .token("secret-token")
        .transport(recorder.clone())
        .build()
        .expect("a bearer client over a recorder builds");

    (client, recorder)
}

/// Sends the request and returns it as the transport received it.
async fn sent(request: Request) -> Request {
    let (client, recorder) = recorded();

    client
        .send(request)
        .await
        .expect("the recorder answers 200");

    recorder.last().expect("the recorder kept the request")
}
