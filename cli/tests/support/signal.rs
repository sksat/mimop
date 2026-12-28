use std::process::{Command, Stdio};

pub fn send(signal: &str, pid: impl ToString) -> bool {
    Command::new("kill")
        .args([signal, "--", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
