mod acl;
mod mwu;
mod temp;
mod trace;
const TEMP: u32 = 0x4000c000;
pub(crate) mod power;
use power::Dma;
mod rng;
const RNG: u32 = 0x4000d000;
mod wdt;
const WDT: u32 = 0x40010000;
pub enum Action {
    None,
    Flush,
    Reset,
}
mod pwm;
use pwm::PWM;
mod devices;
use mimop::usb::link::{Controller, Link};
mod comparator;
use comparator::COMP;
mod cc310;
mod crypto;
mod nfct;
mod pdm;
const NFCT: u32 = 0x40005000;
mod qspi;
const PDM: u32 = 0x4001d000;
mod radio;
const QSPI: u32 = 0x40029000;
const RADIO: u32 = 0x40001000;
mod ecb;
const CRYPTO: u32 = 0x4000f000;
mod i2s;
const I2S: u32 = 0x40025000;
pub(crate) mod pin_functions;
mod qdec;
const ECB: u32 = 0x4000e000;
mod saadc;
use devices::{ADC, Signal};
use qdec::QDEC;
mod events;
mod host;
mod master;
#[cfg(test)]
mod master_tests;
mod nvmc;
#[cfg(test)]
mod serial_tests;
mod slots;
mod terminal;
const MASTER: [u32; 4] = [0x40003000, 0x40004000, 0x40023000, 0x4002f000];
const UART: [u32; 2] = [0x40002000, 0x40028000];
use crate::ip::{gpio::Port, gpiote::Gpiote, ppi::Ppi, rtc::Rtc, timer::Timer};
use crate::{Chip, clock::Clock};
use events::channels;
use mimop::{
    bus::{AccessWidth, BusAccessor, BusError},
    time::Tick,
};
use mimop_cortex_m::v7m::{
    bus::{PollBus, V7mBus},
    elf::ElfTarget,
    nvic::Nvic,
};
use serde::{Deserialize, Serialize};
pub(crate) use slots::name;

pub const RAM: u32 = 0x2000_0000;
pub const SIZE: u32 = 256 * 1024;
const CLOCK_POWER: u32 = 0x4000_0000;
const TIMER: [u32; 5] = [0x40008000, 0x40009000, 0x4000a000, 0x4001a000, 0x4001b000];
const PPI: u32 = 0x4001f000;
const GPIOTE: u32 = 0x4000_6000;
const RTC: [u32; 3] = [0x4000_b000, 0x4001_1000, 0x4002_4000];
const P0: u32 = 0x5000_0000;
const P1: u32 = P0 + 0x300;
const FICR_TEMP_A0: u32 = 0x1000_0404;
const FICR_TEMP_T4: u32 = 0x1000_0444;
const FICR_VARIANT: u32 = 0x1000_0104;
fn register(reg: &mut u32, w: Option<u32>, max: u32) -> Option<u32> {
    if let Some(v) = w {
        if v > max {
            return None;
        }
        *reg = v;
    }
    Some(*reg)
}
#[derive(Serialize, Deserialize)]
pub struct Bus {
    /// Vector table of the application. Zero unless a boot block precedes it.
    pub boot_vectors: u32,
    pub(crate) flash: Vec<u8>,
    pub ram: Vec<u8>,
    pub analog: [Option<u32>; 8],
    uicr: Vec<u32>,
    pall: u8,
    pub(crate) debugctrl: u16,
    forced: bool,
    sw_disabled: bool,
    pub(crate) erase_due: Option<u64>,
    pub(crate) ctrl_reset: bool,
    reset_pin: bool,
    nvmc: nvmc::Nvmc,
    adc: Box<saadc::Saadc>,
    temp: temp::Temp,
    pub(crate) temperature: i32,
    egu: [Signal; 6],
    qdec: qdec::Qdec,
    nfct: Box<nfct::Tag>,
    pdm: pdm::Pdm,
    qspi: Box<qspi::Qspi>,
    radio: Box<radio::Radio>,
    cc310: cc310::Host,
    crypto: crypto::Accelerator,
    ecb: ecb::Ecb,
    i2s: i2s::I2s,
    comp: comparator::Comparator,
    pub analog_wake: Option<u64>,
    rng: rng::Rng,
    wdt: wdt::Watchdog,
    resetreas: u32,
    pub(crate) supply: (u16, Option<u16>),
    pub(crate) regulated: bool,
    pofcon: u32,
    low_supply: [bool; 2],
    pub(crate) identity: [u32; 5],
    acl: [acl::Region; 8],
    pub(crate) acl_enabled: bool,
    trace: trace::Trace,
    #[serde(skip)]
    pub(crate) debug_access: bool,
    mwu: mwu::Watch,
    power: power::Power,
    pwm: Box<[pwm::Pwm; 4]>,
    pwm_output: (u64, u64),
    pub ports: [Port; 2],
    clock: Clock,
    pub usb: Box<Link<crate::usbd::Device>>,
    rtc: [Rtc; 3],
    pub gpiote: Gpiote,
    pub timers: [Timer; 5],
    pub ppi: Ppi,
    ppi_tasks: Vec<u32>,
    ppi_due: Option<u64>,
    pub pads: u64,
    pub pullups: u64,
    pub pressed: u64,
    pub drive: u64,
    pub level: u64,
    pub detect: u8,
    pub events: Vec<u32>,
    pub failure: Option<String>,
    pub uart: Box<[crate::ip::uart::Uart; 2]>,
    pub master: Box<[crate::ip::master::Master; 4]>,
    pub wired: Vec<(mimop::bus_component::BusComponentSpec, u8)>,
    pub serial_wires: Vec<[u8; 2]>,
    pub host: Box<host::Host>,
    serial_due: [Option<u64>; 9],
    next_due: Option<u64>,
    #[serde(skip)]
    usb_due: Option<u64>,
    device_due: Option<u64>,
    hwfc: u8,
    irq_dirty: u32,
    now: u64,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            boot_vectors: 0,
            flash: vec![255; Self::FLASH_SIZE as usize],
            ram: vec![0; SIZE as usize],
            analog: Default::default(),
            pall: 255,
            debugctrl: 0xffff,
            forced: false,
            sw_disabled: false,
            erase_due: None,
            ctrl_reset: false,
            reset_pin: false,
            uicr: vec![!0; 194],
            nvmc: Default::default(),
            adc: Default::default(),
            temp: Default::default(),
            temperature: 100,
            egu: Default::default(),
            qdec: Default::default(),
            nfct: Default::default(),
            pdm: Default::default(),
            qspi: Default::default(),
            radio: Default::default(),
            cc310: Default::default(),
            crypto: Default::default(),
            ecb: Default::default(),
            i2s: Default::default(),
            comp: Default::default(),
            analog_wake: None,
            rng: Default::default(),
            wdt: Default::default(),
            resetreas: 0,
            supply: (3300, None),
            regulated: false,
            pofcon: 0,
            low_supply: [false; 2],
            identity: [
                0x52840,
                u32::from_le_bytes(*b"MIMP"),
                1,
                0x52840,
                0xffffc001,
            ],
            acl: Default::default(),
            acl_enabled: false,
            trace: Default::default(),
            debug_access: false,
            mwu: Default::default(),
            power: Default::default(),
            pwm: Default::default(),
            pwm_output: (0, 0),
            ports: Default::default(),
            clock: Clock::default(),
            usb: Box::new(Link::new(Default::default(), false)),
            rtc: Default::default(),
            gpiote: Default::default(),
            timers: Default::default(),
            ppi: Default::default(),
            ppi_tasks: Vec::new(),
            ppi_due: None,
            pads: Default::default(),
            pullups: Default::default(),
            pressed: Default::default(),
            drive: Default::default(),
            level: Default::default(),
            detect: Default::default(),
            events: Default::default(),
            failure: Default::default(),
            uart: Default::default(),
            master: Default::default(),
            wired: vec![],
            serial_wires: vec![],
            host: Default::default(),
            serial_due: [None; 9],
            next_due: None,
            usb_due: None,
            device_due: None,
            hwfc: 0,
            irq_dirty: 0,
            now: 0,
        }
    }
}
impl Bus {
    fn earliest_device(&self) -> Option<u64> {
        [
            self.trace.due,
            self.trace.sync_due,
            self.mwu.due(),
            self.nvmc.due,
            self.ppi_due,
            self.usb_due,
            self.adc.signal.due,
            self.wdt.signal.due,
            self.rng.signal.due,
            self.temp.signal.due,
            self.qdec.signal.due,
            self.ecb.signal.due,
            self.crypto.signal.due,
            self.radio.signal.due,
            self.qspi.edge,
            self.qspi.signal.due,
            self.qspi.erase_due(),
            self.pdm.signal.due,
            self.nfct.signal.due,
            self.i2s.signal.due,
            self.comp.signal.due,
        ]
        .into_iter()
        .chain(self.pwm.iter().map(|p| p.signal.due))
        .flatten()
        .min()
    }
    fn earliest(&self) -> Option<u64> {
        let mut next = self.device_due;
        for &due in &self.serial_due {
            if due.is_some() && (next.is_none() || due < next) {
                next = due
            }
        }
        next
    }
    fn schedule_serial(&mut self) {
        self.next_due = self.earliest()
    }
    fn schedule(&mut self) {
        self.device_due = self.earliest_device();
        self.schedule_serial()
    }
    pub(crate) fn protected(&self) -> bool {
        self.forced || !(self.pall == 255 || self.pall == 0x5a && self.sw_disabled)
    }
    pub fn reset_held(&self) -> bool {
        self.erase_due.is_some()
            || self.ctrl_reset
            || self.reset_pin && self.drive & !self.level & (1 << 18) != 0
    }
    /// Set the factory ID and device address in least-significant-octet order.
    pub fn set_identity(&mut self, id: u64, address: [u8; 6], random: bool) {
        let [a, b, c, d, e, f] = address;
        self.identity = [
            id as u32,
            (id >> 32) as u32,
            random.into(),
            u32::from_le_bytes([a, b, c, d]),
            u32::from_le_bytes([e, f, 255, 255]),
        ];
    }
    pub(crate) fn recover(&mut self) {
        self.flash.fill(255);
        self.uicr.fill(!0);
        self.ram.fill(0);
        self.nvmc.progress.fill(0);
        self.reset();
    }
    pub fn reset(&mut self) {
        let mut fresh = Self {
            boot_vectors: self.boot_vectors,
            ..Self::default()
        };
        std::mem::swap(&mut fresh.flash, &mut self.flash);
        std::mem::swap(&mut fresh.ram, &mut self.ram);
        std::mem::swap(&mut fresh.uicr, &mut self.uicr);
        fresh.pall = fresh.uicr[0x208 / 4] as u8;
        fresh.debugctrl = fresh.uicr[0x210 / 4] as u16;
        fresh.ctrl_reset = self.ctrl_reset;
        fresh.erase_due = self.erase_due;
        let pin = fresh.uicr[0x200 / 4];
        fresh.reset_pin = pin == fresh.uicr[0x204 / 4] && pin & 0x8000003f == 18;
        fresh.nvmc.progress.clone_from(&self.nvmc.progress);
        fresh.nvmc.tags = vec![u32::MAX; self.nvmc.tags.len()];
        fresh.radio.mhr_format = self.radio.mhr_format;
        fresh.identity = self.identity;
        fresh.clock.trace = self.clock.trace;
        fresh.supply = self.supply;
        if self.regulated
            && let Some(v) = self.supply.1
            && let Err(e) = fresh.set_vddh_mv(v)
        {
            fresh.failure = Some(e.into());
        }
        fresh.now = self.now;
        fresh.nfct.field = self.nfct.field;
        fresh.pdm.taps = std::mem::take(&mut self.pdm.taps);
        fresh.pdm.samples = std::mem::take(&mut self.pdm.samples);
        fresh.keep_nor(self);
        fresh.inherit_usb(self);
        fresh.resetreas = self.resetreas;
        fresh.analog = self.analog;
        fresh.temperature = self.temperature;
        fresh.pullups = self.pullups;
        fresh.pressed = self.pressed;
        fresh.drive = self.drive;
        fresh.level = self.level;
        fresh.keep_components(self);
        fresh.resolve();
        *self = fresh;
    }
    pub fn sample(&mut self, nvic: &mut Nvic<Chip>) -> Action {
        let mut changed = Action::None;
        nvic.set_line(42, self.cc310.irq());
        nvic.set_line(32, self.mwu.events.irq());
        nvic.set_line(0, self.clock.events.irq());
        nvic.set_line(6, self.gpiote.events.irq());
        for (i, irq) in [11, 17, 36].into_iter().enumerate() {
            nvic.set_line(irq, self.rtc[i].events.irq())
        }
        for (i, irq) in [8, 9, 10, 26, 27].into_iter().enumerate() {
            nvic.set_line(irq, self.timers[i].events.irq())
        }
        while self.irq_dirty != 0 {
            let i = self.irq_dirty.trailing_zeros() as usize;
            self.irq_dirty &= self.irq_dirty - 1;
            match i {
                0..=1 => nvic.set_line([2, 40][i], self.uart[i].irq()),
                2..=5 => nvic.set_line([3, 4, 35, 47][i - 2], self.master[i - 2].irq()),
                6..=13 => nvic.set_line(
                    [7, 28, 33, 34, 45, 16, 13, 12][i - 6],
                    self.signal(i).events.irq(),
                ),
                14 => return Action::Reset,
                15 => changed = Action::Flush,
                16 => nvic.set_line(39, self.usb.device.events.irq()),
                17..=22 => nvic.set_line(i + 3, self.egu[i - 17].events.irq()),
                23 => nvic.set_line(18, self.qdec.signal.events.irq()),
                24 => nvic.set_line(19, self.comp.signal.events.irq()),
                25 => nvic.set_line(14, self.ecb.signal.events.irq()),
                26 => nvic.set_line(37, self.i2s.signal.events.irq()),
                27 => nvic.set_line(15, self.crypto.signal.events.irq()),
                28 => nvic.set_line(1, self.radio.signal.events.irq()),
                29 => nvic.set_line(41, self.qspi.signal.events.irq()),
                30 => nvic.set_line(29, self.pdm.signal.events.irq()),
                31 => nvic.set_line(5, self.nfct.signal.events.irq()),
                _ => unreachable!(),
            }
        }
        nvic.repend_held();
        changed
    }
    fn access(&mut self, a: u32, w: Option<u32>) -> Option<u32> {
        if (0xe0040000..0xe0041000).contains(&a) {
            return self.trace_reg(a, w);
        }
        if !a.is_multiple_of(4) {
            return None;
        }
        let base = a & !4095;
        let o = a - base;
        if let Some(i) = RTC.iter().position(|&b| b == base) {
            return self.rtc[i].access(o, w, i);
        }
        if let Some(i) = TIMER.iter().position(|&b| b == base) {
            let t = &mut self.timers[i];
            if Timer::is_task(o, channels(i)) {
                if w == Some(1) {
                    let flags = t.task(o, channels(i));
                    events::emit(&mut self.events, base + crate::ip::EVENTS_COMPARE, flags)
                }
                return Some(0);
            }
            return t.access(o, w, channels(i));
        }
        match base {
            0x5002a000 | 0x5002b000 => {
                return self
                    .cc310
                    .access(a - 0x5002a000, w, &mut self.ram, &self.power)
                    .or_else(|| {
                        self.failure = Some(format!(
                            "unsupported CryptoCell engine or host access at {a:#010x}"
                        ));
                        None
                    });
            }
            0x40014000..=0x40019000 => return self.device(base, o, w),
            ADC | WDT | RNG | TEMP | QDEC | COMP | NFCT | PDM | QSPI | RADIO | CRYPTO | ECB
            | I2S => {
                return self.device(base, o, w);
            }
            PPI => {
                if let (Some(addr), Some(task)) = (w, Ppi::endpoints(o))
                    && !events::valid(addr, task)
                {
                    self.failure = Some(format!(
                        "unsupported PPI endpoint {} {addr:#010x}",
                        name(addr)
                    ));
                    return None;
                }
                return self.ppi.access(o, w);
            }
            CLOCK_POWER if o == 0x550 => {
                if let Some(v) = w {
                    if v as u8 != 0 {
                        return None;
                    }
                    self.forced = true;
                }
                return Some(if self.forced { 0 } else { u32::MAX });
            }
            CLOCK_POWER if o == 0x558 => {
                if let Some(v) = w {
                    if !matches!(v as u8, 0 | 0x5a) {
                        return None;
                    }
                    self.sw_disabled = v as u8 == 0x5a;
                }
                return Some(if self.sw_disabled { 0x5a } else { 0 });
            }
            CLOCK_POWER if o == 0x510 => return self.pof_config(w),
            CLOCK_POWER if o == 0x640 && w.is_none() => {
                return Some(self.supply.1.is_some().into());
            }
            0x4001e000 if (0x800..=0x87c).contains(&o) => return self.acl_config(o, w),
            0x40020000 => return self.mwu.access(o, w),
            CLOCK_POWER if o == 0x400 => {
                if let Some(v) = w {
                    self.resetreas &= !v;
                }
                return Some(self.resetreas);
            }
            CLOCK_POWER
                if o == 0x500
                    && w == Some(1)
                    && self.comp.enable == 1
                    && self.comp.signal.due.is_some() =>
            {
                return None;
            }
            CLOCK_POWER if matches!(o, 0x500 | 0x51c | 0x520 | 0x900..=0x988) => {
                if o >= 0x900 && w.is_some() {
                    self.irq_dirty |= 1 << 15;
                }
                return self.power.access(&mut self.ram, o, w);
            }
            CLOCK_POWER => {
                let r = self.clock.access(self.now, o, w);
                if o == 0x55c && w.is_some() {
                    self.resolve()
                }
                if w == Some(1) && o <= 4 {
                    self.schedule_usb()
                }
                return r;
            }
            devices::USBD => return self.usbd(o, w),
            0x4006e000 => return self.usb.device.magic(o, w),
            GPIOTE => {
                let r = self.gpiote.access(o, w)?;
                if w.is_some() {
                    self.resolve()
                }
                return Some(r);
            }
            P0 => {
                let i = usize::from(a >= P1 + 0x504);
                if self.ports[i].clearing_latch(a - [P0, P1][i], w.unwrap_or(0)) {
                    self.detect &= !(1 << i);
                }
                let r = self.ports[i].access(a - [P0, P1][i], w, 32 >> i)?;
                if w.is_some() {
                    self.resolve()
                }
                return Some(r);
            }
            _ if PWM.contains(&base) => return self.device(base, o, w),
            _ => {
                if let Some(i) = UART.iter().position(|&b| b == base) {
                    return self.uart_access(i, o, w);
                }
                if let Some(i) = MASTER.iter().position(|&b| b == base) {
                    let result = self.with_master(i, Some(o), |m, c| m.access(i, c, o, w));
                    if i < 2 && w.is_some() && (o <= 0x34 || o == 0x500) {
                        self.wake_target(i);
                        self.sync_twi(i);
                        self.sync_twi(1 - i)
                    }
                    if i == 3 && w.is_some() {
                        self.resolve()
                    }
                    return result;
                }
            }
        }
        match a {
            // embassy-nrf 0.11.0 src/lib.rs:883-899 copies anomaly 66 coefficients.
            FICR_TEMP_A0..=FICR_TEMP_T4 if w.is_none() => {
                Some(temp::FACTORY[((a - FICR_TEMP_A0) / 4) as usize])
            }
            0x10000060..=0x10000064 if w.is_none() => {
                Some(self.identity[((a - 0x10000060) / 4) as usize])
            }
            0x100000a0..=0x100000a8 if w.is_none() => {
                Some(self.identity[2 + ((a - 0x100000a0) / 4) as usize])
            }
            0x10000108 if w.is_none() => Some(0x2004),
            0x10000450 if w.is_none() => Some(0xffffff5f),
            0x10000c0c if w.is_none() => Some(0x210),
            0x10000010 if w.is_none() => Some(4096),
            0x10000014 | 0x1000010c if w.is_none() => Some(256),
            0x10000100 if w.is_none() => Some(0x52840),
            0x10000110 if w.is_none() => Some(1024),
            FICR_VARIANT if w.is_none() => Some(u32::from_be_bytes(*b"AACA")),
            // FICR is flash. Words the product specification leaves out read as erased.
            0x10000000..=0x10000fff if w.is_none() && a & 3 == 0 => Some(!0),
            0..=0xfffff | 0x10001000..=0x10001fff | 0x4001e000..=0x4001efff => {
                self.nonvolatile(a, w).or_else(|| {
                    self.failure.get_or_insert_with(||format!(
                        "unsupported NVMC register, CONFIG, busy write, erase or page at {a:#010x}"
                    ));
                    None
                })
            }
            _ => None,
        }
    }
    fn store(&mut self, address: u32, data: &[u8]) -> Result<(), BusError> {
        let i =
            Self::sram_offset(address, data.len() as u32).ok_or(BusError::Unmapped { address })?;
        if !self.power.accessible(i, data.len()) {
            return Err(BusError::Unmapped { address });
        }
        self.load_sram(i, data);
        Ok(())
    }
}
impl PollBus for Bus {
    type Chip = Chip;
    fn peek(&self, a: u32, width: usize) -> Option<u32> {
        if (0x12000000..0x1a000000).contains(&a) {
            return self.qspi.peek(a - 0x12000000, width);
        }
        let (memory, i) = if a < RAM {
            if self.denied(a, width as u32, 2) {
                return Some(0);
            }
            (&self.flash, a as usize)
        } else {
            if !self.power.accessible((a - RAM) as usize, width) {
                return None;
            }
            (&self.ram, (a - RAM) as usize)
        };
        let mut bytes = [0; 4];
        bytes
            .get_mut(..width)?
            .copy_from_slice(memory.get(i..i.checked_add(width)?)?);
        Some(u32::from_le_bytes(bytes))
    }
    fn is_poll_register(&self, _: u32, _: AccessWidth) -> bool {
        false
    }
    fn poll_value(&self, _: u32, _: AccessWidth, _: Tick) -> Option<(u32, Tick)> {
        None
    }
    fn next_event(&self) -> Option<Tick> {
        if !self.clock.active[1]
            && self.clock.due == [None; 2]
            && !self.timers.iter().any(|t| t.running)
        {
            return self.next_due.map(Tick);
        }
        let rtc = self
            .rtc
            .iter()
            .filter(|_| self.clock.active[1])
            .filter_map(Rtc::deadline)
            .map(|d| self.now.saturating_add(d));
        let timers = self
            .timers
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.deadline(channels(i)))
            .map(|d| self.now.saturating_add(d));
        rtc.chain(timers)
            .chain(self.next_due)
            .chain(self.clock.due.into_iter().flatten())
            .min()
            .map(Tick)
    }
}
impl V7mBus for Bus {
    fn zero_vectors(&self) -> u32 {
        self.boot_vectors
    }
    fn cpu_load<const FLASH: bool>(&mut self, a: u32, w: AccessWidth) -> Result<u32, BusError> {
        let (value, n) = match w {
            AccessWidth::Byte => (self.read8(&(), a)?.into(), 1),
            AccessWidth::HalfWord => (self.read16(&(), a)?.into(), 2),
            AccessWidth::Word => (self.read32(&(), a)?, 4),
        };
        if (0x12000000..0x1a000000).contains(&a) {
            self.xip_read(a, n, self.now);
        }
        Ok(value)
    }
    fn trace_access(
        &mut self,
        a: u32,
        width: AccessWidth,
        w: Option<u32>,
        enabled: bool,
    ) -> Option<u32> {
        if a < 0xe0000080 && a & 3 == 0 {
            let port = (a & 127) / 4;
            if enabled
                && self.trace.ter & (1 << port) != 0
                && let Some(v) = w
            {
                self.packet((port << 3) as u8, width, v);
            }
            return Some(1);
        }
        self.trace_reg(a, w)
    }
    fn trace_data(&mut self, h: u8, width: AccessWidth, value: u32) {
        if self.trace.tcr & 8 != 0 {
            self.packet(h, width, value)
        }
    }

    const FLASH_BASE: u32 = 0;
    const FLASH_SIZE: u32 = 1024 * 1024;
    const SRAM_BASE: u32 = RAM;
    const SRAM_SIZE: u32 = SIZE;
    const FLASH_STORE_MMIO: bool = true;
    const BIT_BAND: bool = false;
    fn set_now(&mut self, t: Tick) {
        self.advance(t.0);
    }
    type ReadMark = ();
    fn read_mark(&self) {}
    fn read_needs_boundary(&self, _: (), _: u32) -> bool {
        false
    }
    fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
        (self.power.gated == 0 && !self.watching()).then_some(&mut self.ram)
    }
}
impl ElfTarget for Bus {
    fn load_flash(&mut self, i: usize, b: &[u8]) {
        self.flash[i..i + b.len()].copy_from_slice(b)
    }
    fn load_sram(&mut self, i: usize, b: &[u8]) {
        self.ram[i..i + b.len()].copy_from_slice(b)
    }
}
impl BusAccessor<()> for Bus {
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        if self.denied(address, 1, 2) {
            return Err(BusError::Unmapped { address });
        }
        if self.watching() {
            self.watch_access(address, 1, true)
        }
        self.peek(address, 1)
            .map(|v| v as u8)
            .ok_or(BusError::Unmapped { address })
    }
    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        if self.denied(address, 2, 2) {
            return Err(BusError::Unmapped { address });
        }
        if self.watching() {
            self.watch_access(address, 2, true)
        }
        self.peek(address, 2)
            .map(|v| v as u16)
            .ok_or(BusError::Unmapped { address })
    }
    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        if self.denied(address, 4, 2) {
            return Err(BusError::Unmapped { address });
        }
        if self.watching() {
            self.watch_access(address, 4, true)
        }
        // Polling a UART event cannot start a transfer or change the pin state.
        if let Some(i) = UART.iter().position(|&base| address & !4095 == base) {
            let o = address & 4095;
            let uart = &mut self.uart[i];
            if crate::ip::uart::endpoint(o, false, uart.mode) {
                return uart
                    .events
                    .access(o, Some((o - 256) / 4), None)
                    .ok_or(BusError::Unmapped { address });
            }
        }
        self.peek(address, 4)
            .or_else(|| self.access(address, None))
            .ok_or(BusError::Unmapped { address })
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        if self.watching() {
            self.watch_access(a, 1, false)
        }
        self.store(a, &[v])
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        if self.watching() {
            self.watch_access(a, 2, false)
        }
        self.store(a, &v.to_le_bytes())
    }
    fn write32(&mut self, _: &(), address: u32, v: u32) -> Result<(), BusError> {
        if self.acl_enabled && self.denied_write(address, v) {
            return Err(BusError::ReadOnly { address });
        }
        if self.watching() {
            self.watch_access(address, 4, false)
        }
        if Self::sram_offset(address, 4).is_some() {
            return self.store(address, &v.to_le_bytes());
        }
        if self.access(address, Some(v)).is_none() {
            if let Some(mode) = slots::selected(address, v) {
                self.failure = Some(format!("unsupported {mode} at {address:#010x}"))
            }
            return Err(BusError::Unmapped { address });
        }
        self.propagate();
        Ok(())
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        self.peek(a, 2).map(|v| v as u16)
    }
}

impl Bus {
    pub fn valid(&self, tick: u64) -> bool {
        self.now == tick
            && self.serial_wires.iter().flatten().all(|p| *p < 48)
            && self.valid_host()
            && self.usb.device.valid()
            && self.clock.vbus
                == if self.usb.cable {
                    if self.clock.ready.is_some() { 1 } else { 3 }
                } else {
                    0
                }
            && self.master.iter().enumerate().all(|(i, m)| {
                (m.mode == 0 || crate::ip::master::modes(i).contains(&m.mode))
                    && m.valid()
                    && m.due == self.serial_due[i + 2]
            })
            && self.uart.iter().all(|u| u.valid())
            && self.uart[1].mode != 4
            && self.hwfc < 4
            && self.next_due.is_none_or(|d| d > tick)
            && self.device_due == self.earliest_device()
            && self.next_due == self.earliest()
            && self.nvmc.valid()
            && self.adc.valid()
            && self.temp.valid()
            && (-160..=340).contains(&self.temperature)
            && self.qdec.valid()
            && self.ecb.valid()
            && self.crypto.valid()
            && self.cc310.valid()
            && self.radio.valid()
            && self.qspi.valid()
            && self.pdm.valid()
            && self.nfct.valid()
            && self.i2s.valid()
            && self.comp.valid()
            && self
                .analog_wake
                .is_none_or(|due| due > tick && self.off_mode())
            && self.egu.iter().all(|s| s.valid(0xffff) && s.due.is_none())
            && self.rng.valid()
            && self.wdt.valid()
            && self.pwm.iter().all(|p| p.valid(tick))
            && self.pwm_output == self.pwm_levels()
            && self.uicr.len() == 194
            && self.irq_dirty == 0
            && self
                .uart
                .iter()
                .enumerate()
                .all(|(i, u)| (self.hwfc & (1 << i) != 0) == (u.mode != 0 && u.config & 1 != 0))
            && self
                .uart
                .iter()
                .enumerate()
                .all(|(i, u)| u.deadline() == self.serial_due[i])
            && self.flash.len() == Self::FLASH_SIZE as usize
            && self.ram.len() == SIZE as usize
            && self.analog.iter().flatten().all(|&mv| mv <= 3300)
            && self.events.is_empty()
            && self.ppi_tasks.is_empty() == self.ppi_due.is_none()
            && self
                .ppi_tasks
                .iter()
                .all(|&a| a != 0 && events::valid(a, true))
            && self.failure.is_none()
            && self.drive >> 48 == 0
            && self.level & !self.drive == 0
            && self.pressed & !self.pullups == 0
            && self.clock.due.iter().flatten().all(|&due| due > tick)
            && self.rtc.iter().all(Rtc::valid)
            && self.timers.iter().all(Timer::valid)
    }
}
