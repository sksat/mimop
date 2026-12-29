# Connect to the outside

## UART

`--uart PORT=ENDPOINT` connects a UART to another program. Repeat it for more
ports.

```sh
mimop run fw.elf --uart 0=pty:/tmp/board
python -m serial.tools.miniterm /tmp/board 115200    # in another terminal
```

| Endpoint | Use |
|---|---|
| `pty`, `pty:LINK` | A pseudo-terminal, opened like a serial device. `LINK` becomes a symlink to it. Not on Windows. |
| `tcp:PORT` | Listens on 127.0.0.1. Port 0 picks a free one and prints it. |
| `file:PATH` | Stores the output. The only endpoint that `mimop check` accepts. |

The firmware starts when the other side has connected, so nothing is lost. Add
`,nowait` to start at once. The run then keeps to real time (`--speed` changes
that) and lasts until Ctrl-C or `--timeout`.

To repeat a session without the other program, record it:

```sh
mimop run fw.elf --uart 0=pty:/tmp/board --record-input rec.toml
mimop run fw.elf --input rec.toml --timeout 250000tick    # use the value printed by the first run
```

- The baud rate set on the other side does not matter. Bytes arrive at the rate
  the firmware has configured.
- A program may disconnect and come back; output in between is dropped. A TCP
  client that closes only its sending side counts as disconnected.
- If mimop is killed, `LINK` stays behind until the next run replaces it. Stop a
  program that keeps retrying first: the old link can come to name another
  terminal.

## SPI and I2C devices

On the STM32 boards, `--device` wires a W25Q flash or a 24Cxx EEPROM to pins:

```sh
mimop run fw.elf --board nucleo-f411re \
    --device w25q16,sck=PA5,miso=PA6,mosi=PA7,cs=PB6 \
    --device 24c02@0x50,scl=PB8,sda=PB9
```

A device answers only while the firmware has switched those pins to the matching
peripheral. The run ends with a warning for each pin that never was.

## Ethernet

The two Nucleo-H7 boards have an Ethernet port. The cable is unplugged unless you
pass `--ethernet`.

```sh
mimop run fw.elf --board nucleo-h743zi2 --ethernet --pcap out.pcap --timeout 3s
tshark -r out.pcap
```

There are three ways to send frames to the firmware:

- **A pcap file.** `--pcap-in in.pcap --pcap-in-at 2s` sends its frames, starting
  at that virtual time and keeping their distances. It takes classic pcap;
  convert pcapng with `editcap -F pcap`.
- **An [input file](testing.md#timed-input)** with `ethernet = "plug"`, `"unplug"`
  or `"frame"` events.
- **A [scenario](testing.md#scenarios)**, which can answer what the firmware
  sends. [nucleo_eth_udp.ts](../examples/scenarios/nucleo_eth_udp.ts) resolves
  the address and exchanges UDP packets.

The link needs 100 ms to come up, and firmware takes longer to notice. Frames
sent earlier are lost, and the run ends with a warning that counts them. To
avoid waiting in every run, boot once and restore:

```sh
mimop run fw.elf --board nucleo-h743zi2 --ethernet --timeout 2.5s --save-state up.state
mimop run --load-state up.state --pcap-in in.pcap --pcap-in-at 1ms --pcap out.pcap --timeout 5ms
```
