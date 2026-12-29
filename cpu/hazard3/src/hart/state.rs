//! Save architectural inputs only. Reconstruct interrupt arbitration and
//! memory checks from the register values on restore.
use super::*;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct HartState {
    cfg: Hazard3Config,
    x: [u32; 32],
    pc: u32,
    mstatus: u32,
    privilege: Priv,
    mcounteren: u32,
    mie: u32,
    mip: u32,
    msleep: u32,
    unblock_latch: bool,
    unblock_out: bool,
    mtvec: u32,
    mscratch: u32,
    mepc: u32,
    mcause: u32,
    inhibit: u32,
    mcycle: u64,
    minstret: u64,
    reservation: Option<(u32, Priv)>,
    sleeping: SleepMode,

    pmp_addr: [u32; 16],
    pmp_cfg: [u32; 4],
    pmp_m: u32,
    irq_lines: u64,
    irq_enable: [u32; 4],
    irq_force: [u32; 4],
    irq_priority: [u32; 13],
    irq_context: u32,
}

impl From<Hart> for HartState {
    fn from(h: Hart) -> Self {
        let window = |addr, i: usize| h.irq.read(addr, i as u32, h.mie, false);
        Self {
            cfg: h.cfg,
            x: h.x,
            pc: h.pc,
            mstatus: h.mstatus,
            privilege: h.privilege,
            mcounteren: h.mcounteren,
            mie: h.mie,
            mip: h.mip,
            msleep: h.msleep,
            unblock_latch: h.unblock_latch,
            unblock_out: h.unblock_out,
            mtvec: h.mtvec,
            mscratch: h.mscratch,
            mepc: h.mepc,
            mcause: h.mcause,
            inhibit: h.inhibit,
            mcycle: h.mcycle,
            minstret: h.minstret,
            reservation: h.reservation,
            sleeping: h.sleeping,

            pmp_addr: std::array::from_fn(|i| h.pmp.read(0x3b0 + i as u16)),
            pmp_cfg: std::array::from_fn(|i| h.pmp.read(0x3a0 + i as u16)),
            pmp_m: h.pmp.read(0xbd0),
            irq_lines: h.irq.lines(),
            irq_enable: std::array::from_fn(|i| window(0xbe0, i)),
            irq_force: std::array::from_fn(|i| window(0xbe2, i)),
            irq_priority: std::array::from_fn(|i| window(0xbe3, i)),
            irq_context: window(0xbe5, 0),
        }
    }
}

impl TryFrom<HartState> for Hart {
    type Error = &'static str;
    fn try_from(s: HartState) -> Result<Self, Self::Error> {
        if s.cfg.pmp_regions > 16
            || s.cfg.pmp_grain > 30
            || s.cfg.num_irqs > 52
            || s.cfg.irq_priority_bits > 4
            || s.x[0] != 0
            || s.pc & 1 != 0
            || s.reservation.is_some_and(|(a, _)| a & 15 != 0)
        {
            return Err("invalid Hazard3 state");
        }
        let mut h = Hart::new(s.cfg);
        h.x = s.x;
        h.pc = s.pc;
        h.mstatus = s.mstatus;
        h.privilege = s.privilege;
        h.mcounteren = s.mcounteren;
        h.mie = s.mie;
        h.mip = s.mip;
        h.msleep = s.msleep;
        h.unblock_latch = s.unblock_latch;
        h.unblock_out = s.unblock_out;
        h.mtvec = s.mtvec;
        h.mscratch = s.mscratch;
        h.mepc = s.mepc;
        h.mcause = s.mcause;
        h.inhibit = s.inhibit;
        h.mcycle = s.mcycle;
        h.minstret = s.minstret;
        h.reservation = s.reservation;
        h.sleeping = s.sleeping;

        // Address writes must precede locking a region.
        for (i, v) in s.pmp_addr.into_iter().enumerate() {
            h.pmp.write(0x3b0 + i as u16, v);
        }
        for (i, v) in s.pmp_cfg.into_iter().enumerate() {
            h.pmp.write(0x3a0 + i as u16, v);
        }
        h.pmp.write(0xbd0, s.pmp_m);
        for n in 0..52 {
            h.irq.set(n, s.irq_lines & (1 << n) != 0);
        }
        for (addr, values) in [
            (0xbe0, &s.irq_enable[..]),
            (0xbe2, &s.irq_force[..]),
            (0xbe3, &s.irq_priority[..]),
        ] {
            for (i, &v) in values.iter().enumerate() {
                h.irq.write(addr, v, i as u32);
            }
        }
        h.irq.write(0xbe5, s.irq_context, 0);
        h.refresh_irq();
        h.refresh_mem_check();
        Ok(h)
    }
}
