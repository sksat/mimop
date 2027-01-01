class ScenarioError extends Error {
  constructor(detail) {
    super(detail.message);
    this.name = 'ScenarioError';
    this.kind = detail.kind;
    this.detail = detail;
  }
}
globalThis.ScenarioError = ScenarioError;
const __state = { main: false, tasks: 0, failure: null };
globalThis.__scenario_status = () => JSON.stringify(__state);
const __events = new WeakSet();
globalThis.__scenario_parse_event = text => {
  const e = JSON.parse(text);
  e.tick = BigInt(e.tick);
  if (e.kind === 'frame' || e.kind === 'can') e.data = new Uint8Array(e.data);
  __events.add(e);
  return e;
};
function invoke(op, data) {
  const value = JSON.parse(__host.call(op, JSON.stringify(data)));
  if (value && value.__error) throw new ScenarioError(value.__error);
  return value;
}
function site() { return new Error().stack; }
function condition(kind, pin, extra) { return { kind, pin, ...extra }; }
function wait(cond, options = {}) {
  if (options.from !== undefined && !__events.has(options.from)) throw new TypeError('from must be an event from this run');
  const id = invoke('wait', { cond, within: options.within, from: options.from?.tick?.toString(), site: site() });
  return new Promise((resolve, reject) => __host.store(id, resolve, detail => reject(new ScenarioError(JSON.parse(detail)))));
}
function sleep(duration) {
  const id = invoke('sleep', { duration, site: site() });
  return new Promise((resolve, reject) => __host.store(id, resolve, detail => reject(new ScenarioError(JSON.parse(detail)))));
}
function duration(n, unit) {
  if (typeof n !== 'number' || !Number.isFinite(n) || n < 0) throw new RangeError('duration must be a finite non-negative number');
  return `${n}${unit}`;
}
function gpio(pin) {
  return {
    rise: () => condition('rise', pin), fall: () => condition('fall', pin), edge: () => condition('edge', pin),
    level: high => condition('level', pin, { high: !!high }), high: () => condition('level', pin, { high: true }), low: () => condition('level', pin, { high: false }),
    isHigh: () => ({ kind: 'level', pin, high: true }), isLow: () => ({ kind: 'level', pin, high: false }),
    set: high => invoke('input', { kind: 'gpio', pin, high: !!high, site: site() }),
    release: () => invoke('input', { kind: 'gpio', pin, release: true, site: site() })
  };
}
function uart(port) {
  return {
    line: pattern => ({ kind: 'line', port, pattern: pattern instanceof RegExp ? { source: pattern.source, flags: pattern.flags } : pattern }),
    send: (data, options = {}) => invoke('input', { kind: 'uart', port, text: typeof data === 'string' ? data : undefined, bytes: typeof data === 'string' ? undefined : Array.from(data), baud: options.baud, site: site() })
  };
}
function monitor(kind, data) { const id = invoke('monitor', { kind, ...data, site: site() }); return { stop: () => invoke('stop', { id }) }; }
function __ethernet() {
  function matchKeys(value, keys) {
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new TypeError('expected Ethernet match object');
    for (const key of Object.keys(value))
      if (!keys.includes(key)) throw new TypeError('unknown Ethernet match key ' + key);
  }
  function frame(match = {}) {
    matchKeys(match, ['dst', 'src', 'type', 'udp', 'bytes']);
    const runs = [];
    const {mac, word, bytes} = __packet;
    if (match.dst !== undefined) runs.push([0, mac(match.dst)]);
    if (match.src !== undefined) runs.push([6, mac(match.src)]);
    if (match.type !== undefined) runs.push([12, word(match.type, 'type')]);
    if (match.udp !== undefined) {
      matchKeys(match.udp, ['srcPort', 'dstPort']);
      runs.push([12, [8, 0, 0x45]], [23, [17]]);
      const {srcPort, dstPort} = match.udp;
      if (srcPort !== undefined) runs.push([34, word(srcPort, 'srcPort')]);
      if (dstPort !== undefined) runs.push([36, word(dstPort, 'dstPort')]);
    }
    if (match.bytes !== undefined) {
      if (!Array.isArray(match.bytes)) throw new TypeError('expected array of byte runs');
      for (const run of match.bytes) {
        matchKeys(run, ['at', 'data']);
        if (!Number.isSafeInteger(run.at) || run.at < 0) throw new RangeError('expected nonnegative integer offset');
        runs.push([run.at, bytes(run.data)]);
      }
    }
    return {kind: 'frame', runs};
  }
  function unsupportedEthernet() { throw new Error('unsupported Ethernet'); }
  return __host.ethernet ? {
    plug: () => invoke('input', {kind: 'plug', site: site()}),
    unplug: () => invoke('input', {kind: 'unplug', site: site()}),
    send: data => invoke('input', {kind: 'frame', bytes: __packet.bytes(data), site: site()}),
    frame
  } : {plug: unsupportedEthernet, unplug: unsupportedEthernet, send: unsupportedEthernet, frame: unsupportedEthernet};
}
// Bytes of data for each DLC. Codes above 8 need a CAN FD frame.
const canSizes = [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64];
function can(controller = 0) {
  const input = request => invoke('input', {kind: 'can', request: {controller, ...request}, site: site()});
  return {
    acknowledge: (on = true) => input({ack: on}),
    send: frame => {
      const data = Array.from(frame.data ?? []);
      const dlc = frame.dlc ?? canSizes.indexOf(data.length);
      if (dlc < 0) throw new Error(`no CAN frame has ${data.length} bytes of data`);
      input({send: {...frame, data, dlc}});
    },
    frame: (match = {}) => ({kind: 'can', controller, match: {...match, data: match.data && Array.from(match.data)}})
  };
}
const s = {
  can,
  gpio, uart, ethernet: __ethernet(), net: __packet.net,
  fault: {
    sramXor: (addr, xor) => invoke('input', { kind: 'fault', fault: 'sram-xor', addr, xor, site: site() }),
    regXor: (core, reg, xor) => invoke('input', { kind: 'fault', fault: 'reg-xor', core, reg, xor, site: site() }),
    flashXor: (addr, xor) => invoke('input', { kind: 'fault', fault: 'flash-xor', addr, xor, site: site() }),
    watchdogReset: () => invoke('input', { kind: 'fault', fault: 'watchdog-reset', site: site() }),
    uartRxError: (port, data, error) => {
      if (error === undefined && data === 'break') { error = 'break'; data = []; }
      return invoke('input', { kind: 'fault', fault: 'uart-rx-error', port, text: typeof data === 'string' ? data : undefined, bytes: typeof data === 'string' ? undefined : Array.isArray(data) || data instanceof Uint8Array ? Array.from(data) : undefined, error, site: site() });
    },
    dmaBusError: (channel, access) => invoke('input', { kind: 'fault', fault: 'dma-bus-error', channel, access, site: site() })
  },
  reset: () => invoke('input', { kind: 'reset', site: site() }),
  usb: action => invoke('input', { kind: 'usb', action, site: site() }),
  spi: transfer => invoke('input', { kind: 'spi', transfer, site: site() }),
  i2c: transfer => invoke('input', { kind: 'i2c', transfer, site: site() }),
  button: name => ({ press: () => invoke('input', { kind: 'button', name, pressed: true, site: site() }), release: () => invoke('input', { kind: 'button', name, pressed: false, site: site() }) }),
  setTemperature: celsius => invoke('input', { kind: 'temperature', celsius, site: site() }),
  adc: channel => ({ setVolts: volts => invoke('input', { kind: 'adc', channel, volts, site: site() }), setMillivolts: mv => invoke('input', { kind: 'adc', channel, volts: mv / 1000, site: site() }) }),
  wait, sleep,
  ms: n => duration(n, 'ms'), us: n => duration(n, 'us'), ns: n => duration(n, 'ns'), sec: n => duration(n, 's'),
  count: cond => { const id = invoke('count', { cond, site: site() }); return { get value() { return invoke('count_value', { id }); }, expect: n => invoke('expect', { id, n, site: site() }) }; },
  monitor: { always: (state, description) => monitor('always', { state, description }), never: (event, description) => monitor('never', { event, description }), implies: (trigger, response, within, description) => monitor('implies', { trigger, response, within, description }) },
  all: (...states) => ({ kind: 'all', states }), any: (...states) => ({ kind: 'any', states }), not: state => ({ kind: 'not', state }),
  rng: name => { const id = invoke('rng', { name, site: site() }); return {
    nextU64: () => BigInt(invoke('rng_next', { id })),
    int(lo, hi) { if (!Number.isSafeInteger(lo) || !Number.isSafeInteger(hi) || lo > hi) throw new RangeError('invalid RNG range'); const width = BigInt(hi) - BigInt(lo) + 1n; const threshold = (1n << 64n) % width; let x; do { x = this.nextU64(); } while (x < threshold); return Number(BigInt(lo) + x % width); },
    float() { return Number(this.nextU64() >> 11n) * (1 / 9007199254740992); },
    bool(p = 0.5) { if (!Number.isFinite(p) || p < 0 || p > 1) throw new RangeError('invalid probability'); return this.float() < p; },
    pick(items) { if (!items.length) throw new RangeError('empty array'); return items[this.int(0, items.length - 1)]; }
  }; },
  spawn(fn) { __state.tasks++; Promise.resolve().then(fn).then(() => { __state.tasks--; }, e => { __state.tasks--; if (__state.failure === null) __state.failure = failure(e); }); },
  log: (...args) => invoke('log', { text: args.map(String).join(' ') }),
  pixel: index => invoke('pixel', { index }),
  now: () => { const v = invoke('now', {}); return { tick: BigInt(v.tick), at: v.at }; }
};
function failure(error) { return { kind: error?.kind || 'ScriptError', message: error?.message || String(error), detail: error?.detail || null, stack: error?.stack || '' }; }
globalThis.__scenario_start = () => {
  try { Promise.resolve(__scenario_main(s)).then(() => { __state.main = true; }, e => { __state.main = true; if (__state.failure === null) __state.failure = failure(e); }); }
  catch (e) { __state.main = true; if (__state.failure === null) __state.failure = failure(e); }
};
