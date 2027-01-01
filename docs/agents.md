# Use mimop from an AI coding agent

With mimop, a coding agent can run the firmware it writes, read the output and check the result
without a board. Every run is deterministic: the same firmware and inputs give the same output,
so a failure can be repeated and a fix can be confirmed.

## Tell your agent about mimop

Put this in the `AGENTS.md`, `CLAUDE.md` or similar file of your firmware project, and change the
board, the paths and the expected output:

````markdown
## Running the firmware

There is no board attached. Run the firmware in mimop, a microcontroller emulator.
Documentation: https://mimop.dev/llms.txt

- Build, then run: `mimop run build/fw.elf --board pico --timeout 500ms`
- Check a result: `mimop check build/fw.elf --board pico --timeout 500ms --expect-uart-contains ready`
- Exit status: 0 success, 1 a check failed or the CPU halted, 2 wrong options or an unreadable file.
- Always pass `--timeout`. It is time inside the emulator. Without it a run ends after 100,000
  clock cycles, often before the firmware prints anything.
- After a change, run the checks again before you report that it works.
````

`cargo install mimop-cli` or `cargo binstall mimop-cli` installs the command.

## Commands for each task

| The agent wants to | Command |
|---|---|
| see the UART output | `mimop run fw.elf --timeout 500ms` |
| see the registers and the state at the end | `mimop run fw.elf --timeout 500ms --verbose` |
| check output, registers or memory | `mimop check fw.elf --timeout 500ms --assert 'memory_u32[0x20000000] == 1'` |
| press a button or send bytes | `mimop run fw.elf --timeout 500ms --input events.toml` |
| react to the firmware and check timing | `mimop run fw.elf --scenario test.ts --scenario-report report.json` |
| follow the program counter | `mimop run fw.elf --trace --steps 200` |
| stop at the exact instruction that faults | `mimop run fw.elf --timeout 500ms --fault-policy halt` (RP2040 and RP2350) |
| measure pin timing | `mimop run fw.elf --timeout 50ms --vcd out.vcd` |
| find slow functions | `mimop run fw.elf --timeout 500ms --profile-json profile.json` |
| find code that never ran | `mimop run fw.elf --timeout 500ms --coverage-json coverage.json` |
| use breakpoints | `mimop run fw.elf --gdb 1234`, then GDB in batch mode |

[Test firmware](testing.md) describes the checks, timed input and scenarios.
[Inspect and debug](debugging.md) describes the others. `mimop run --help` lists every option.

## What a run prints

- UART output goes to stdout. Messages of mimop, RTT output and traces go to stderr.
- A run that reaches `--timeout` exits with 0. To fail when the output is missing, use
  `mimop check`.
- A failed check shows what was expected and what the firmware did:

  ```text
  FAILED: 1 assertion(s) failed
    [expect-uart-contains] expected: contains "ready", actual: ""
  ```

- When the CPU locks up, the first line starts with `HALTED:` and the next ones give the
  exception, the address and the fault registers:

  ```text
  HALTED: lockup at core 0 PC=0x00000000: INVSTATE: invalid HardFault vector
  LOCKUP: core0 in HardFault (exception 3)
    cause: INVSTATE at pc=0x00000000
  ```

- `--scenario-report` writes the result of a scenario as JSON, with the condition that was not met,
  the source line of the scenario, the last UART output and the inputs.

## Common mistakes

| Symptom | Cause |
|---|---|
| The output is empty or cut off | `--timeout` is missing or too short |
| `ELF architecture mismatch` | `--board` is missing. The default is `pico` |
| The run halts at a peripheral address | mimop does not have this register. Look at [MCU support](mcu.md) before changing the firmware |
| Firmware works here but not on the board | Look at the limits of the peripheral in [MCU support](mcu.md) |

## The documentation as Markdown

| Address | |
|---|---|
| <https://mimop.dev/llms.txt> | List of the pages with a one-line description |
| <https://mimop.dev/docs/llms-full.txt> | All English pages in one file |
| `https://mimop.dev/docs/testing.md` | One page. Replace the slash at the end of any page address with `.md` |
