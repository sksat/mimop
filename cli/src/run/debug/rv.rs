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
    const HAZARD: bool = false;
    fn instruction(&mut self, _: u32, _: u32) -> bool {
        false
    }
    fn reset_harts(&mut self, _: u32) {
        self.restart()
    }
    fn resume_mode(&mut self, _: usize, _: bool) {}
    fn machine_mode(&self, _: usize) -> bool {
        true
    }
    fn bus_read(&mut self, a: u32, b: &mut [u8]) -> usize {
        self.read(a, b)
    }
    fn bus_write(&mut self, a: u32, b: &[u8]) -> usize {
        self.patch(a, b)
    }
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
    const HAZARD: bool = true;
    fn bus_read(&mut self, a: u32, b: &mut [u8]) -> usize {
        self.probe_read(a, b)
    }
    fn bus_write(&mut self, a: u32, b: &[u8]) -> usize {
        self.probe_write(a, b)
    }
    fn reset_harts(&mut self, mask: u32) {
        self.probe_reset_harts(mask)
    }
    fn resume_mode(&mut self, i: usize, m: bool) {
        self.probe_resume_mode(i, m)
    }
    fn machine_mode(&self, i: usize) -> bool {
        self.probe_machine_mode(i)
    }
    fn instruction(&mut self, id: u32, raw: u32) -> bool {
        self.debug_instruction(id, raw)
    }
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
    reset_halt: bool,
    halt_request: bool,
    select: usize,
    triggers: [(u32, u32); 4],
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
    window: u32,
    held: u32,
    program: [u32; 2],
    auto: u32,
    last_command: u32,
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
            window: 0,
            held: 0,
            program: [0; 2],
            auto: 0,
            last_command: 0,
            tap: Default::default(),
        }
    }
    fn hart(&self) -> usize {
        ((self.control >> 16) & 3) as usize
    }
    fn stop(&mut self, i: usize, cause: u32) {
        if M::HAZARD && !self.h[i].halt {
            self.h[i].dcsr =
                (self.h[i].dcsr & !3) | if self.machine.machine_mode(i) { 3 } else { 0 };
        }
        self.h[i].halt = true;
        self.h[i].dcsr = (self.h[i].dcsr & !0x1c0) | (cause << 6)
    }
    fn run(&mut self, step: Option<usize>) -> bool {
        let mut active = false;
        for c in 0..self.machine.cores() {
            let i = c as usize;
            if self.held & (1 << i) != 0
                || step.map_or(self.h[i].halt || !self.machine.active(c), |s| s != i)
            {
                continue;
            }
            let mut bytes = [0; 4];
            self.machine
                .read(self.machine.reg(c, 32).unwrap_or_default(), &mut bytes);
            if M::HAZARD {
                let mode = if self.machine.machine_mode(i) { 64 } else { 8 };
                if self.h[i].triggers.iter().any(|&(f, a)| {
                    f & 4 != 0 && f & mode != 0 && Some(a) == self.machine.reg(c, 32)
                }) {
                    self.machine
                        .hardware_breakpoint(c, u32::from_le_bytes(bytes));
                    self.stop(i, 2);
                    continue;
                }
            }
            let ebreak = if self.machine.machine_mode(i) {
                0x8000
            } else {
                0x1000
            };
            if (!M::HAZARD || self.h[i].dcsr & ebreak != 0)
                && (u32::from_le_bytes(bytes) == 0x00100073
                    || u16::from_le_bytes([bytes[0], bytes[1]]) == 0x9002)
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
    fn csr(&mut self, c: u8, raw: u32) -> Option<()> {
        let r = (raw >> 20) as u16;
        let op = raw >> 12 & 7;
        let rs = (raw >> 15 & 31) as u16;
        let rd = (raw >> 7 & 31) as u16;
        let operand = if op & 4 == 0 {
            self.machine.reg(c, rs)?
        } else {
            rs.into()
        };
        let h = &mut self.h[c as usize];
        let old = match r {
            0x7a0 => h.select as u32,
            0x7a1 => 0x20000000 | h.triggers[h.select].0,
            0x7a2 => h.triggers[h.select].1,
            0x7b0 => 0x40000600 | h.dcsr,
            0x7b1 => self.machine.reg(c, 32)?,
            0xbff => self.data,
            0..=32 => return None,
            _ => self.machine.reg(c, r)?,
        };
        if op & 3 == 1 || rs != 0 {
            let v = match op & 3 {
                1 => operand,
                2 => old | operand,
                3 => old & !operand,
                _ => return None,
            };
            match r {
                0x7a0 => h.select = v as usize & 3,
                0x7a1 => {
                    let mut f = v & 0x0800104c;
                    if f & 4 != 0 && f & 0x08001000 != 0x08001000 {
                        eprintln!("warning: Hazard3 M-mode breakpoint traps unsupported");
                        f &= !4;
                    }
                    h.triggers[h.select].0 = f;
                }
                0x7a2 => h.triggers[h.select].1 = v,
                0x7b0 => h.dcsr = h.dcsr & 0x1c0 | v & 0x9004 | if v & 2 != 0 { 3 } else { 0 },
                0x7b1 => {
                    self.machine.put(c, 32, v).then_some(())?;
                }
                0xbff => self.data = v,
                _ => self.machine.put(c, r, v).then_some(())?,
            }
        }
        self.machine.put(c, rd, old).then_some(())
    }
    fn postexec(&mut self, c: u8) {
        let mut bits = u64::from(self.program[0]) | u64::from(self.program[1]) << 32;
        let mut left = 64;
        while left != 0 {
            let mut raw = bits as u32;
            if raw == 0x00100073 || raw as u16 == 0x9002 {
                break;
            }
            let width = if raw & 3 == 3 {
                32
            } else {
                raw &= 65535;
                16
            };
            if width > left {
                self.error = 3;
                break;
            }
            let ok = if raw & 127 == 0x73 && raw & 0x3000 != 0 {
                self.csr(c, raw).is_some()
            } else {
                self.machine.instruction(c.into(), raw)
            };
            if !ok {
                self.error = 3;
                break;
            }
            left -= width;
            bits >>= width;
        }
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
        if M::HAZARD {
            self.last_command = v;
            let r = v as u16;
            // Execute-only commands leave aarsize and regno unspecified.
            let transfer = v & 0x20000 != 0;
            if v >> 23 != 0
                || v & 0x80000 != 0
                || (transfer && (v >> 20 != 2 || !(0x1000..=0x101f).contains(&r)))
            {
                self.error = 2;
                return;
            }
            if transfer {
                if v & 0x10000 != 0 {
                    self.machine.put(i as u8, r - 0x1000, self.data);
                } else {
                    self.data = self.machine.reg(i as u8, r - 0x1000).unwrap_or_default();
                }
            }
            if v & 0x40000 != 0 {
                self.postexec(i as u8)
            }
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
        if self.sb & 0x7000 != 0 {
            return;
        }
        let n = 1usize << ((self.sb >> 17) & 7);
        if n > 4 {
            self.sb |= 4 << 12;
            return;
        }
        if !self.address.is_multiple_of(n as u32) {
            self.sb |= 3 << 12;
            return;
        }
        let mut b = self.value.to_le_bytes();
        let len = if write {
            self.machine.bus_write(self.address, &b[..n])
        } else {
            b.fill(0);
            self.machine.bus_read(self.address, &mut b[..n])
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
    fn selected(&self) -> u32 {
        (1 << self.hart())
            | if self.control & 0x4000000 != 0 {
                self.window
            } else {
                0
            }
    }
    fn control_harts(&mut self, v: u32) {
        if v & 1 == 0 {
            self.control = 0;
            self.auto = 0;
            self.error = 0;
            self.window = 0;
            self.held = 0;
            for h in &mut self.h {
                h.halt_request = false;
                h.reset_halt = false
            }
            return;
        }
        self.control = v & 0x24010003;
        let selected = self.selected();
        let held = if v & 2 != 0 {
            3
        } else if v & 0x20000000 != 0 {
            selected
        } else {
            0
        };
        let release = self.held & !held;
        if release != 0 {
            self.machine.reset_harts(release)
        }
        self.held = held;
        for i in 0..2 {
            let bit = 1 << i;
            let h = &mut self.h[i];
            if selected & bit != 0 {
                h.halt_request = v >> 31 != 0;
                if v & 4 != 0 {
                    h.reset_halt = false
                }
                if v & 8 != 0 {
                    h.reset_halt = true
                }
                if v & 0x10000000 != 0 {
                    h.reset = false
                }
            }
            if release & bit != 0 {
                h.reset = true;
                h.halt = false;
                h.ack = false;
            }
            if held & bit != 0 {
                continue;
            }
            if (release & bit != 0 && h.reset_halt) || h.halt_request {
                if !h.halt {
                    self.stop(i, 3);
                }
            } else if selected & bit != 0 && v & 0x40000000 != 0 {
                h.ack = true;
                if !h.halt {
                    continue;
                }
                self.machine.resume_mode(i, h.dcsr & 3 == 3);
                h.halt = false;
                if h.dcsr & 4 != 0 && self.run(Some(i)) {
                    self.stop(i, 4)
                }
            }
        }
    }
    fn hart_status(&self) -> u32 {
        let mask = self.selected();
        let mut status = 0x4000a2;
        for (shift, flags) in [
            (8, self.h[0].halt as u32 | (self.h[1].halt as u32) << 1),
            (
                10,
                !((self.h[0].halt as u32) | (self.h[1].halt as u32) << 1),
            ),
            (12, self.held),
            (16, self.h[0].ack as u32 | (self.h[1].ack as u32) << 1),
            (18, self.h[0].reset as u32 | (self.h[1].reset as u32) << 1),
        ] {
            let set = flags & mask & if shift < 12 { !self.held } else { u32::MAX };
            if set != 0 {
                status |= 1 << shift
            }
            if set == mask {
                status |= 2 << shift
            }
        }
        status
    }
    fn dmi(&mut self, r: u32, w: Option<u32>) -> u32 {
        let i = self.hart();
        match (r, w) {
            (4 | 0x20 | 0x21, _) if M::HAZARD => {
                let (slot, mask) = if r == 4 {
                    (&mut self.data, 1)
                } else {
                    (&mut self.program[(r - 32) as usize], 1 << (r - 16))
                };
                let old = *slot;
                if let Some(v) = w {
                    *slot = v
                }
                if self.auto & mask != 0 {
                    self.command(self.last_command)
                }
                return old;
            }
            (0x18, None) if M::HAZARD => return self.auto,
            (0x18, Some(v)) if M::HAZARD => self.auto = v & 0x30001,
            (4, Some(v)) => self.data = v,
            (4, None) => return self.data,
            (0x14, _) if M::HAZARD => return 0,
            (0x15, Some(v)) if M::HAZARD => self.window = v & 3,
            (0x15, None) if M::HAZARD => return self.window,
            (0x10, Some(v)) if M::HAZARD => self.control_harts(v),
            (0x11, None) if M::HAZARD => return self.hart_status(),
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
            (0x16, None) => return 1 | (self.error << 8) | if M::HAZARD { 2 << 24 } else { 0 },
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
            if M::HAZARD {
                h.dcsr = 0xc3;
            }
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

// RP2350 §3.8.5.1–4. Exercise the same CSR fallback as probe-rs.
#[test]
fn hazard_program_buffer() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let mut p = RvProbe::new(
        Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        }),
        u64::MAX,
    );
    p.dmi(0x10, Some(0x80000001));
    assert_eq!(p.dmi(0x16, None), 0x02000001);
    p.dmi(0x17, Some(0x2207b0));
    assert_eq!(p.dmi(0x16, None) & 0x700, 0x200);
    p.dmi(0x16, Some(0x700));
    p.dmi(0x20, Some(0x7b002473));
    p.dmi(0x21, Some(0x00100073));
    p.dmi(0x17, Some(0x240000));
    p.dmi(0x17, Some(0x221008));
    assert_eq!(p.dmi(4, None), 0x400006c3);
    p.dmi(0x20, Some(0x00140413));
    p.dmi(0x17, Some(0x261008));
    p.dmi(0x18, Some(1));
    assert_eq!(p.dmi(4, None), 0x400006c3);
    assert_eq!(p.dmi(4, None), 0x400006c4);
    p.dmi(0x18, Some(0));
    p.dmi(0x20, Some(0x90020405));
    p.dmi(0x17, Some(0x04ffff));
    assert_eq!(p.machine.reg(0, 8), Some(0x400006c7));
    p.dmi(0x20, Some(0x17));
    p.dmi(0x17, Some(0x240000));
    assert_eq!(p.dmi(0x16, None) & 0x700, 0x300);
}

// RP2350 §3.8.5.2–4 and table 416. DMCONTROL changes apply to the union
// of hartsel and the hart array, whereas abstract commands use hartsel alone.
#[test]
fn hazard_group_and_trigger() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let mut p = RvProbe::new(
        Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        }),
        u64::MAX,
    );
    p.dmi(0x15, Some(2));
    p.dmi(0x10, Some(0x84000001));
    assert!(p.h.iter().all(|h| h.halt));
    p.machine.put(0, 32, 0x20000000);
    p.machine.put(1, 1, 45);
    p.dmi(0x10, Some(0xa0010001));
    p.dmi(0x10, Some(0x80010001));
    assert_eq!(p.machine.reg(1, 1), Some(0));
    assert_eq!(p.machine.reg(0, 32), Some(0x20000000));
    p.dmi(0x10, Some(0x80000001));
    for (r, v) in [(0x7a0, 3), (0x7a1, 0x28001047), (0x7a2, 0x20000000)] {
        p.machine.put(0, 8, v);
        p.csr(0, r << 20 | 0x41073).unwrap();
    }
    p.csr(0, 0x7a102473).unwrap();
    assert_eq!(p.machine.reg(0, 8), Some(0x28001044));
    p.dmi(0x10, Some(0x40000001));
    p.run(None);
    assert_eq!(p.h[0].dcsr >> 6 & 7, 2);
    assert_eq!(p.machine.reg(0, 32), Some(0x20000000));
}

// RP2350 §3.8.5, RISC-V Debug 0.13.2 §3.12.18. An SBA error inhibits transfers until cleared.
#[test]
fn hazard_sba() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let mut p = RvProbe::new(
        Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        }),
        u64::MAX,
    );
    p.dmi(0x10, Some(1));
    p.dmi(0x38, Some(0x50000));
    p.dmi(0x39, Some(0x20000001));
    p.dmi(0x3c, Some(12));
    assert_eq!(p.dmi(0x38, None) & 0x7000, 0x3000);
    p.dmi(0x39, Some(0x20000000));
    p.dmi(0x3c, Some(25));
    assert_eq!(p.dmi(0x39, None), 0x20000000);
    p.dmi(0x38, Some(0x57000));
    p.dmi(0x3c, Some(30));
    assert_eq!(p.dmi(0x39, None), 0x20000004);
    p.dmi(0x38, Some(0x140000));
    p.dmi(0x39, Some(0x20000000));
    assert_eq!(p.dmi(0x3c, None), 30);
    p.dmi(0x39, Some(0xd0000000));
    assert_eq!(p.dmi(0x3c, None), 1);
}

// RP2350 §3.8.5.4 and table 418. Resume privilege applies when leaving Debug mode.
#[test]
fn hazard_resume_privilege() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let mut p = RvProbe::new(
        Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        }),
        u64::MAX,
    );
    p.dmi(0x10, Some(0x80000001));
    p.machine.put(0, 8, 0x1000);
    p.csr(0, 0x7b041073).unwrap();
    p.csr(0, 0x7b002473).unwrap();
    assert_eq!(p.machine.reg(0, 8), Some(0x400016c0));
    assert!(p.machine.machine_mode(0));
    p.dmi(0x10, Some(0x40000001));
    assert!(!p.machine.machine_mode(0));
}

// RP2350 §3.8.5.2–3 and RISC-V Debug 0.13.2 §3.12.2.
// Releasing ndmreset through hart 1 leaves hart 0's halt request asserted.
#[test]
fn hazard_reset_halt_selection() {
    use mimop_rp2350::system::{Arch, ArchSel, Rp2350System};
    let mut p = RvProbe::new(
        Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        }),
        u64::MAX,
    );
    p.dmi(0x10, Some(0x80000003));
    assert_eq!(p.dmi(0x11, None) & 0x3f00, 0x3000);
    p.dmi(0x10, Some(0x10001));
    assert!(p.h[0].halt);
    assert!(!p.h[1].halt);
    p.dmi(0x10, Some(0x40000001));
    p.dmi(0x10, Some(0x1000b));
    p.dmi(0x10, Some(1));
    assert!(!p.h[0].halt);
    assert!(p.h[1].halt);
    assert_eq!(p.h[1].dcsr >> 6 & 7, 3);
}
