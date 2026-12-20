# essiun-scenario

Deterministic scenario execution for essiun boards. This workspace crate is
not published to crates.io.

`engine` holds waits, events, counters, monitors, named RNG streams, input
requests, and reports without board IO. `runner` drives an `essiun-wave`
`Session` one board step at a time; `rust_api` provides async waits and spawned
tasks. The optional `ts` feature strips TypeScript types with oxc and runs the
result in QuickJS. `dts` generates board-specific editor declarations; the CLI
prints them with `essiun scenario-types`.

On supported CLI boards, `export const devices: DeviceSpec[] = ["24c02,scl=PB8,sda=PB9"]` attaches devices after firmware load, following command-line and fixture devices.
Use a literal array of strings in the CLI or the SPI / I2C devices panel in the web UI.

Inputs apply at a boundary before the next instruction. GPIO edges and UART
lines are observed after a step; deadlines include their tick. Scenario UART
sends record accepted bytes, retries, and drops, and drops fail the run.

See [DESIGN.md §11.7](../DESIGN.md#117-シナリオ-typescript),
[the CLI examples](../examples/scenarios/), and
[the declaration file](essiun-scenario.d.ts).
