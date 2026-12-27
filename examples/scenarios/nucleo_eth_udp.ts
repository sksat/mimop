// essiun run eth_ping.elf --board nucleo-h743zi2 --scenario examples/scenarios/nucleo_eth_udp.ts
import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"nucleo-h743zi2" | "nucleo-h753zi">) {
  const host = { mac: "02:00:00:00:00:02", ip: "192.168.1.1", port: 4001 };
  const board = { mac: "02:00:00:00:00:01", ip: "192.168.1.2", port: 4000 };
  const eth = s.ethernet;
  eth.plug();
  const request = await s.wait(eth.frame({ type: 0x0806 }), { within: "120ms" });
  const arp = s.net.parse(request.data).arp;
  if (arp?.op !== 1 || arp.target.ip !== host.ip) throw Error("unexpected ARP request");
  eth.send(s.net.arp({ op: "reply", sender: host, target: arp.sender }));

  async function receive(srcPort: number, dstPort = host.port) {
    const frame = await s.wait(eth.frame({ udp: { srcPort, dstPort } }), { within: "10ms" });
    const udp = s.net.parse(frame.data).udp;
    if (!udp) throw Error("expected UDP");
    return s.net.text(udp.payload);
  }

  for (let n = 1; n <= 3; n++) {
    const ping = await receive(board.port);
    if (ping !== `ping ${n}`) throw Error(`unexpected ping: ${ping}`);
    const payload = ping.replace("ping", "pong");
    eth.send(s.net.udp({ src: host, dst: board, payload }));
    await s.wait(s.uart(0).line(`reply: ${payload}`), { within: "5ms" });
  }
  await s.wait(s.uart(0).line("done"), { within: "5ms" });

  eth.send(s.net.udp({ src: { ...host, port: 4660 }, dst: { ...board, port: 7 }, payload: "echo" }));
  if (await receive(7, 4660) !== "echo") throw Error("bad echo");
}
