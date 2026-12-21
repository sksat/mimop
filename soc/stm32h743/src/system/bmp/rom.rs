//! RM0433 §60. Trace components provide discovery metadata only.
pub(super) const MCU: u32 = 0xe00fe000;
pub(super) const APB: u32 = 0xe00e0000;
const SYSTEM_APB: u32 = 0x5c000000;
const M7: u32 = 0xe00ff000;
const SCS: u32 = 0xe000e000;
const DWT: u32 = 0xe0001000;
const FPB: u32 = 0xe0002000;
const DBGMCU: u32 = APB + 0x1000;
const SWO: u32 = APB + 0x3000;
const FUNNEL: u32 = APB + 0x4000;
const SYSTEM_FUNNEL: u32 = APB + 0x13000;
const TPIU: u32 = APB + 0x15000;
const APB_PAGES: &[u32] = &[DBGMCU, SWO, FUNNEL, SYSTEM_FUNNEL, TPIU];
const PAGE_MASK: u32 = !0xfff;
const ARM: u32 = 0x43b;
const ST: u32 = 0x020;
const DEVARCH: u32 = 0xfbc;
const DEVTYPE: u32 = 0xfcc;
const PIDR4: u32 = 0xfd0;
const PIDR0: u32 = 0xfe0;
const PIDR1: u32 = 0xfe4;
const PIDR2: u32 = 0xfe8;
const PIDR3: u32 = 0xfec;
const CIDR0: u32 = 0xff0;
const CIDR1: u32 = 0xff4;
const CIDR2: u32 = 0xff8;
const CIDR3: u32 = 0xffc;

// probe-rs 0.31 sends AP2 memory packets with APSEL=0. Only mirror known pages.
pub(super) fn view(ap: u8, a: u32) -> (u8, u32) {
    let page = a & PAGE_MASK;
    if ap == 0 && (SYSTEM_APB..SYSTEM_APB + 0x20000).contains(&a) {
        (2, APB + (a - SYSTEM_APB))
    } else if ap == 2 || (ap == 0 && (page == APB || APB_PAGES.contains(&page))) {
        (2, a)
    } else {
        (0, a)
    }
}
pub(super) fn alias(a: u32) -> Option<u32> {
    (a & PAGE_MASK == DBGMCU).then(|| SYSTEM_APB + (a - APB))
}
pub(super) fn component(ap: u8, a: u32) -> Option<u32> {
    let page = a & PAGE_MASK;
    let off = a & !PAGE_MASK;
    let (class, designer, part, ty, entries): (u32, u32, u32, u32, &[u32]) = match (ap, page) {
        (0, MCU) => (1, ST, 0x450, 0, &[M7]),
        (0, M7) => (1, ARM, 0x4c7, 0, &[SCS, DWT, FPB]),
        (2, APB) => (1, ST, 0x450, 0, APB_PAGES),
        (0, SCS) => (14, ARM, 0x00c, 0, &[]),
        (0, DWT) => (14, ARM, 2, 0, &[]),
        (0, FPB) => (14, ARM, 0x00e, 0, &[]),
        (2, DBGMCU) => (14, ST, 0x450, 0, &[]),
        (2, FUNNEL | SYSTEM_FUNNEL) => (9, ARM, 0x908, 0x12, &[]),
        (2, SWO) => (9, ARM, 0x914, 0x11, &[]),
        (2, TPIU) => (9, ARM, 0x912, 0x11, &[]),
        _ => return None,
    };
    Some(match off {
        // Signed relative offsets keep both views identical. PRESENT and FORMAT are set.
        0..0xf00 if !entries.is_empty() => entries
            .get((off / 4) as usize)
            .map_or(0, |dest| dest.wrapping_sub(page) | 3),
        DEVARCH | 0xfd4..=0xfdc | PIDR3 => 0,
        DEVTYPE => ty,
        PIDR4 => designer >> 8,
        PIDR0 => part & 255,
        PIDR1 => (designer & 15) << 4 | part >> 8,
        PIDR2 => 8 | (designer >> 4) & 7,
        CIDR0 => 0x0d,
        CIDR1 => class << 4,
        CIDR2 => 5,
        CIDR3 => 0xb1,
        _ => return None,
    })
}
