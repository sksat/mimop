# mimop-record

This crate records timed inputs, signals in VCD files and Ethernet frames in pcap files for replay.

`input` parses TOML/JSON events; `replay` orders and applies them; `session` drives a board. `record`, `signal`, `uart_line`, and `vcd` handle sampled and synthesized waveforms; `stimulus` converts captured VCD signals into input events.

Inputs land on the first step boundary at or after their requested tick. At a boundary, the session applies due inputs, samples signals when recording, then executes. Recorded input uses the applied tick, including instruction overshoot. Without recording, execution keeps the board's `run_until` path.

See [DESIGN.md §11.6](../DESIGN.md#116-vcd-出力と-stimulus) and [§13.5](../DESIGN.md#135-決定性リプレイ).
