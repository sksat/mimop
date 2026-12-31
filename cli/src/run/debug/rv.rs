// RISC-V Debug Specification 0.13.2 §3.12, APv2 offsets from
// probe-rs 0.32 RP235x_riscv and mem_ap_dtm.rs.
#[test]
fn hazard_mem_ap() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let m = Rp2350System::with_arch(ArchSel {
        core0: Arch::RiscV,
        core1: Arch::RiscV,
    });
    let mut p = RvProbe::new(m, u64::MAX);
    let i = RvProbe::<Rp2350System>::mem_ap(0xa000).unwrap();
    for (addr, v) in [
        (0x10, 0x80010001u32),
        (4, 123),
        (0x17, 0x231001),
        (4, 0),
        (0x17, 0x221001),
    ] {
        assert!(p.write(i, addr * 4, &v.to_le_bytes()));
    }
    let mut b = [0; 4];
    assert!(p.read(i, 16, &mut b));
    assert_eq!(u32::from_le_bytes(b), 123);
}

use mimop::debug::DebugMachine;
use mimop_bmp::{Ap, DapTarget, DebugExecution};

pub(crate) trait Reset: DebugMachine {
    fn restart(&mut self);
}
impl Reset for mimop_ch32x035::System {
    fn restart(&mut self) {
        if let Err(e) = self.probe_reset() {
            eprintln!("warning: {e}")
        }
    }
}
impl Reset for mimop_rp2350::system::Rp2350System {
    fn restart(&mut self) {
        self.probe_reset()
    }
}
#[derive(Default)]
struct Hart {
    halt: bool,
    ack: bool,
    reset: bool,
    dcsr: u32,
}
#[derive(Default)]
struct Tap {
    state: usize,
    ir: u32,
    shift: u64,
    bits: u8,
    reply: u64,
}
pub(crate) struct RvProbe<M> {
    pub machine: M,
    limit: u64,
    h: [Hart; 2],
    control: u32,
    data: u32,
    error: u32,
    sb: u32,
    address: u32,
    value: u32,
    tap: Tap,
}
impl<M: Reset> RvProbe<M> {
    pub fn new(machine: M, limit: u64) -> Self {
        Self {
            machine,
            limit,
            h: Default::default(),
            control: 0,
            data: 0,
            error: 0,
            sb: 0,
            address: 0,
            value: 0,
            tap: Default::default(),
        }
    }
    fn hart(&self) -> usize {
        ((self.control >> 16) & 3) as usize
    }
    fn stop(&mut self, i: usize, cause: u32) {
        self.h[i].halt = true;
        self.h[i].dcsr = (self.h[i].dcsr & !0x1c0) | (cause << 6)
    }
    fn run(&mut self, step: Option<usize>) -> bool {
        let mut active = false;
        for c in 0..self.machine.cores() {
            let i = c as usize;
            if step.map_or(self.h[i].halt || !self.machine.active(c), |s| s != i) {
                continue;
            }
            let mut bytes = [0; 4];
            self.machine
                .read(self.machine.reg(c, 32).unwrap_or_default(), &mut bytes);
            if u32::from_le_bytes(bytes) == 0x00100073
                || u16::from_le_bytes([bytes[0], bytes[1]]) == 0x9002
            {
                self.stop(i, 1);
                continue;
            }
            if let Err(e) = self.machine.execute(c) {
                eprintln!("warning: {e}");
                self.stop(i, 3);
                return false;
            }
            active = true;
        }
        if active && let Err(e) = self.machine.finish() {
            eprintln!("warning: {e}");
            return false;
        }
        active
    }
    fn command(&mut self, v: u32) {
        let i = self.hart();
        if self.error != 0 {
            return;
        }
        if i >= self.machine.cores() as usize || !self.h[i].halt {
            self.error = 4;
            return;
        }
        if v >> 20 != 2 || v & (1 << 18) != 0 {
            self.error = 2;
            return;
        }
        if v & 0x20000 == 0 {
            return;
        }
        let r = v as u16;
        let write = v & 0x10000 != 0;
        if r == 0x7b0 {
            if write {
                self.h[i].dcsr = self.data & 0x8e04
            } else {
                self.data = 0x40000003 | self.h[i].dcsr
            }
            return;
        }
        if r == 0x7a0 || r == 0x7a1 {
            self.data = 0;
            return;
        }
        let id = match r {
            0x1000..=0x101f => r - 0x1000,
            0x7b1 => 32,
            0x21..=0xfff => r,
            _ => {
                self.error = 2;
                return;
            }
        };
        // Accessing an absent CSR traps (Debug 0.13.2 §3.12.6, cmderr 3).
        // Reporting it as unsupported makes a debugger fall back to the
        // program buffer, which this module does not have.
        if write {
            if !self.machine.put(i as u8, id, self.data) {
                self.error = 3
            }
        } else if let Some(x) = self.machine.reg(i as u8, id) {
            self.data = x
        } else {
            self.error = 3
        }
    }
    fn bus(&mut self, write: bool) {
        let n = 1usize << ((self.sb >> 17) & 7);
        if n > 4 {
            self.sb |= 4 << 12;
            return;
        }
        let mut b = self.value.to_le_bytes();
        let len = if write {
            self.machine.patch(self.address, &b[..n])
        } else {
            b.fill(0);
            self.machine.read(self.address, &mut b[..n])
        };
        if len != n {
            self.sb |= 2 << 12;
            return;
        }
        self.value = u32::from_le_bytes(b);
        if self.sb & 0x10000 != 0 {
            self.address = self.address.wrapping_add(n as u32)
        }
    }
    fn dmi(&mut self, r: u32, w: Option<u32>) -> u32 {
        let i = self.hart();
        match (r, w) {
            (4, Some(v)) => self.data = v,
            (4, None) => return self.data,
            (0x10, None) => return self.control,
            (0x10, Some(v)) => {
                let old = self.control;
                self.control = v & 0x30003;
                let i = self.hart();
                if v & 1 == 0 {
                    self.error = 0;
                    self.control = 0;
                    return 0;
                }
                if i >= self.machine.cores() as usize {
                    return 0;
                }
                if old & 2 != 0 && v & 2 == 0 {
                    self.reset()
                }
                if v & (1 << 28) != 0 {
                    self.h[i].reset = false
                }
                if v >> 31 != 0 {
                    self.stop(i, 3)
                } else if v & (1 << 30) != 0 {
                    self.h[i].ack = true;
                    self.h[i].halt = false;
                    if self.h[i].dcsr & 4 != 0 {
                        self.run(Some(i));
                        self.stop(i, 4)
                    }
                }
            }
            (0x11, None) => {
                let status = if i >= self.machine.cores() as usize {
                    3 << 14
                } else {
                    let h = &self.h[i];
                    (if h.halt { 3 << 8 } else { 3 << 10 })
                        | if h.ack { 3 << 16 } else { 0 }
                        | if h.reset { 3 << 18 } else { 0 }
                };
                return 0x82 | status;
            }
            (0x16, None) => return 1 | (self.error << 8),
            (0x16, Some(v)) => self.error &= !(v >> 8),
            (0x17, Some(v)) => self.command(v),
            (0x38, None) => return (1 << 29) | (32 << 5) | 7 | self.sb,
            (0x38, Some(v)) => self.sb = (v & 0x1f8000) | (self.sb & 0x7000 & !v),
            (0x39, None) => return self.address,
            (0x39, Some(v)) => {
                self.address = v;
                if self.sb & 0x100000 != 0 {
                    self.bus(false)
                }
            }
            (0x3c, Some(v)) => {
                self.value = v;
                self.bus(true)
            }
            (0x3c, None) => {
                let v = self.value;
                if self.sb & 0x8000 != 0 {
                    self.bus(false)
                }
                return v;
            }
            (0x18, _) | (_, None) => return 0,
            (_, Some(v)) => eprintln!("warning: unsupported DMI write {r:#x} = {v:#x}"),
        }
        0
    }
    // IEEE 1149.1 TAP state transitions. The emulated adapter has one five-bit IR.
    fn clock(&mut self, tms: bool, tdi: bool) -> u32 {
        const NEXT: [[usize; 2]; 16] = [
            [1, 0],
            [1, 2],
            [3, 9],
            [4, 5],
            [4, 5],
            [6, 8],
            [6, 7],
            [4, 8],
            [1, 2],
            [10, 0],
            [11, 12],
            [11, 12],
            [13, 15],
            [13, 14],
            [11, 15],
            [1, 2],
        ];
        let mut bit = 0;
        let t = &mut self.tap;
        let state = t.state;
        t.state = NEXT[state][tms as usize];
        match state {
            0 => t.ir = 1,
            3 => {
                (t.shift, t.bits) = match t.ir {
                    // Synthetic ID for the virtual TAP, with a non-reserved manufacturer field.
                    1 => (3, 32),
                    16 => (0x71, 32),
                    17 => (t.reply, 41),
                    _ => (0, 1),
                }
            }
            10 => {
                t.shift = 1;
                t.bits = 5
            }
            4 | 11 => {
                bit = t.shift as u32 & 1;
                t.shift = t.shift >> 1 | ((tdi as u64) << (t.bits - 1))
            }
            15 => t.ir = t.shift as u32,
            8 if t.ir == 17 => {
                let v = t.shift;
                let a = (v >> 34) as u32;
                if v & 3 != 0 {
                    let d = self.dmi(a, (v & 2 != 0).then_some((v >> 2) as u32));
                    self.tap.reply = (a as u64) << 34 | (d as u64) << 2
                }
            }
            _ => {}
        }
        bit
    }
}
impl<M: Reset> DebugExecution for RvProbe<M> {
    fn poll(&mut self) -> bool {
        for _ in 0..256 {
            if self.control & 2 != 0 || self.machine.now().0 >= self.limit || !self.run(None) {
                return false;
            }
        }
        true
    }
}
impl<M: Reset> DapTarget for RvProbe<M> {
    const DPIDR: u32 = 0x6ba03477;
    const TARGETID: u32 = 0x01002927;
    fn mem_ap(a: u64) -> Option<u8> {
        (a == 0xa000).then_some(0)
    }
    fn ap(i: u8) -> Option<Ap> {
        (i == 0).then_some(Ap {
            idr: 0x04770005,
            base: 0,
            cfg: 0,
        })
    }
    fn root_access(&mut self, a: u64, _: Option<u32>) -> u32 {
        match a {
            0 => 0xa003,
            0xf00..=0xfff | 0xaf00..=0xafff => match a & 4095 {
                0xfbc => {
                    if a < 4096 {
                        0x47700af7
                    } else {
                        0x47700a17
                    }
                }
                0xfd0 => 4,
                0xfe4 => 0xb0,
                0xfe8 => 11,
                0xff0 => 13,
                0xff4 => 0x90,
                0xff8 => 5,
                0xffc => 0xb1,
                _ => 0,
            },
            _ => 0,
        }
    }
    fn reset(&mut self) {
        self.machine.restart();
        for h in &mut self.h {
            h.reset = true;
            h.halt = true
        }
    }
    fn read(&mut self, i: u8, a: u32, b: &mut [u8]) -> bool {
        if i != 0 || b.len() != 4 || a & 3 != 0 {
            return false;
        }
        b.copy_from_slice(&self.dmi(a / 4, None).to_le_bytes());
        true
    }
    fn write(&mut self, i: u8, a: u32, b: &[u8]) -> bool {
        if i != 0 || b.len() != 4 || a & 3 != 0 {
            return false;
        }
        self.dmi(a / 4, Some(u32::from_le_bytes(b.try_into().unwrap())));
        true
    }
    fn jtag(&mut self, cmd: &[u8]) -> Option<u32> {
        match cmd {
            b"JS" | b"JR" => {
                self.tap = Tap::default();
                Some(1)
            }
            [b'H', b'J', ..] => Some(1),
            [b'J', b'N', m, d] => Some(self.clock(*m == b'1', *d == b'1')),
            [b'J', kind @ (b'D' | b'd' | b'T'), a, b, rest @ ..] => {
                let n = u8::from_str_radix(std::str::from_utf8(&[*a, *b]).ok()?, 16).ok()?;
                if n > 32 {
                    return None;
                }
                let bits = u32::from_str_radix(std::str::from_utf8(rest).ok()?, 16).ok()?;
                let mut out = 0;
                for i in 0..n {
                    let bit = bits & (1 << i) != 0;
                    out |= self.clock(
                        if *kind == b'T' {
                            bit
                        } else {
                            *kind == b'D' && i + 1 == n
                        },
                        bit,
                    ) << i
                }
                Some(out)
            }
            _ => None,
        }
    }
}

// IEEE 1149.1 TAP and RISC-V Debug 0.13.2 §6, DTMCS.
#[test]
fn bmp_jtag() {
    use mimop_bmp::BmpServer;
    let p = RvProbe::new(mimop_ch32x035::System::default(), u64::MAX);
    let mut s = BmpServer::new(p, &[][..], vec![]);
    for cmd in ["JS", "JR", "JT061f", "JT0403", "JD0510", "JT0201", "JT0301"] {
        s.handle_command(cmd.as_bytes());
    }
    assert_eq!(s.handle_command(b"JD200"), b"71");
}
