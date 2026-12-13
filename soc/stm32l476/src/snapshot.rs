//! Side-effect-free STM32L476 point-in-time state capture.
use crate::{
    gpio::{PortId, reg as gpio_reg},
    system::Stm32l476System,
    usart::{UsartId, reg::*},
};
use essiun_core::board::FaultPolicy;
use essiun_core::time::Tick;
use essiun_cortex_m::mainline::state::ExecMode;
use essiun_cortex_m::v6m::systick;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSnapshot {
    pub r: [u32; 13],
    pub sp: u32,
    pub lr: u32,
    pub pc: u32,
    pub msp: u32,
    pub psp: u32,
    pub xpsr: u32,
    pub primask: bool,
    pub basepri: u8,
    pub faultmask: bool,
    pub control: u8,
    pub mode: ExecMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScsSnapshot {
    pub actlr: u32,
    pub vtor: u32,
    pub aircr_prigroup: u32,
    pub scr: u32,
    pub ccr: u32,
    pub shpr: [u32; 3],
    pub shcsr: u32,
    pub icsr: u32,
    pub nvic_enabled: [u32; 3],
    pub nvic_pending: [u32; 3],
    pub nvic_active: [u32; 3],
    pub nvic_line: [u32; 3],
    pub nvic_priority: Vec<u8>,
    pub system_pending: [bool; 3],
    pub nmi_active: bool,
    pub hardfault_active: bool,
    pub reset_request: bool,
    pub unsupported_request: Option<&'static str>,
    pub cfsr: u32,
    pub hfsr: u32,
    pub dfsr: u32,
    pub mmfar: u32,
    pub bfar: u32,
    pub afsr: u32,
    pub systick_csr: u32,
    pub systick_rvr: u32,
    pub systick_cvr: u32,
    pub systick_countflag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RccSnapshot {
    pub sysclk_hz: u32,
    pub hclk_hz: u32,
    pub pclk1_hz: u32,
    pub pclk2_hz: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioSnapshot {
    pub port: PortId,
    pub moder: u32,
    pub ascr: u32,
    pub odr: u32,
    pub idr: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsartSnapshot {
    pub id: UsartId,
    pub sr: u32,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub brr: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stm32l476Snapshot {
    pub sleep: Option<crate::sleep::SleepKind>,
    pub event_register: bool,
    pub tick: Tick,
    pub executed_instructions: u64,
    pub halt_reason: Option<String>,
    pub lockup: bool,
    pub fault_policy: FaultPolicy,
    pub cpu: CpuSnapshot,
    pub scs: ScsSnapshot,
    pub rcc: RccSnapshot,
    pub gpio: [GpioSnapshot; 8],
    pub usart: [UsartSnapshot; 4],
    pub flash: Vec<u8>,
    pub sram1: Vec<u8>,
    pub sram2: Vec<u8>,
    pub pwr: [u32; 24],
    pub syscfg: [u32; 10],
    pub exti: [u32; 14],
    pub flash_acr: u32,
}

impl Stm32l476Snapshot {
    pub(crate) fn capture(sys: &Stm32l476System) -> Self {
        let cpu = sys.cpu();
        let scs = sys.scs();
        let read = |offset: u32| scs.read(0xe000_e000 + offset).unwrap();
        let nvic = scs.nvic.snapshot();
        let flags = scs.snapshot_flags();
        let timer = scs.systick_at(sys.current_tick().0);
        let csr = timer.peek(systick::SYST_CSR);
        let clocks = sys.bus().rcc();
        Self {
            sleep: sys.sleep_kind(),
            event_register: sys.event_register(),
            tick: sys.current_tick(),
            executed_instructions: sys.executed_instructions(),
            halt_reason: sys.halt_reason().map(str::to_owned),
            lockup: sys
                .halt_reason()
                .is_some_and(|reason| reason.starts_with("lockup:")),
            fault_policy: sys.fault_policy(),
            cpu: CpuSnapshot {
                r: std::array::from_fn(|i| cpu.r[i]),
                sp: if cpu.mode() == ExecMode::Handler || cpu.control() & 2 == 0 {
                    cpu.sp_main()
                } else {
                    cpu.sp_process()
                },
                lr: cpu.lr(),
                pc: cpu.pc(),
                msp: cpu.sp_main(),
                psp: cpu.sp_process(),
                xpsr: cpu.xpsr(),
                primask: cpu.primask,
                basepri: cpu.basepri,
                faultmask: cpu.faultmask,
                control: cpu.control(),
                mode: cpu.mode(),
            },
            scs: ScsSnapshot {
                actlr: read(0x008),
                vtor: read(0xd08),
                aircr_prigroup: read(0xd0c) & 0x700,
                scr: read(0xd10),
                ccr: read(0xd14),
                shpr: [read(0xd18), read(0xd1c), read(0xd20)],
                shcsr: read(0xd24),
                icsr: read(0xd04),
                nvic_enabled: nvic.enabled,
                nvic_pending: nvic.pending,
                nvic_active: nvic.active,
                nvic_line: nvic.line,
                nvic_priority: nvic.priority.to_vec(),
                system_pending: [flags.pendsv, flags.pendst, flags.nmi_pending],
                nmi_active: flags.nmi_active,
                hardfault_active: flags.hardfault_active,
                reset_request: flags.reset_request,
                unsupported_request: flags.unsupported_request,
                cfsr: read(0xd28),
                hfsr: read(0xd2c),
                dfsr: read(0xd30),
                mmfar: read(0xd34),
                bfar: read(0xd38),
                afsr: read(0xd3c),
                systick_csr: csr,
                systick_rvr: timer.peek(systick::SYST_RVR),
                systick_cvr: timer.peek(systick::SYST_CVR),
                systick_countflag: csr & systick::csr::COUNTFLAG != 0,
            },
            rcc: RccSnapshot {
                sysclk_hz: clocks.sysclk_hz(),
                hclk_hz: clocks.hclk_hz(),
                pclk1_hz: clocks.pclk1_hz(),
                pclk2_hz: clocks.pclk2_hz(),
            },
            gpio: std::array::from_fn(|index| {
                let port = PortId::ALL[index];
                let g = sys.bus().gpio(port);
                GpioSnapshot {
                    port,
                    moder: g.config(gpio_reg::MODER),
                    ascr: sys.bus().ascr[index] as u32,
                    odr: g.config(gpio_reg::ODR),
                    idr: g.pad_levels(),
                }
            }),
            usart: std::array::from_fn(|index| {
                let id = UsartId::ALL[index];
                let u = sys.bus().usart(id);
                let [cr1, cr2, cr3, brr, sr] =
                    [CR1, CR2, CR3, BRR, ISR].map(|off| u.peek(off).unwrap_or(0));
                UsartSnapshot {
                    id,
                    sr,
                    cr1,
                    cr2,
                    cr3,
                    brr,
                }
            }),
            flash: sys.bus().flash.clone(),
            sram1: sys.bus().sram[..crate::memory_map::SRAM1_SIZE as usize].to_vec(),
            sram2: sys.bus().sram[crate::memory_map::SRAM1_SIZE as usize..].to_vec(),
            syscfg: sys.bus().syscfg.0,
            pwr: std::array::from_fn(|i| sys.bus().pwr.read(i as u32 * 4)),
            exti: std::array::from_fn(|i| sys.bus().exti().read(i as u32 * 4)),
            flash_acr: sys.bus().acr,
        }
    }
}
