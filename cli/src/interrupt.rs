use signal_hook::{consts::SIGINT, flag};
use std::sync::{Arc, atomic::AtomicBool};

pub const EXIT_CODE: i32 = 130;

pub fn install() -> Result<Arc<AtomicBool>, String> {
    let interrupted = Arc::new(AtomicBool::new(false));
    // The shutdown handler must see the flag's value before this signal.
    flag::register_conditional_shutdown(SIGINT, EXIT_CODE, interrupted.clone())
        .and_then(|_| flag::register(SIGINT, interrupted.clone()))
        .map_err(|e| format!("cannot install SIGINT handler: {e}"))?;
    Ok(interrupted)
}
