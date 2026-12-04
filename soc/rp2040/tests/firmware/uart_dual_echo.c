// Dual-UART banner + per-port echo, for the WF-D web UI e2e test.
//
// Every other firmware in this directory talks to UART0 only, so none of
// them can tell a UI that routes both ports correctly from one that
// drains port 0 twice. This one prints a *distinct* banner on each UART
// and then echoes each received byte back out the UART it arrived on.
//
// That makes both WF-D failure modes visible in the browser:
//   - output misrouting: the UART1 pane must show "port1 ready", never
//     "port0 ready", and vice versa;
//   - input misrouting: typing into the UART1 pane must come back in the
//     UART1 pane. A `push_uart_rx` that ignored its port argument would
//     put the echo in UART0's pane instead, with no error anywhere.

#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define UART0_BASE 0x40034000
#define UART1_BASE 0x40038000

#define UART_DR(base)    (*(volatile uint32_t *)((base) + 0x00))
#define UART_FR(base)    (*(volatile uint32_t *)((base) + 0x18))
#define UART_IBRD(base)  (*(volatile uint32_t *)((base) + 0x24))
#define UART_FBRD(base)  (*(volatile uint32_t *)((base) + 0x28))
#define UART_LCR_H(base) (*(volatile uint32_t *)((base) + 0x2c))
#define UART_CR(base)    (*(volatile uint32_t *)((base) + 0x30))

// 115200 baud @ 48 MHz clk_peri: 48_000_000 / (16 * 115200) = 26.04166...
// IBRD = 26 (integer part), FBRD = round(0.04166 * 64) = 3.
// WF-E made the paced RX path reject pushes with IBRD=0 && FBRD=0
// (BaudUnconfigured), so this fixture must program divisors before
// the host can inject anything into either UART's RX FIFO.
#define UART_IBRD_115200 26
#define UART_FBRD_115200 3

// LCR_H WLEN field: 8 data bits = 0b11, in bits[6:5]. FEN (FIFO enable)
// is bit 4. Writing LCR_H is what commits the queued IBRD/FBRD values
// into the baud divider — required by the PL011 programming model.
#define LCR_H_8N1_FIFO ((3u << 5) | (1u << 4))

#define FR_RXFE (1u << 4) // RX FIFO empty
#define FR_TXFF (1u << 5) // TX FIFO full

#define CR_UARTEN (1u << 0)
#define CR_TXE    (1u << 8)
#define CR_RXE    (1u << 9)

static void uart_putc(uint32_t base, uint8_t byte) {
    // The host drains the 32-byte TX FIFO on its own cadence, so a burst
    // longer than the FIFO must wait rather than drop bytes.
    while (UART_FR(base) & FR_TXFF)
        ;
    UART_DR(base) = byte;
}

static void uart_puts(uint32_t base, const char *s) {
    while (*s) {
        uart_putc(base, (uint8_t)*s++);
    }
}

// Echo one pending byte, if any. Split out so the main loop services
// both UARTs in turn instead of draining one to empty first — a firmware
// that blocked on UART0 would never echo UART1 and the e2e test could
// not distinguish that from a UI bug.
static void uart_pump_echo(uint32_t base) {
    if (UART_FR(base) & FR_RXFE) {
        return;
    }
    uart_putc(base, (uint8_t)UART_DR(base));
}

void reset_handler(void) {
    // Wait for peripherals to come out of reset.
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Program baud divisors and commit via LCR_H before enabling the
    // UARTs, mirroring what a real Pico SDK uart_init() does. Without
    // this, WF-E's paced RX path treats a host paste as arriving on an
    // unconfigured line and drops it (BaudUnconfigured), so the echo
    // e2e test would only ever see the startup banner.
    UART_IBRD(UART0_BASE) = UART_IBRD_115200;
    UART_FBRD(UART0_BASE) = UART_FBRD_115200;
    UART_LCR_H(UART0_BASE) = LCR_H_8N1_FIFO;

    UART_IBRD(UART1_BASE) = UART_IBRD_115200;
    UART_FBRD(UART1_BASE) = UART_FBRD_115200;
    UART_LCR_H(UART1_BASE) = LCR_H_8N1_FIFO;

    UART_CR(UART0_BASE) = CR_UARTEN | CR_TXE | CR_RXE;
    UART_CR(UART1_BASE) = CR_UARTEN | CR_TXE | CR_RXE;

    uart_puts(UART0_BASE, "port0 ready\r\n");
    uart_puts(UART1_BASE, "port1 ready\r\n");

    for (;;) {
        uart_pump_echo(UART0_BASE);
        uart_pump_echo(UART1_BASE);
    }
}
