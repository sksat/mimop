// essiun run udp_echo --board nucleo-h743zi2 --scenario examples/scenarios/nucleo_embassy_udp.ts
// Build udp_echo with cargo build --release in board/nucleo-h743zi2/tests/firmware-embassy-eth.
// The ELF is in target/thumbv7em-none-eabihf/release/ there.
import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"nucleo-h743zi2" | "nucleo-h753zi">) {
  const host = { mac: "02:00:00:00:00:02", ip: "192.168.1.1", port: 4660 };
  const board = { mac: "02:00:00:00:00:01", ip: "192.168.1.2", port: 7 };
  const eth = s.ethernet;
  eth.plug();

  // Requests before link-up are lost, so the run ends with a warning.
  // Durations use the 64 MHz reset clock even after the switch to 400 MHz.
  const request = s.net.arp({ op: "request", sender: host, target: { ip: board.ip } });
  for (let attempt = 1; ; attempt++) {
    eth.send(request);
    try {
      const reply = await s.wait(eth.frame({ dst: host.mac, type: 0x0806 }), { within: "400ms" });
      const arp = s.net.parse(reply.data).arp;
      if (arp?.op !== 2 || arp.sender.ip !== board.ip || arp.target.mac !== host.mac) {
        throw Error("unexpected ARP reply");
      }
      break;
    } catch (error) {
      if (attempt === 5 || !(error instanceof Error && "kind" in error && error.kind === "WaitTimeout")) {
        throw error;
      }
    }
  }

  eth.send(s.net.udp({ src: host, dst: board, payload: "echo" }));
  const echo = await s.wait(eth.frame({ udp: { srcPort: board.port, dstPort: host.port } }), { within: "100ms" });
  const udp = s.net.parse(echo.data).udp;
  if (!udp || s.net.text(udp.payload) !== "echo") throw Error("bad echo");
}
