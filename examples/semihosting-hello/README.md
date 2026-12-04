# Semihosting hello

Run `cargo run --bin hello` or `cargo test --test hello` after installing `essiun` in PATH. The test prints to host stdout and stderr, echoes SYS_GET_CMDLINE, and exits successfully. `cargo test --test fail` reports exit status 1. Set `CARGO_TARGET_THUMBV6M_NONE_EABI_RUNNER='essiun test-runner --board pico2'` for Pico 2.
