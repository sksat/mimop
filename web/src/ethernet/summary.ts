export function mac(data: Uint8Array, offset: 0 | 6 | 22): string {
  if (data.length < 14) return "—";
  const address = Array.from(data.subarray(offset, offset + 6), b => b.toString(16).padStart(2, "0")).join(":");
  return offset === 0 && address === "ff:ff:ff:ff:ff:ff" ? "broadcast" : address;
}

export function summary(data: Uint8Array): string {
  if (data.length < 14) return "Short Ethernet frame";
  const word = (i: number) => (data[i] << 8) | data[i + 1];
  const ip = (i: number) => data.subarray(i, i + 4).join(".");
  const type = word(12);
  switch (type) {
    case 0x0806: {
      if (data.length < 42 || word(16) !== 0x0800 || word(18) !== 0x0604) return "ARP";
      if (word(20) === 1) return `ARP who-has ${ip(38)} tell ${ip(28)}`;
      return word(20) === 2 ? `ARP ${ip(28)} is-at ${mac(data, 22)}` : "ARP";
    }
    case 0x0800: {
      const header = (data[14] & 15) * 4;
      const len = word(16);
      if (data[14] >>> 4 !== 4 || header < 20 || len < header || 14 + len > data.length) return "IPv4 (malformed)";
      const src = ip(26), dst = ip(30);
      const protocol = data[23];
      const offset = 14 + header;
      const payload = len - header;
      // The first fragment has offset 0 and only a part of the UDP datagram.
      if (word(20) & 0x3fff) return `IPv4 fragment ${src} → ${dst} len ${payload}`;
      if (protocol === 17 || protocol === 6) {
        const udp = protocol === 17;
        if (payload < (udp ? 8 : 20)) return "IPv4 (malformed)";
        const size = udp ? word(offset + 4) : (data[offset + 12] >>> 4) * 4;
        if (size < (udp ? 8 : 20) || size > payload) return "IPv4 (malformed)";
        const bytes = udp ? size - 8 : payload - size;
        return `${udp ? "UDP" : "TCP"} ${src}:${word(offset)} → ${dst}:${word(offset + 2)} len ${bytes}`;
      }
      return `${protocol === 1 ? "ICMP" : "IPv4"} ${src} → ${dst} len ${payload}`;
    }
    case 0x86dd: {
      if (data.length < 54) return "IPv6";
      const address = (i: number) => Array.from({ length: 8 }, (_, j) => word(i + j * 2).toString(16)).join(":");
      return `IPv6 ${address(22)} → ${address(38)}`;
    }
    case 0x88cc: return "LLDP";
    default: return `EtherType 0x${type.toString(16).padStart(4, "0")}`;
  }
}
