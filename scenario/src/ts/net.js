const __packet = (() => {
  function bytes(data) {
    if (!(data instanceof Uint8Array) && !Array.isArray(data)) throw new TypeError('expected byte array');
    return Array.from(data, b => {
      if (!Number.isInteger(b) || b < 0 || b > 255) throw new RangeError('expected byte in 0..255');
      return b;
    });
  }
  function mac(value) {
    if (typeof value !== 'string' || !/^([0-9a-f]{2}:){5}[0-9a-f]{2}$/i.test(value))
      throw new TypeError('invalid MAC address');
    return value.split(':').map(x => parseInt(x, 16));
  }
  function ip(value) {
    if (typeof value !== 'string' || !/^((0|[1-9]\d{0,2})\.){3}(0|[1-9]\d{0,2})$/.test(value))
      throw new TypeError('invalid IPv4 address');
    const parts = value.split('.').map(Number);
    if (parts.some(x => x > 255)) throw new RangeError('invalid IPv4 address');
    return parts;
  }
  function word(value, name) {
    if (!Number.isInteger(value) || value < 0 || value > 65535)
      throw new RangeError(name + ' must be an integer in 0..65535');
    return [value >> 8, value & 255];
  }
  function arp({op, sender, target}) {
    if (op !== 'request' && op !== 'reply') throw new TypeError('invalid ARP operation');
    const request = op === 'request';
    const src = mac(sender.mac);
    const dst = request && target.mac === undefined ? Array(6).fill(0) : mac(target.mac);
    const etherDst = request ? Array(6).fill(255) : dst;
    return new Uint8Array([...etherDst, ...src, 8,6, 0,1, 8,0, 6,4, 0,request ? 1 : 2,
      ...src, ...ip(sender.ip), ...dst, ...ip(target.ip)]);
  }
  function checksum(data) {
    let sum = 0;
    for (let i = 0; i < data.length; i += 2) sum += (data[i] << 8) + (data[i+1] ?? 0);
    while (sum > 65535) sum = (sum >>> 16) + (sum & 65535);
    return (~sum) & 65535;
  }
  function udpChecksum(addresses, datagram) {
    return checksum([...addresses, 0,17, ...word(datagram.length, 'UDP length'), ...datagram]);
  }
  // QuickJS has URI codecs but no TextEncoder or TextDecoder.
  function utf8(str) {
    return Array.from(encodeURIComponent(str).match(/%..|./g) || [],
      c => c[0] === '%' ? parseInt(c.slice(1), 16) : c.charCodeAt(0));
  }
  const hex = b => b.toString(16).padStart(2, '0');
  function text(data) {
    return decodeURIComponent(bytes(data).map(b => '%' + hex(b)).join(''));
  }
  function udp({src, dst, payload}) {
    const data = typeof payload === 'string' ? utf8(payload) : bytes(payload);
    const addresses = [...ip(src.ip), ...ip(dst.ip)];
    const header = [0x45,0, ...word(28 + data.length, 'IPv4 length'), 0,0, 0,0, 64,17, 0,0, ...addresses];
    const body = [...word(src.port, 'srcPort'), ...word(dst.port, 'dstPort'),
      ...word(8 + data.length, 'UDP length'), 0,0, ...data];
    header.splice(10, 2, ...word(checksum(header)));
    body.splice(6, 2, ...word(udpChecksum(addresses, body) || 0xffff));
    return new Uint8Array([...mac(dst.mac), ...mac(src.mac), 8,0, ...header, ...body]);
  }
  function parse(frame, {verify = true} = {}) {
    const b = new Uint8Array(bytes(frame));
    const read = at => (b[at] << 8) | b[at+1];
    const address = at => Array.from(b.subarray(at, at+6), hex).join(':');
    const dotted = at => b.subarray(at, at+4).join('.');
    if (b.length < 14) throw new Error('truncated Ethernet header');
    const result = {dst: address(0), src: address(6), type: read(12), payload: b.subarray(14)};
    if (result.type === 0x0806) {
      if (b.length < 22 || b.length < 22 + 2*(b[18]+b[19])) throw new Error('truncated ARP');
      if (read(14) === 1 && read(16) === 0x0800 && b[18] === 6 && b[19] === 4) {
        result.arp = {op: read(20), sender: {mac: address(22), ip: dotted(28)},
          target: {mac: address(32), ip: dotted(38)}};
      }
    }
    if (result.type !== 0x0800) return result;
    const ihl = (b[14] & 15) * 4;
    const total = read(16);
    if (b.length < 34 || (b[14] >> 4) !== 4 || ihl < 20 || total < ihl || total > b.length-14)
      throw new Error('invalid IPv4 header or length');
    result.payload = b.subarray(14, 14+total);
    if (verify && checksum(result.payload.subarray(0, ihl))) throw new Error('invalid IPv4 checksum');
    const payload = result.payload.subarray(ihl);
    result.ipv4 = {src: dotted(26), dst: dotted(30), protocol: b[23], ttl: b[22], payload};
    if (b[23] !== 17 || (read(20) & 0x3fff)) return result;
    const at = 14+ihl;
    const len = read(at+4);
    if (len < 8 || len > payload.length) throw new Error('invalid UDP length');
    if (verify && read(at+6) && udpChecksum(b.subarray(26,34), payload.subarray(0,len)))
      throw new Error('invalid UDP checksum');
    result.udp = {srcPort: read(at), dstPort: read(at+2), payload: payload.subarray(8,len)};
    return result;
  }
  return {bytes, mac, word, net: {arp, udp, parse, text}};
})();
