//! `PLANCIA_TRACE=1`: startup timings on stderr, measured from the start
//! of `main`: first frame, connection, namespaces.

use std::sync::OnceLock;
use std::time::Instant;

pub fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PLANCIA_TRACE").is_some())
}

/// Print how long after startup `what` happened.
pub fn mark(what: &str) {
    if enabled() {
        eprintln!("trace: {what} {:?}", start().elapsed());
    }
}
