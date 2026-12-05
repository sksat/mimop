// Two-core copy/hash and FIFO handshakes while PIO0 toggles GPIO25.
#include <stdint.h>

#define RESETS_BASE       0x4000C000
#define RESETS_RESET      (*(volatile uint32_t *)(RESETS_BASE + 0x00))
#define RESETS_RESET_DONE (*(volatile uint32_t *)(RESETS_BASE + 0x08))

#define IO_BANK0_BASE     0x40014000
#define GPIO25_CTRL       (*(volatile uint32_t *)(IO_BANK0_BASE + 25*8 + 4))

// PIO0 registers
#define PIO0_BASE         0x50200000
#define PIO0_CTRL         (*(volatile uint32_t *)(PIO0_BASE + 0x000))
#define PIO0_INSTR_MEM0   (*(volatile uint32_t *)(PIO0_BASE + 0x048))
#define PIO0_INSTR_MEM1   (*(volatile uint32_t *)(PIO0_BASE + 0x04C))
#define PIO0_SM0_CLKDIV   (*(volatile uint32_t *)(PIO0_BASE + 0x0C8))
#define PIO0_SM0_EXECCTRL (*(volatile uint32_t *)(PIO0_BASE + 0x0CC))
#define PIO0_SM0_PINCTRL  (*(volatile uint32_t *)(PIO0_BASE + 0x0DC))
#define PIO0_SM0_INSTR    (*(volatile uint32_t *)(PIO0_BASE + 0x0D8))

// PIO instructions (16-bit)
// SET pins, 1 = 0xE001  (opcode=111, dst=000(PINS), data=00001)
// SET pins, 0 = 0xE000  (opcode=111, dst=000(PINS), data=00000)
// SET pindirs, 1 = 0xE081  (opcode=111, dst=100(PINDIRS), data=00001)
#define PIO_SET_PINS_1    0xE001
#define PIO_SET_PINS_0    0xE000
#define PIO_SET_PINDIRS_1 0xE081

// SM0_PINCTRL: set_base=25, set_count=1
// Bits: set_base[9:5]=25, set_count[28:26]=1
#define PINCTRL_SET25_1 ((25u << 5) | (1u << 26))

// SM0_EXECCTRL: wrap_top=1, wrap_bottom=0 (default)
// Bits: wrap_top[16:12]=1, wrap_bottom[11:7]=0
#define EXECCTRL_WRAP_1_0 ((1u << 12) | (0u << 7))


#define N 32
#define FIFO_ST (*(volatile uint32_t *)0xd0000050u)
#define FIFO_WR (*(volatile uint32_t *)0xd0000054u)
#define FIFO_RD (*(volatile uint32_t *)0xd0000058u)

static uint32_t src[2][N];
static uint32_t dst[2][N];
volatile uint32_t result;

static void push_blocking(uint32_t value) {
    while (!(FIFO_ST & 2u)) {}
    FIFO_WR = value;
    __asm volatile("sev" ::: "memory");
}

static uint32_t pop_blocking(void) {
    while (!(FIFO_ST & 1u)) __asm volatile("wfe" ::: "memory");
    return FIFO_RD;
}

__attribute__((noinline)) static uint32_t mix(uint32_t h, uint32_t v) {
    h = (h ^ v) * 0x01000193u;
    return h ^ (h >> 13);
}

__attribute__((noinline)) static void copy_words(uint32_t *d, const uint32_t *s) {
    for (int i = 0; i < N; ++i) d[i] = s[i];
}

static void compute(unsigned core) {
    uint32_t seed = core + 1;
    for (int i = 0; i < N; ++i) {
        seed = seed * 1103515245u + 12345u;
        src[core][i] = seed;
    }
    for (;;) {
        copy_words(dst[core], src[core]);
        uint32_t h = seed;
        for (int i = 0; i < N; ++i) {
            h = mix(h, dst[core][i]);
            // Keep the producer slower so core0 exercises the WFE wait.
            if (core) h = mix(h, (uint32_t)i);
        }
        if (core) push_blocking(h);
        else {
            h = mix(h, pop_blocking());
            result = h;
        }
        src[core][h & (N - 1)] = h;
        seed = h;
    }
}

static void core1_main(void) { compute(1); }

void reset_handler(void) {
    // Wait for peripherals to come out of reset
    RESETS_RESET = 0;
    while ((RESETS_RESET_DONE & 0x01ffffffu) != 0x01ffffffu)
        ;

    // Set GPIO25 function to PIO0 (function 6)
    GPIO25_CTRL = 6;

    // Load PIO program into instruction memory
    PIO0_INSTR_MEM0 = PIO_SET_PINS_1;  // addr 0: set pins, 1
    PIO0_INSTR_MEM1 = PIO_SET_PINS_0;  // addr 1: set pins, 0

    // Configure SM0
    PIO0_SM0_CLKDIV  = (1u << 16);     // int_div=1, frac=0 → run every tick
    PIO0_SM0_EXECCTRL = EXECCTRL_WRAP_1_0;
    PIO0_SM0_PINCTRL = PINCTRL_SET25_1;

    // Set GPIO25 output direction via forced exec (SET PINDIRS, 1)
    PIO0_SM0_INSTR = PIO_SET_PINDIRS_1;

    // Enable SM0 (CTRL bit 0)
    PIO0_CTRL = 0x01;


    const uint32_t boot[] = {0, 0, 1, 0x20000000u, 0x20041000u,
                            (uint32_t)core1_main | 1u};
    for (unsigned i = 0; i < 6;) {
        // The ROM sends a ready zero at power-on. Match the SDK launch loop:
        // drain it before each zero command, then wake a ROM FIFO-space wait.
        if (boot[i] == 0) {
            while (FIFO_ST & 1u) (void)FIFO_RD;
            __asm volatile("sev" ::: "memory");
        }
        push_blocking(boot[i]);
        if (pop_blocking() == boot[i]) ++i;
        else i = 0;
    }
    compute(0);
}
