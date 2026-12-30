//! Side-effect-free STM32H743 point-in-time state capture.
use crate::{
    gpio::{PortId, reg as gpio_reg},
    system::Stm32h743System,
    usart::UsartId,
};
use mimop_core::board::FaultPolicy;
use mimop_core::time::Tick;
use mimop_cortex_m::v6m::systick;
use mimop_cortex_m::v7m::state::ExecMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSnapshot {
    pub s: [u32; 32],
    pub fpscr: u32,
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
    pub nvic_enabled: [u32; 5],
    pub nvic_pending: [u32; 5],
    pub nvic_active: [u32; 5],
    pub nvic_line: [u32; 5],
    pub nvic_priority: Vec<u8>,
    pub system_pending: [bool; 3],
    pub nmi_active: bool,
    pub hardfault_active: bool,
    pub reset_request: bool,
    pub unsupported_request: Option<&'static str>,
    pub cfsr: u32,
    pub hfsr: u32,
    pub dfsr: u32,
    pub mpu: mimop_cortex_m::v7m::pmsav7::Pmsa<16>,
    pub mmfar: u32,
    pub bfar: u32,
    pub afsr: u32,
    pub systick_csr: u32,
    pub systick_rvr: u32,
    pub systick_cvr: u32,
    pub systick_countflag: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioSnapshot {
    pub port: PortId,
    pub moder: u32,
    pub pupdr: u32,
    pub odr: u32,
    pub idr: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsartSnapshot {
    pub id: UsartId,
    pub isr: u32,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub brr: u32,
    pub next_event: Option<Tick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EthSnapshot {
    pub maccr: u32,
    pub macpfr: u32,
    pub macmdioar: u32,
    pub macmdiodr: u32,
    pub dmamr: u32,
    pub dmacsr: u32,
    pub dmacier: u32,
    pub dmactxcr: u32,
    pub dmacrxcr: u32,
    pub mtlrxqdr: u32,
    pub next_event: Option<Tick>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stm32h743Snapshot {
    pub part: crate::Part,
    pub eth: EthSnapshot,
    pub sleep: Option<crate::sleep::SleepKind>,
    pub event_register: bool,
    pub tick: Tick,
    pub executed_instructions: u64,
    pub halt_reason: Option<String>,
    pub lockup: bool,
    pub fault_policy: FaultPolicy,
    pub cpu: CpuSnapshot,
    pub scs: ScsSnapshot,
    pub rcc: crate::rcc::Clocks,
    pub exticr: [u32; 4],
    pub exti: crate::exti::Exti,
    pub dma: [mimop_stm32_common::ip::dma::Dma; 2],
    /// Channel words from CxISR through CxMDR, including the reserved slot.
    pub mdma: [[u32; 14]; 16],
    pub bdma: mimop_stm32_common::ip::dma_channel::ChannelDma<8, 8>,
    pub dmamux2: mimop_stm32_common::ip::dmamux::Dmamux<8, 8>,
    pub dmamux1: mimop_stm32_common::ip::dmamux::Dmamux<16, 8>,
    pub fmc: crate::bus::fmc::Fmc,
    pub rng: crate::bus::rng::Rng,
    pub tim: [crate::tim::Tim; 14],
    pub gpio: [GpioSnapshot; 11],
    pub usart: [UsartSnapshot; 9],
    pub pwr: [u32; 9],
    pub power: crate::sleep::PowerState,
    /// Writable GPV registers in ascending address order.
    pub axi: [u8; 37],
    pub syscfg_pmcr: u32,
    pub syscfg_pwrcr: u32,
    pub flash_acr: u32,
}

impl Stm32h743Snapshot {
    pub(crate) fn capture(sys: &Stm32h743System) -> Self {
        let cpu = sys.cpu();
        let scs = sys.scs();
        let read = |offset: u32| scs.read(0xe000_e000 + offset).unwrap();
        let nvic = scs.nvic.snapshot();
        let flags = scs.snapshot_flags();
        let timer = scs.systick_at(sys.current_tick().0);
        let csr = timer.peek(systick::SYST_CSR);
        let clocks = sys.bus().rcc().clocks();
        Self {
            part: sys.bus().part(),
            exticr: sys.bus().exticr,
            exti: sys.bus().exti.clone(),
            dma: sys.bus().dma.clone(),
            eth: sys.bus().eth_snapshot(),
            mdma: sys.bus().mdma.registers(),
            bdma: sys.bus().bdma.clone(),
            dmamux2: sys.bus().mux2.clone(),
            dmamux1: sys.bus().mux.clone(),
            fmc: sys.bus().fmc.clone(),
            rng: sys.bus().rng.clone(),
            tim: sys.bus().tim.clone().map(|mut t| {
                t.sync(sys.current_tick());
                t
            }),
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
                s: cpu.s,
                fpscr: cpu.fpscr,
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
                mpu: scs.mpu().expect("H743 MPU").clone(),
                mmfar: read(0xd34),
                bfar: read(0xd38),
                afsr: read(0xd3c),
                systick_csr: csr,
                systick_rvr: timer.peek(systick::SYST_RVR),
                systick_cvr: timer.peek(systick::SYST_CVR),
                systick_countflag: csr & systick::csr::COUNTFLAG != 0,
            },
            rcc: clocks,
            gpio: std::array::from_fn(|index| {
                let port = PortId::ALL[index];
                let g = sys.bus().gpio(port);
                GpioSnapshot {
                    port,
                    moder: g.config(gpio_reg::MODER),
                    pupdr: g.config(gpio_reg::PUPDR),
                    odr: g.config(gpio_reg::ODR),
                    idr: g.pad_levels(),
                }
            }),
            usart: std::array::from_fn(|index| {
                let id = UsartId::ALL[index];
                let u = sys.bus().usart(id);
                let read = |o| u.peek(o).unwrap();
                use crate::usart::reg::*;
                UsartSnapshot {
                    id,
                    isr: read(ISR),
                    cr1: read(CR1),
                    cr2: read(CR2),
                    cr3: read(CR3),
                    brr: read(BRR),
                    next_event: u.next_event(),
                }
            }),
            power: sys.bus().power,
            pwr: [0, 4, 8, 12, 16, 24, 32, 36, 40].map(|o| sys.bus().pwr().read(o).unwrap()),
            axi: sys.bus().axi.0,
            syscfg_pmcr: sys.bus().pmcr,
            syscfg_pwrcr: sys.bus().pwr().oden.into(),
            flash_acr: sys.bus().flash_interface().read(0).unwrap(),
        }
    }
}
