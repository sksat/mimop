use mimop::components::i2c_target::I2cPort;
use mimop_stm32_common::ip::i2c::I2cBus;

#[derive(Default)]
pub struct Trace {
    pub port: I2cPort,
    pub acks: Vec<bool>,
    pub reject_data: bool,
}
impl I2cBus for Trace {
    fn start(&mut self) {
        self.port.start()
    }
    fn address(&mut self, address: u8, read: bool) -> bool {
        self.port.address(address, read)
    }
    fn write(&mut self, byte: u8) -> bool {
        !self.reject_data && self.port.write(byte)
    }
    fn read(&mut self) -> u8 {
        self.port.read()
    }
    fn master_ack(&mut self, ack: bool) {
        self.acks.push(ack);
        self.port.master_ack(ack)
    }
    fn stop(&mut self) {
        self.port.stop()
    }
}
