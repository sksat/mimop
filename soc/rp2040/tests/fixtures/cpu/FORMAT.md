# CPU Instruction Test Fixture Format

Each TOML file contains one or more test cases for Cortex-M0+ Thumb instructions.

## Structure

```toml
[[test]]
name = "MOVS R0, #42"           # Assembly mnemonic (required)
description = "..."              # Optional description
instruction = [0x202A]           # Thumb encoding as u16 array (1 for 16-bit, 2 for 32-bit)

[test.initial]                   # Initial CPU state (omitted fields use defaults)
r0 = 0x00000000                  # R0-R12: default 0
sp = 0x20040000                  # SP (R13): default 0x20040000
lr = 0x00000000                  # LR (R14): default 0
pc = 0x20000000                  # PC (R15): default 0x20000000

[test.initial.flags]             # APSR flags: default all false
n = false
z = false
c = false
v = false

[[test.initial.memory]]          # Sparse memory patches
address = 0x20000000
data = "2A20"                    # Hex-encoded bytes (little-endian as-is)

[test.expected]                  # Expected state after execution
r0 = 42                          # Only specified fields are checked (don't-care for rest)
pc = 0x20000002

[test.expected.flags]
n = false
z = false
# c and v omitted = don't care
```

## Conventions

- `instruction` contains raw Thumb machine code as `u16` half-words
- `name` should include the assembly mnemonic for readability
- Memory `data` is hex-encoded bytes, 2 chars per byte
- Integer values accept decimal or hex (`0x`) notation
- Omitted `expected` fields mean "don't care" (not checked)
- PC advancement: Thumb-16 instructions advance PC by 2, Thumb-32 by 4
- Default SP is 0x20040000 (top of RP2040 SRAM)
