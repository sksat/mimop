// Two boards that talk over UART1 (GP4, GP5), GPIO (GP6 to GP7) and PWM (GP8 to GP9), and use
// the received data in different ways. VARIANT selects what else looks at the pins.
#include "pico.h"

#define UART1(offset) REG(0x40038000 + (offset))
#define PWM(offset) REG(0x40050000 + (offset))
#define ALARM0 REG(0x40054010)
#define INTE0 REG(0x40014100)

extern void (*const vectors[])(void);
static uint32_t table[48] __attribute__((aligned(256)));
static volatile uint32_t hash;
static uint32_t random_state = SEED;

static void mix(uint32_t value) {
    hash = (hash ^ value) * 0x01000193 + TIMERAWL;
}
static uint32_t next_random(void) {
    random_state ^= random_state << 13;
    random_state ^= random_state >> 17;
    random_state ^= random_state << 5;
    return random_state;
}
/** Load two registers with one instruction. */
static void mix_two(uint32_t address) {
    uint32_t a, b;
    __asm volatile("ldmia %0!, {%1, %2}" : "+l"(address), "=&l"(a), "=&l"(b) : : "memory");
    mix(a);
    mix(b);
}
static void on_uart(void) {
    UART1(0x44) = 0x7ff;
    while (!(UART1(0x18) & (1u << 4))) mix(UART1(0));
}
static void on_alarm(void) {
    REG(0x40054034) = 1;
    ALARM0 = TIMERAWL + 700;
}
static void on_pin(void) {
    REG(0x400140f0) = 0xffffffff;
    mix(GPIO_IN);
}
static void set_baud(uint32_t ibrd) {
    while (UART1(0x18) & (1u << 3)) {}
    UART1(0x30) = 0;
    UART1(0x24) = ibrd;
    UART1(0x28) = 5;
    UART1(0x2C) = (3u << 5) | (1u << 4);
    UART1(0x30) = 0x301;
}

void reset_handler(void) {
    table[16 + 0] = (uint32_t)on_alarm;
    table[16 + 13] = (uint32_t)on_pin;
    table[16 + 21] = (uint32_t)on_uart;
    REG(0xE000ED08) = (uint32_t)table;
    gpio_output(6);
    GPIO_CTRL(4) = GPIO_CTRL(5) = 2;
    GPIO_CTRL(7) = 5;
    set_baud(13);
    UART1(0x38) = (1u << 4) | (1u << 6);
    REG(0x40054038) = 1;
    ALARM0 = TIMERAWL + 300;
#if VARIANT == 1
    INTE0 = 0xcu << 28;
#endif
#if VARIANT == 2
    // GP8 is channel A of slice 4. GP9 is its B input, and counts what the other board sends.
    GPIO_CTRL(8) = 4;
    PWM(0x28 + 0x1c) = 0;
    PWM(4 * 0x14 + 0x10) = 900;
    PWM(4 * 0x14 + 0x0c) = 400;
    PWM(4 * 0x14) = 1;
#endif
    REG(0xE000E100) = 1u | (1u << 13) | (1u << 21);
    for (unsigned n = 0;; n++) {
        uint32_t r = next_random();
        for (unsigned i = r >> 30; i; i--)
            if (!(UART1(0x18) & (1u << 5))) UART1(0) = r >> i;
        if (r & 1) GPIO_OUT_XOR = 1u << 6;
        switch (r >> 8 & 7) {
        case 0: mix(GPIO_IN); break;
        case 1: mix(REG(0x400140f0)); break;
        case 2: mix(UART1(0x18)); break;
        case 3: __asm volatile("wfi"); break;
        case 4: mix(UART1(0x3c)); break;
        case 5: for (uint32_t t = TIMERAWL; TIMERAWL - t < (r >> 16 & 127);) {} break;
        case 6: for (unsigned i = r >> 16 & 63; i && GPIO_IN & 0x80; i--) {} break;
        case 7: mix_two(r >> 16 & 1 ? 0x40038000 : 0xd0000000); break; // UARTDR or CPUID first
        }
#if VARIANT == 3
        if (n % 64 == 63) set_baud(4 + (r >> 20 & 15));
#endif
#if VARIANT == 4
        // The watchdog resets every block but the clocks, and the program starts again.
        if (n == 200) REG(0x40058000) = 1u << 31;
#endif
    }
}
