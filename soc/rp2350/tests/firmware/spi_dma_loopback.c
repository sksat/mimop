#include <stdint.h>

#define REG(addr) (*(volatile uint32_t *)(addr))
#define SPI0 0x40080000u
#define DMA 0x50000000u
#define STATUS 0x20070000u
#define RX 0x20070004u

static const uint8_t tx[4] = {0x12, 0x34, 0x56, 0x78};

void reset_handler(void) {
    REG(STATUS) = 0;
    REG(0x40010048u) = 1u << 11;
    REG(SPI0 + 0x10) = 2;
    REG(SPI0 + 0x00) = 7;
    REG(SPI0 + 0x04) = 3;
    REG(SPI0 + 0x24) = 3;

    REG(DMA + 0x40) = SPI0 + 0x08;
    REG(DMA + 0x44) = RX;
    REG(DMA + 0x48) = 4;
    REG(DMA + 0x4c) = 1u | (1u << 6) | (25u << 17);

    REG(DMA + 0x00) = (uint32_t)tx;
    REG(DMA + 0x04) = SPI0 + 0x08;
    REG(DMA + 0x08) = 4;
    REG(DMA + 0x0c) = 1u | (1u << 4) | (24u << 17);

    while ((REG(DMA + 0x0c) | REG(DMA + 0x4c)) & (1u << 24)) {}
    REG(STATUS) = 0x51a0;
    for (;;) {}
}
