//! Side-effect-free STM32F4 point-in-time state capture.
use crate::{
    chip::F4Chip,
    f411::Stm32f411,
    gpio::{PortId, reg as gpio_reg},
    system::Stm32f4System,
    usart::UsartId,
};
use mimop::board::FaultPolicy;
use mimop::time::Tick;
use mimop_cortex_m::v6m::systick;
use mimop_cortex_m::v7m::state::ExecMode;

pub type Stm32f411Snapshot = Stm32f4Snapshot<Stm32f411>;
pub type ScsSnapshot = F4ScsSnapshot<crate::f411::nvic::Stm32f411Irqs>;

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
    pub fpscr: u32,
    pub s: [u32; 32],
    pub mode: ExecMode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct F4ScsSnapshot<G: mimop_cortex_m::v7m::nvic::NvicGeometry> {
    pub vtor: u32,
    pub aircr_prigroup: u32,
    pub scr: u32,
    pub ccr: u32,
    pub shpr: [u32; 3],
    pub shcsr: u32,
    pub icsr: u32,
    pub nvic_enabled: G::Words,
    pub nvic_pending: G::Words,
    pub nvic_active: G::Words,
    pub nvic_line: G::Words,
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
    pub cpacr: u32,
    pub fpccr: u32,
    pub fpcar: u32,
    pub fpdscr: u32,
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
    pub otyper: u32,
    pub pupdr: u32,
    pub odr: u32,
    pub idr: u16,
    pub afrl: u32,
    pub afrh: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsartSnapshot {
    pub id: UsartId,
    pub sr: u32,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub brr: u32,
    pub tx_in_flight: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stm32f4Snapshot<C: F4Chip> {
    pub sleep: Option<crate::sleep::SleepKind>,
    pub event_register: bool,
    pub tick: Tick,
    pub executed_instructions: u64,
    pub halt_reason: Option<String>,
    pub lockup: bool,
    pub fault_policy: FaultPolicy,
    pub cpu: CpuSnapshot,
    pub scs: F4ScsSnapshot<C::Irqs>,
    pub rcc: RccSnapshot,
    pub gpio: [GpioSnapshot; 6],
    pub usart: Vec<UsartSnapshot>,
    pub syscfg: [u32; 7],
    pub exti: [u32; 6],
    pub pwr: crate::pwr::F4Pwr<C>,
    pub flash_acr: u32,
    pub tim: [crate::tim::Tim; 8],
    pub dma: [crate::dma::Dma; 2],
    pub adc: crate::adc::Adc,
}

impl<C: F4Chip> Stm32f4Snapshot<C> {
    pub(crate) fn capture(sys: &Stm32f4System<C>) -> Self {
        let cpu = sys.cpu();
        let scs = sys.scs();
        let read = |offset: u32| scs.read(0xe000_e000 + offset).unwrap();
        let nvic = scs.nvic.snapshot();
        let flags = scs.snapshot_flags();
        let timer = scs.systick_at(sys.current_tick().0);
        let csr = timer.peek(systick::SYST_CSR);
        let clocks = sys.bus().rcc().clocks();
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
                fpscr: cpu.fpscr,
                s: cpu.s,
                mode: cpu.mode(),
            },
            scs: F4ScsSnapshot {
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
                nvic_priority: nvic.priority.as_ref().to_vec(),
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
                cpacr: read(0xd88),
                fpccr: read(0xf34),
                fpcar: read(0xf38),
                fpdscr: read(0xf3c),
                systick_csr: csr,
                systick_rvr: timer.peek(systick::SYST_RVR),
                systick_cvr: timer.peek(systick::SYST_CVR),
                systick_countflag: csr & systick::csr::COUNTFLAG != 0,
            },
            rcc: RccSnapshot {
                sysclk_hz: clocks.sysclk_hz,
                hclk_hz: clocks.hclk_hz,
                pclk1_hz: clocks.pclk1_hz,
                pclk2_hz: clocks.pclk2_hz,
            },
            gpio: std::array::from_fn(|index| {
                let port = PortId::ALL[index];
                let g = sys.bus().gpio(port);
                GpioSnapshot {
                    port,
                    moder: g.config(gpio_reg::MODER),
                    otyper: g.config(gpio_reg::OTYPER),
                    pupdr: g.config(gpio_reg::PUPDR),
                    odr: g.config(gpio_reg::ODR),
                    idr: g.pad_levels(),
                    afrl: g.config(gpio_reg::AFRL),
                    afrh: g.config(gpio_reg::AFRH),
                }
            }),
            usart: UsartId::ALL[..C::USART_IRQS.len()]
                .iter()
                .map(|&id| {
                    let (sr, cr1, cr2, cr3, brr, tx_in_flight) =
                        sys.bus().usart(id).snapshot_registers();
                    UsartSnapshot {
                        id,
                        sr,
                        cr1,
                        cr2,
                        cr3,
                        brr,
                        tx_in_flight,
                    }
                })
                .collect(),
            syscfg: [0, 4, 8, 12, 16, 20, 32].map(|offset| sys.bus().syscfg().read(offset)),
            exti: [0, 4, 8, 12, 16, 20].map(|offset| sys.bus().exti().read(offset)),
            pwr: sys.bus().pwr().clone(),
            flash_acr: sys
                .bus()
                .flash_interface()
                .read(crate::flash_interface::reg::ACR),
            tim: std::array::from_fn(|index| {
                sys.bus()
                    .tim_at(crate::tim::TimId::ALL[index], sys.current_tick())
            }),
            dma: std::array::from_fn(|index| sys.bus().dma(index).clone()),
            adc: sys.bus().adc().clone(),
        }
    }
}
