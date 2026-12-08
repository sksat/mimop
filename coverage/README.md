# essiun-coverage

Deterministic firmware coverage and virtual-time profiling for essiun.

`Collector` implements `essiun_core::exec_observe::ExecObserver` and is fed by `BoardSystem::step_one_observed`. It counts every retired instruction per byte address (exact) and keeps a per-core shadow call stack built from decoded call instructions (Thumb `BL`/`BLX`, AVR `CALL`/`RCALL`/`ICALL`/`EICALL`), return addresses and exception entries (best effort).

Exports:

- `lcov::write`: lcov tracefile from the ELF's DWARF line table (`DA` = the highest retired count among a line's instructions, `FNDA` = function entries). An entry retires the first instruction after a PC outside the function range, or after an exception entry or reset. A loop back to the entry does not add a call. No branch records.
- `json::coverage`: retired count per instruction address and per ELF function; works without DWARF.
- `folded::write`: folded stacks (`core0;main;foo 123`) weighted in virtual ticks, for flamegraph.pl, inferno or speedscope. Ticks in which a core retired nothing (sleep, stalls, exception entry) appear as `[idle]`.
- `json::profile`: flat per-function `self_ticks`, `inclusive_ticks`, and retired counts. Inclusive time sums each weighted stack containing the function once, including recursive stacks. Exception frames contribute to interrupted functions' inclusive time while those functions remain in the stack.
- `report::top`: per-core table of the N functions with the most exclusive ticks, including self and inclusive percentages of total core ticks.

All outputs are sorted and depend only on the ELF and the event stream. The CLI exposes them as `essiun run|check --coverage`, `--coverage-json`, `--profile-folded`, `--profile-json`, and `--profile-top N` (printed to stderr). `--profile` remains the separate boolean `ProfileCounters` flag. `test-runner` has no coverage/profile output because it runs many firmware cases; `--scenario` is rejected with these flags. See [DESIGN.md §11.8](../DESIGN.md).
