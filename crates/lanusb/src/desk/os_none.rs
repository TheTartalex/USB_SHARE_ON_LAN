//! Sistemi dove non si può (per ora): il Mac chiede permessi che un
//! programma senza firma di Apple non ottiene in modo affidabile.

use super::{Do, Seen};

pub fn unsupported() -> Option<String> {
    Some(lanusb_core::tr!("per ora solo su Windows e Linux", "Windows and Linux only for now").into())
}

pub fn wake() {}

pub fn run(_: std::sync::mpsc::Receiver<Do>, _: impl Fn(Seen) -> bool + Send + 'static) -> Result<(), String> {
    Err(unsupported().unwrap_or_default())
}
