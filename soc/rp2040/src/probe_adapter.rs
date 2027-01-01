//! probe-rs DebugProbe adapter for RP2040 emulator.
//!
//! Implements a virtual ARM DAP over the emulator so probe-rs can talk to the
//! emulated system through a normal `DebugProbe`.

#![cfg(feature = "probe-rs")]

use std::fmt;
use std::sync::Arc;

use mimop::arm::core_debug::{self, DcrsrAction};
use mimop::debug::DebugTarget;
use probe_rs::architecture::arm::ap::memory_ap::amba_ahb3::CSW;
use probe_rs::architecture::arm::ap::{AddressIncrement, BASE, CFG, DRW, DataSize, IDR, TAR};
use probe_rs::architecture::arm::dp::{Ctrl, DPIDR, DpRegisterAddress, SelectV1};
use probe_rs::architecture::arm::memory::ArmMemoryInterface;
use probe_rs::architecture::arm::sequences::ArmDebugSequence;
use probe_rs::architecture::arm::{
    ArmCommunicationInterface, ArmDebugInterface, ArmError, DapProbe, RawDapAccess,
    RegisterAddress,
};
use probe_rs::probe::{DebugProbe, DebugProbeError, Probe, WireProtocol};
use probe_rs::CoreStatus;

use crate::system::Rp2040System;

const DP_DPIDR: u32 = 0x2BA0_1477;
const MEM_AP_IDR: u32 = 0x0477_0001;
const MEM_AP_BASE: u32 = 1;
const MEM_AP_CFG: u32 = 0;
const DEFAULT_CSW: u32 = 0x2300_0052;

#[derive(Debug, Clone, Copy)]
struct DapState {
    select: u32,
    ctrl: u32,
    csw: u32,
    tar: u32,
    drw: u32,
}

impl Default for DapState {
    fn default() -> Self {
        Self {
            select: 0,
            ctrl: 0xF000_0000,
            csw: DEFAULT_CSW,
            tar: 0,
            drw: 0,
        }
    }
}

pub struct EmulatorProbe {
    sys: Rp2040System,
    protocol: WireProtocol,
    speed: u32,
    dap: DapState,
}

pub type EmulatorArmInterface = ArmCommunicationInterface;

pub struct EmulatorMemory<'probe> {
    probe: &'probe mut EmulatorProbe,
}

impl fmt::Debug for EmulatorProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmulatorProbe")
            .field("protocol", &self.protocol)
            .field("speed", &self.speed)
            .finish_non_exhaustive()
    }
}

impl EmulatorProbe {
    pub fn new(sys: Rp2040System) -> Self {
        Self {
            sys,
            protocol: WireProtocol::Swd,
            speed: 1_000,
            dap: DapState::default(),
        }
    }

    pub fn into_probe(self) -> Probe {
        Probe::from_specific_probe(Box::new(self))
    }

    pub fn memory(&mut self) -> EmulatorMemory<'_> {
        EmulatorMemory { probe: self }
    }

    fn current_ap(&self) -> u8 {
        ((self.dap.select >> 24) & 0xff) as u8
    }

    fn selected_ap_bank(&self) -> u8 {
        ((self.dap.select >> 4) & 0xf) as u8
    }

    fn mem_ap_addr(&self, address: RegisterAddress) -> Result<u64, ArmError> {
        if self.current_ap() != 0 {
            return Err(ArmError::Other("AP does not exist".to_string()));
        }
        match address {
            RegisterAddress::ApRegister(lsb) => {
                Ok(u64::from((self.selected_ap_bank() << 4) | (lsb & 0x0c)))
            }
            RegisterAddress::DpRegister(_) => unreachable!(),
        }
    }

    fn read_dp_register(&self, address: DpRegisterAddress) -> u32 {
        match (address.bank.unwrap_or(0), address.address) {
            (0, a) if a == DPIDR::ADDRESS.address => DP_DPIDR,
            (0, a) if a == Ctrl::ADDRESS.address => self.dap.ctrl | 0xF000_0000,
            (_, a) if a == SelectV1::ADDRESS.address => self.dap.select,
            (_, 0x0c) => self.dap.drw,
            _ => 0,
        }
    }

    fn write_dp_register(&mut self, address: DpRegisterAddress, value: u32) {
        match (address.bank.unwrap_or(0), address.address) {
            (0, a) if a == Ctrl::ADDRESS.address => {
                self.dap.ctrl = value | 0xF000_0000;
            }
            (_, a) if a == SelectV1::ADDRESS.address => {
                self.dap.select = value;
            }
            _ => {}
        }
    }

    fn data_size(&self) -> Result<DataSize, ArmError> {
        DataSize::try_from((self.dap.csw & 0x7) as u8).map_err(|_| {
            ArmError::RegisterParse(probe_rs::architecture::arm::RegisterParseError::new(
                "CSW",
                self.dap.csw,
            ))
        })
    }

    fn address_increment(&self) -> AddressIncrement {
        AddressIncrement::from_u8(((self.dap.csw >> 4) & 0x3) as u8)
            .unwrap_or(AddressIncrement::Single)
    }

    fn read_mem_ap_register(&mut self, addr: u64) -> Result<u32, ArmError> {
        match addr {
            a if a == IDR::ADDRESS => Ok(MEM_AP_IDR),
            a if a == CFG::ADDRESS => Ok(MEM_AP_CFG),
            a if a == BASE::ADDRESS => Ok(MEM_AP_BASE),
            a if a == CSW::ADDRESS => Ok(self.dap.csw),
            a if a == TAR::ADDRESS => Ok(self.dap.tar),
            a if a == DRW::ADDRESS => {
                let value = self.read_drw()?;
                self.dap.drw = value;
                Ok(value)
            }
            _ => Ok(0),
        }
    }

    fn write_mem_ap_register(&mut self, addr: u64, value: u32) -> Result<(), ArmError> {
        match addr {
            a if a == CSW::ADDRESS => self.dap.csw = value,
            a if a == TAR::ADDRESS => self.dap.tar = value,
            a if a == DRW::ADDRESS => {
                self.dap.drw = value;
                self.write_drw(value)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn read_drw(&mut self) -> Result<u32, ArmError> {
        let addr = self.dap.tar;
        let bit_offset = (addr % 4) * 8;
        let value = match self.data_size()? {
            DataSize::U32 => self.read_word(addr),
            DataSize::U16 => {
                let mut buf = [0u8; 2];
                self.sys.read_memory(addr, &mut buf);
                u32::from(u16::from_le_bytes(buf)) << bit_offset
            }
            DataSize::U8 => {
                let mut buf = [0u8; 1];
                self.sys.read_memory(addr, &mut buf);
                u32::from(buf[0]) << bit_offset
            }
            _ => return Err(ArmError::UnsupportedTransferWidth(64)),
        };
        self.bump_tar()?;
        Ok(value)
    }

    fn write_drw(&mut self, value: u32) -> Result<(), ArmError> {
        let addr = self.dap.tar;
        match self.data_size()? {
            DataSize::U32 => self.write_word(addr, value),
            DataSize::U16 => {
                let shifted = value >> ((addr % 4) * 8);
                self.sys.write_memory(addr, &(shifted as u16).to_le_bytes());
            }
            DataSize::U8 => {
                let shifted = value >> ((addr % 4) * 8);
                self.sys.write_memory(addr, &[(shifted & 0xff) as u8]);
            }
            _ => return Err(ArmError::UnsupportedTransferWidth(64)),
        }
        self.bump_tar()?;
        Ok(())
    }

    fn bump_tar(&mut self) -> Result<(), ArmError> {
        if self.address_increment() == AddressIncrement::Single {
            self.dap.tar = self
                .dap
                .tar
                .checked_add(self.data_size()?.to_byte_count() as u32)
                .ok_or(ArmError::OutOfBounds)?;
        }
        Ok(())
    }

    fn read_word(&mut self, addr: u32) -> u32 {
        match addr {
            core_debug::DHCSR_ADDR => {
                let halted = DebugTarget::is_halted(&self.sys, 0);
                let sleeping = self.sys.is_sleeping(0);
                self.sys.core_debug[0].read_dhcsr(halted, sleeping)
            }
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].read_dcrdr(),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].read_demcr(),
            core_debug::FP_CTRL_ADDR => self.sys.fpb.read_ctrl(),
            addr if (core_debug::FP_COMP_BASE..core_debug::FP_COMP_BASE + 16).contains(&addr) => {
                let idx = ((addr - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.read_comp(idx).unwrap_or(0)
            }
            _ => {
                let mut buf = [0u8; 4];
                self.sys.read_memory(addr, &mut buf);
                u32::from_le_bytes(buf)
            }
        }
    }

    fn write_word(&mut self, addr: u32, value: u32) {
        match addr {
            core_debug::DHCSR_ADDR => {
                let (halt_changed, step_requested) = self.sys.core_debug[0].write_dhcsr(value);
                if halt_changed {
                    if value & core_debug::dhcsr::C_HALT != 0 {
                        self.sys.halt(0);
                    } else {
                        self.sys.resume(0);
                    }
                }
                if step_requested {
                    self.sys.single_step(0);
                    self.sys.halt(0);
                }
            }
            core_debug::DCRSR_ADDR => match self.sys.core_debug[0].write_dcrsr(value) {
                DcrsrAction::ReadReg { reg } => {
                    if let Some(val) = self.sys.read_register(0, reg) {
                        self.sys.core_debug[0].set_dcrdr(val);
                    }
                }
                DcrsrAction::WriteReg { reg, value } => {
                    self.sys.write_register(0, reg, value);
                }
            },
            core_debug::DCRDR_ADDR => self.sys.core_debug[0].write_dcrdr(value),
            core_debug::DEMCR_ADDR => self.sys.core_debug[0].write_demcr(value),
            core_debug::FP_CTRL_ADDR => self.sys.fpb.write_ctrl(value),
            addr if (core_debug::FP_COMP_BASE..core_debug::FP_COMP_BASE + 16).contains(&addr) => {
                let idx = ((addr - core_debug::FP_COMP_BASE) / 4) as usize;
                self.sys.fpb.write_comp(idx, value);
            }
            _ => {
                if self.sys.write_memory(addr, &value.to_le_bytes()) != 4 {
                    eprintln!("warning: unsupported probe write at {addr:#x}");
                }
            }
        }
    }
}

impl DebugProbe for EmulatorProbe {
    fn get_name(&self) -> &str {
        "mimop emulator probe"
    }

    fn speed_khz(&self) -> u32 {
        self.speed
    }

    fn set_speed(&mut self, speed_khz: u32) -> Result<u32, DebugProbeError> {
        self.speed = speed_khz;
        Ok(speed_khz)
    }

    fn attach(&mut self) -> Result<(), DebugProbeError> {
        Ok(())
    }

    fn detach(&mut self) -> Result<(), probe_rs::Error> {
        Ok(())
    }

    fn target_reset(&mut self) -> Result<(), DebugProbeError> {
        self.sys.reset();
        self.dap = DapState::default();
        Ok(())
    }

    fn target_reset_assert(&mut self) -> Result<(), DebugProbeError> {
        Ok(())
    }

    fn target_reset_deassert(&mut self) -> Result<(), DebugProbeError> {
        Ok(())
    }

    fn select_protocol(&mut self, protocol: WireProtocol) -> Result<(), DebugProbeError> {
        self.protocol = protocol;
        Ok(())
    }

    fn active_protocol(&self) -> Option<WireProtocol> {
        Some(self.protocol)
    }

    fn has_arm_interface(&self) -> bool {
        true
    }

    fn into_probe(self: Box<Self>) -> Box<dyn DebugProbe> {
        self
    }

    fn try_get_arm_debug_interface<'probe>(
        self: Box<Self>,
        sequence: Arc<dyn ArmDebugSequence>,
    ) -> Result<Box<dyn ArmDebugInterface + 'probe>, (Box<dyn DebugProbe>, ArmError)> {
        Ok(ArmCommunicationInterface::create(self, sequence, false))
    }
}

impl DapProbe for EmulatorProbe {}

impl RawDapAccess for EmulatorProbe {
    fn raw_read_register(&mut self, address: RegisterAddress) -> Result<u32, ArmError> {
        match address {
            RegisterAddress::DpRegister(dp) => Ok(self.read_dp_register(dp)),
            RegisterAddress::ApRegister(_) => self.read_mem_ap_register(self.mem_ap_addr(address)?),
        }
    }

    fn raw_write_register(&mut self, address: RegisterAddress, value: u32) -> Result<(), ArmError> {
        match address {
            RegisterAddress::DpRegister(dp) => {
                self.write_dp_register(dp, value);
                Ok(())
            }
            RegisterAddress::ApRegister(_) => {
                self.write_mem_ap_register(self.mem_ap_addr(address)?, value)
            }
        }
    }

    fn jtag_sequence(&mut self, _cycles: u8, _tms: bool, _tdi: u64) -> Result<(), DebugProbeError> {
        Ok(())
    }

    fn swj_sequence(&mut self, _bit_len: u8, _bits: u64) -> Result<(), DebugProbeError> {
        Ok(())
    }

    fn swj_pins(
        &mut self,
        _pin_out: u32,
        _pin_select: u32,
        _pin_wait: u32,
    ) -> Result<u32, DebugProbeError> {
        Ok(0)
    }

    fn into_probe(self: Box<Self>) -> Box<dyn DebugProbe> {
        self
    }

    fn core_status_notification(&mut self, _state: CoreStatus) -> Result<(), DebugProbeError> {
        Ok(())
    }
}

impl EmulatorMemory<'_> {
    fn probe(&mut self) -> &mut EmulatorProbe {
        self.probe
    }
}

impl probe_rs::MemoryInterface<ArmError> for EmulatorMemory<'_> {
    fn supports_native_64bit_access(&mut self) -> bool {
        false
    }

    fn read_64(&mut self, _address: u64, _data: &mut [u64]) -> Result<(), ArmError> {
        Err(ArmError::UnsupportedTransferWidth(64))
    }

    fn read_32(&mut self, address: u64, data: &mut [u32]) -> Result<(), ArmError> {
        for (index, word) in data.iter_mut().enumerate() {
            *word = self.probe().read_word(address as u32 + (index as u32 * 4));
        }
        Ok(())
    }

    fn read_16(&mut self, address: u64, data: &mut [u16]) -> Result<(), ArmError> {
        for (index, halfword) in data.iter_mut().enumerate() {
            let mut buf = [0u8; 2];
            self.probe()
                .sys
                .read_memory(address as u32 + (index as u32 * 2), &mut buf);
            *halfword = u16::from_le_bytes(buf);
        }
        Ok(())
    }

    fn read_8(&mut self, address: u64, data: &mut [u8]) -> Result<(), ArmError> {
        let count = self.probe().sys.read_memory(address as u32, data);
        if count < data.len() {
            data[count..].fill(0);
        }
        Ok(())
    }

    fn write_64(&mut self, _address: u64, _data: &[u64]) -> Result<(), ArmError> {
        Err(ArmError::UnsupportedTransferWidth(64))
    }

    fn write_32(&mut self, address: u64, data: &[u32]) -> Result<(), ArmError> {
        for (index, word) in data.iter().enumerate() {
            self.probe()
                .write_word(address as u32 + (index as u32 * 4), *word);
        }
        Ok(())
    }

    fn write_16(&mut self, address: u64, data: &[u16]) -> Result<(), ArmError> {
        for (index, halfword) in data.iter().enumerate() {
            self.probe()
                .sys
                .write_memory(address as u32 + (index as u32 * 2), &halfword.to_le_bytes());
        }
        Ok(())
    }

    fn write_8(&mut self, address: u64, data: &[u8]) -> Result<(), ArmError> {
        for (offset, byte) in data.iter().enumerate() {
            self.probe().sys.write_memory(address as u32 + offset as u32, std::slice::from_ref(byte));
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ArmError> {
        Ok(())
    }
}

impl ArmMemoryInterface for EmulatorMemory<'_> {
    fn fully_qualified_address(&self) -> probe_rs::architecture::arm::FullyQualifiedApAddress {
        probe_rs::architecture::arm::FullyQualifiedApAddress::v1_with_default_dp(0)
    }

    fn base_address(&mut self) -> Result<u64, ArmError> {
        Ok(0)
    }

    fn get_arm_debug_interface(&mut self) -> Result<&mut dyn ArmDebugInterface, DebugProbeError> {
        Err(DebugProbeError::CommandNotSupportedByProbe {
            command_name: "get_arm_debug_interface from EmulatorMemory",
        })
    }

    fn generic_status(&mut self) -> Result<probe_rs::architecture::arm::ap::CSW, ArmError> {
        probe_rs::architecture::arm::ap::CSW::try_from(self.probe.dap.csw)
            .map_err(ArmError::RegisterParse)
    }

    fn update_core_status(&mut self, _state: CoreStatus) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emulator_probe_basic_construction() {
        let sys = Rp2040System::new();
        let probe = EmulatorProbe::new(sys);
        assert_eq!(probe.get_name(), "mimop emulator probe");
        assert_eq!(probe.speed_khz(), 1_000);
        assert!(probe.has_arm_interface());
    }

    #[test]
    fn emulator_probe_dhcsr_write_halts_core() {
        let sys = Rp2040System::new();
        let mut probe = EmulatorProbe::new(sys);
        probe.write_word(
            core_debug::DHCSR_ADDR,
            0xA05F_0000 | core_debug::dhcsr::C_DEBUGEN | core_debug::dhcsr::C_HALT,
        );
        assert!(DebugTarget::is_halted(&probe.sys, 0));
    }

    #[test]
    fn emulator_probe_register_read_via_dcrsr() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.r[0] = 0xDEAD_BEEF;
        let mut probe = EmulatorProbe::new(sys);
        probe.write_word(core_debug::DCRSR_ADDR, 0);
        assert_eq!(probe.read_word(core_debug::DCRDR_ADDR), 0xDEAD_BEEF);
    }

    #[test]
    fn emulator_probe_mem_ap_drw_reads_memory() {
        let mut sys = Rp2040System::new();
        sys.bus.sram_mut().load(0x2000_0000, &[0x78, 0x56, 0x34, 0x12]);
        let mut probe = EmulatorProbe::new(sys);
        probe.dap.tar = 0x2000_0000;
        probe.dap.csw = DEFAULT_CSW;
        assert_eq!(probe.read_drw().unwrap(), 0x1234_5678);
        assert_eq!(probe.dap.tar, 0x2000_0004);
    }
}
