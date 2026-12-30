// PIO blink firmware for the RP2350 emulator (Cortex-M33).
//
// Same program as soc/rp2040/tests/firmware/pio_blink.c: PIO0 SM0 toggles
// GPIO25 with SET PINS every SM cycle at clkdiv 1, the CPU spins in `b .`.
//
//   0: set pins, 1    ; 0xE001
//   1: set pins, 0    ; 0xE000
//   (wrap 1 -> 0)

#include <stdint.h>

#define IO_BANK0_BASE     0x40028000
#define GPIO25_CTRL       (*(volatile uint32_t *)(IO_BANK0_BASE + 25*8 + 4))

#define PIO0_BASE         0x50200000
#define PIO0_CTRL         (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_INSTR_MEM0   (*(volatile uint32_t *)(PIO0_BASE + 0x048))
#define PIO0_INSTR_MEM1   (*(volatile uint32_t *)(PIO0_BASE + 0x04C))
#define PIO0_SM0_CLKDIV   (*(volatile uint32_t *)(PIO0_BASE + 0x0C8))
#define PIO0_SM0_EXECCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0CC))
#define PIO0_SM0_PINCTRL  (*(volatile uint32_t *)(PIO0_BASE + 0x0DC))
#define PIO0_SM0_INSTR    (*(volatile uint32_t *)(PIO0_BASE + 0x0D8))

void reset_handler(void) {
    GPIO25_CTRL = 6; // FUNCSEL = PIO0
    *(volatile uint32_t *)(0x40038004u + 4u * 25) = 0x56; // §9.7 clear ISO

    PIO0_INSTR_MEM0 = 0xE001; // set pins, 1
    PIO0_INSTR_MEM1 = 0xE000; // set pins, 0

    PIO0_SM0_CLKDIV = (1u << 16);                  // clkdiv 1
    PIO0_SM0_EXECCTRL = (1u << 12) | (0u << 7);    // wrap 1 -> 0
    PIO0_SM0_PINCTRL = (25u << 5) | (1u << 26);    // set_base 25, set_count 1
    PIO0_SM0_INSTR = 0xE081;                       // set pindirs, 1

    PIO0_CTRL = 0x01;

    while (1)
        ;
}
