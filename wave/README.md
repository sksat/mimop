# essiun-wave

Deterministic waveform recording and timed external stimulus for the essiun emulator.

VCD exports use flat one-bit wires so GTKWave and PulseView both display every selected signal. Names encode canonical IDs: `gpio3` is the sampled pad, `gpio3_in` is the external drive, and `uart0_tx` is a synthetic UART line. An optional board pin label is emitted as a second `$var` sharing the pad's VCD identifier.
