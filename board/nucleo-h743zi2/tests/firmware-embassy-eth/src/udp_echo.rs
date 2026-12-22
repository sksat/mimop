//! Answers ARP and echoes UDP port 7 at 192.168.1.2.
#![no_std]
#![no_main]
use embassy_net::{
    Ipv4Address, Ipv4Cidr, StackResources, StaticConfigV4,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_stm32::{
    Config, bind_interrupts,
    eth::{self, Ethernet, GenericPhy, PacketQueue, Sma},
    peripherals::{ETH, ETH_SMA},
    rcc::*,
    time::Hertz,
};
use static_cell::StaticCell;
use {defmt_rtt as _, panic_probe as _};

bind_interrupts!(struct Irqs {
    ETH => eth::InterruptHandler;
});

type Device = Ethernet<'static, ETH, GenericPhy<Sma<'static, ETH_SMA>>>;

#[embassy_executor::task]
async fn net(mut runner: embassy_net::Runner<'static, Device>) -> ! {
    runner.run().await
}

#[embassy_executor::main]
async fn main(spawner: embassy_executor::Spawner) {
    let mut config = Config::default();
    let r = &mut config.rcc;
    r.hse = Some(Hse {
        freq: Hertz(8_000_000),
        mode: HseMode::Bypass,
    });
    r.pll1 = Some(Pll {
        source: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL100,
        fracn: None,
        divp: Some(PllDiv::DIV2),
        divq: None,
        divr: None,
    });
    r.voltage_scale = VoltageScale::Scale1;
    r.sys = Sysclk::PLL1_P;
    r.ahb_pre = AHBPrescaler::DIV2;
    r.apb1_pre = APBPrescaler::DIV2;
    r.apb2_pre = APBPrescaler::DIV2;
    r.apb3_pre = APBPrescaler::DIV2;
    r.apb4_pre = APBPrescaler::DIV2;
    let p = embassy_stm32::init(config);

    static QUEUE: StaticCell<PacketQueue<4, 4>> = StaticCell::new();
    let device = Ethernet::new(
        QUEUE.init(PacketQueue::new()),
        p.ETH,
        Irqs,
        p.PA1,
        p.PA7,
        p.PC4,
        p.PC5,
        p.PG13,
        p.PB13,
        p.PG11,
        [2, 0, 0, 0, 0, 1],
        p.ETH_SMA,
        p.PA2,
        p.PC1,
    );
    static RESOURCES: StaticCell<StackResources<2>> = StaticCell::new();
    let (stack, runner) = embassy_net::new(
        device,
        embassy_net::Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(Ipv4Address::new(192, 168, 1, 2), 24),
            gateway: None,
            dns_servers: Default::default(),
        }),
        RESOURCES.init(StackResources::new()),
        1,
    );
    spawner.spawn(net(runner).unwrap());
    stack.wait_link_up().await;
    defmt::info!("link up");

    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 4], [PacketMetadata::EMPTY; 4]);
    let (mut rx, mut tx, mut buf) = ([0; 2048], [0; 2048], [0; 1472]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    socket.bind(7).unwrap();
    loop {
        let (n, from) = socket.recv_from(&mut buf).await.unwrap();
        socket.send_to(&buf[..n], from).await.unwrap();
        defmt::info!("echo {}", n);
    }
}
