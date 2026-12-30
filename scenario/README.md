# mimop-scenario

Deterministic scenario execution for mimop boards. This workspace crate is
not published to crates.io.

`engine` holds waits, events, counters, monitors, named RNG streams, input
requests, and reports without board IO. `runner` drives an `mimop-record`
`Session` one board step at a time; `rust_api` provides async waits and spawned
tasks. The optional `ts` feature strips TypeScript types with oxc and runs the
result in QuickJS. `dts` generates board-specific editor declarations; the CLI
prints them with `mimop scenario-types`.

On supported CLI boards, `export const components: ComponentSpec[] = ["24c02,scl=PB8,sda=PB9"]` attaches components after firmware load, following command-line and fixture components.
Use a literal array of strings in the CLI or the Components panel in the web UI.

Inputs apply at a boundary before the next instruction. GPIO edges and UART
lines are observed after a step; deadlines include their tick. Scenario UART
sends record accepted bytes, retries, and drops, and drops fail the run.

See [DESIGN.md §11.7](../DESIGN.md#117-シナリオ-typescript),
[the CLI examples](../examples/scenarios/), and
[the declaration file](mimop-scenario.d.ts).
