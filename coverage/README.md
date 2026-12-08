# essiun-coverage

Deterministic firmware coverage and virtual-time profiling for essiun.

`Collector` implements `essiun_core::exec_observe::ExecObserver` and is fed by `BoardSystem::step_one_observed`. It counts every retired instruction per byte address (exact) and keeps a per-core shadow call stack built from decoded call instructions (Thumb `BL`/`BLX`, AVR `CALL`/`RCALL`/`ICALL`/`EICALL`), return addresses and exception entries (best effort).

Exports:

- `lcov::write`: lcov tracefile from the ELF's DWARF line table (`DA` = the highest retired count among a line's instructions, `FNDA` = retired count of the function's first instruction). No branch records.
- `json::coverage`: retired count per instruction address and per ELF function; works without DWARF.
- `folded::write`: folded stacks (`core0;main;foo 123`) weighted in virtual ticks, for flamegraph.pl, inferno or speedscope. Ticks in which a core retired nothing (sleep, stalls, exception entry) appear as `[idle]`.
- `json::profile`: flat per-function self ticks and retired counts.

All outputs are sorted and depend only on the ELF and the event stream. The CLI exposes them as `essiun run|check --coverage`, `--coverage-json`, `--profile-folded` and `--profile-json`. See [DESIGN.md §11.8](../DESIGN.md).
