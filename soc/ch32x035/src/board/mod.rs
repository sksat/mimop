//! Board profile for the Seeed Studio XIAO CH32X035, schematic V1.00.
mod components;
use mimop::{
    bus_component::{BusComponentInfo, BusComponentSpec},
    components::{
        bus_wiring::PinWiring,
        ws2812::{PixelConfig, Strips},
    },
};
mod console;
mod inputs;
mod registers;
use crate::{PortId::*, System};
use console::Console;
use mimop::{
    assert_dsl::MemWidth,
    board::{Board as BoardTrait, *},
    state::*,
    time::Tick,
};
use serde::{Deserialize, Serialize};

const HZ: u64 = 48_000_000;

pub trait Wiring: Sized {
    const USB: bool = false;
    const ID: &'static str;
    const LED_PIN: u8;
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const BUTTONS: [u8; 2] = [28, 49];
    const PIXEL: Option<PixelConfig> = None;
    const SCHEMA_VERSION: u32 = 5;
    fn connect(_board: &mut Board<Self>) {}
}

/// One G8U6 with its fixed wiring and UART adapter.
pub struct Board<W> {
    wiring: std::marker::PhantomData<W>,
    soc: System,
    io: Io,
    fingerprint: Option<[u8; 32]>,
}

#[derive(Default, Serialize, Deserialize)]
struct Io {
    wired: Vec<(BusComponentSpec, u8)>,
    console: Console,
    strips: Strips,
    drive: u64,
    levels: u64,
    r: bool,
    b: bool,
    halt: Option<String>,
    limits: OpLimitPolicy,
}

impl<W: Wiring> Default for Board<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: Wiring> Board<W> {
    /// Construct a board with both switches released.
    pub fn new() -> Self {
        let mut board = Self {
            wiring: std::marker::PhantomData,
            soc: System::g8u6(),
            io: Io::default(),
            fingerprint: None,
        };
        board.soc.bus.usb.wired = W::USB;
        board.io.strips.set_board(W::PIXEL, HZ);
        board.apply_inputs().unwrap();
        W::connect(&mut board);
        board
    }

    /// SHA-256 of the loaded file.
    pub fn soc_mut(&mut self) -> &mut System {
        &mut self.soc
    }
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.fingerprint
    }

    /// Set image provenance for a host-managed load.
    pub fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        self.fingerprint = value
    }

    fn advance(&mut self, end: Option<u64>) -> Result<(), String> {
        loop {
            self.receive()?;
            let result = if let Some(t) = end {
                if t <= self.soc.now {
                    return Ok(());
                }
                let next = self.io.console.rx.front().map_or(t, |e| e.0.min(t));
                self.soc.run_until(next)
            } else {
                self.soc.step_one()
            };
            self.observe_tx()?;
            result?;
            if end.is_none() {
                return self.receive();
            }
        }
    }
}

impl<W: Wiring> mimop::board::BoardDebug for Board<W> {
    fn cpu_registers(&self) -> Box<dyn Registers> {
        Box::new(registers::Rv32(self.soc.hart.x, self.soc.hart.pc))
    }
    fn read_memory(&self, addr: u64, width: MemWidth) -> Option<u64> {
        self.soc
            .peek(addr.try_into().ok()?, width.byte_count() as usize)
    }
}
impl<W: Wiring> BoardTrait for Board<W> {
    fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        Self::set_firmware_fingerprint(self, value)
    }
    fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        Self::firmware_fingerprint(self)
    }
    fn board_name(&self) -> &'static str {
        W::ID
    }

    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        if data.starts_with(b"UF2\n") {
            return Err("CH32X035 UF2 boot is unavailable. Load a RISC-V ELF linked at 0, 0x4000 or 0x08000000".into());
        }
        let (mut soc, result) = System::load_package(data, true)?;
        soc.set_mmio_policy(self.soc.mmio_policy());
        soc.bus
            .usb
            .device
            .inherit_peer(&mut self.soc.bus.usb.device);
        soc.bus.usb.inherit(&mut self.soc.bus.usb);
        soc.bus.analog = self.soc.bus.analog;
        soc.bus.buses.spi = std::mem::take(self.soc.spi1());
        soc.bus.buses.i2c.port = std::mem::take(self.soc.i2c1());
        self.io.strips.rebase(self.soc.now);
        self.soc = soc;
        self.io.console = Console::default();
        self.io.halt = None;
        self.fingerprint = Some(firmware_fingerprint(data));
        W::connect(self);
        self.apply_inputs()?;
        Ok(result)
    }

    fn step_one(&mut self) -> bool {
        if !self.is_halted() {
            self.io.halt = self.advance(None).err()
        }
        !self.is_halted()
    }

    fn run_until(&mut self, limit: Tick) {
        if !self.is_halted() {
            self.io.halt = self.advance(Some(limit.0)).err()
        }
    }

    fn is_halted(&self) -> bool {
        self.io.halt.is_some()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.io.halt.as_deref()
    }

    fn current_tick(&self) -> Tick {
        Tick(self.soc.now)
    }

    fn sys_clk_hz(&self) -> u64 {
        HZ
    }

    fn debug_summary(&self) -> String {
        format!(
            "CH32X035 PC={:#010x} tick={}",
            self.soc.hart.pc, self.soc.now
        )
    }

    fn set_mmio_policy(&mut self, p: MmioPolicy) -> Result<(), String> {
        self.soc.set_mmio_policy(p);
        Ok(())
    }

    fn mmio_policy(&self) -> Option<MmioPolicy> {
        Some(self.soc.mmio_policy())
    }

    fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.lenient_mmio_warnings_from(0)
    }
    fn lenient_mmio_warning_count(&self) -> usize {
        self.soc.warnings().len()
    }
    fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.soc
            .warnings()
            .iter()
            .skip(start)
            .map(ToString::to_string)
            .collect()
    }

    fn set_op_limit_policy(&mut self, p: OpLimitPolicy) -> Result<(), String> {
        self.io.limits = p;
        Ok(())
    }

    fn op_limit_policy(&self) -> Option<OpLimitPolicy> {
        Some(self.io.limits)
    }
}

impl<W: Wiring> SaveState for Board<W> {
    fn save_state_with(&self, codec: StateCodec) -> Result<Vec<u8>, StateError> {
        encode_state_with(
            StateMeta {
                id: W::ID,
                variant: &[],
                schema_version: W::SCHEMA_VERSION,
                firmware_fingerprint: self.fingerprint,
            },
            &(self.soc.save_state()?, &self.io),
            codec,
        )
    }

    fn restore_state(&mut self, bytes: &[u8]) -> Result<(), StateError> {
        let (h, (data, io)): (_, (Vec<u8>, Io)) = decode_state(bytes, W::ID, W::SCHEMA_VERSION)?;
        let soc = System::from_state(&data)?;
        if !h.variant.is_empty()
            || !soc.is_g8u6()
            || soc.bus.usb.wired != W::USB
            || io.levels & !io.drive != 0
            || io.drive & !inputs::MASK != 0
            || !io.console.valid(soc.now)
            || !io.strips.same_board(&self.io.strips)
        {
            return Err(StateError::InvalidState(W::ID.into()));
        }
        io.strips.validate(HZ, 52)?;
        let candidate = Self {
            wiring: std::marker::PhantomData,
            soc,
            io,
            fingerprint: h.firmware_fingerprint,
        };
        candidate
            .validate_wired()
            .map_err(|_| StateError::InvalidState("XIAO component wiring".into()))?;
        *self = candidate;
        Ok(())
    }
}
