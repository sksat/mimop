// DMA-to-UART TX test for RP2040 emulator.
// Transfers "hello\r\n" from memory to UART0 DR via DMA channel 0.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define UART0_BASE        0x40034000
#define UART0_DR_ADDR     (UART0_BASE + 0x00)
#define UART0_CR          (*(volatile uint32_t *)(UART0_BASE + 0x30))

#define DMA_BASE          0x50000000
#define DMA_CH0_READ_ADDR  (*(volatile uint32_t *)(DMA_BASE + 0x00))
#define DMA_CH0_WRITE_ADDR (*(volatile uint32_t *)(DMA_BASE + 0x04))
#define DMA_CH0_TRANS_COUNT (*(volatile uint32_t *)(DMA_BASE + 0x08))
#define DMA_CH0_CTRL_TRIG  (*(volatile uint32_t *)(DMA_BASE + 0x0C))

// CTRL: EN=1 | DATA_SIZE=0(byte) | INCR_READ=1<<4 | INCR_WRITE=0 | TREQ_SEL=0x3F(unpaced)<<15
#define DMA_CTRL_BYTE_UNPACED_NOINCW (0x01 | (0 << 2) | (1 << 4) | (0 << 5) | (0x3Fu << 15))

static const char message[] = "hello\r\n";

void reset_handler(void) {
    // Wait for peripherals to come out of reset
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Enable UART0 TX
    UART0_CR = (1 << 0) | (1 << 8); // UARTEN | TXE

    // DMA channel 0: message → UART0_DR, byte-sized, increment read only
    DMA_CH0_READ_ADDR = (uint32_t)message;
    DMA_CH0_WRITE_ADDR = UART0_DR_ADDR;
    DMA_CH0_TRANS_COUNT = 7; // "hello\r\n" = 7 bytes
    DMA_CH0_CTRL_TRIG = DMA_CTRL_BYTE_UNPACED_NOINCW;

    // Wait for DMA completion
    while (DMA_CH0_CTRL_TRIG & (1 << 24))
        ;

    // Spin forever
    while (1)
        ;
}
