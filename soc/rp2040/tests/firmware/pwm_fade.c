#include <stdint.h>

#define REG(addr) (*(volatile uint32_t *)(addr))
#define RESETS_RESET REG(0x4000c000u)
#define RESETS_DONE REG(0x4000c008u)
#define GPIO25_CTRL REG(0x40014000u + 25u * 8u + 4u)
#define PWM_BASE 0x40050000u
#define SLICE4 (PWM_BASE + 4u * 0x14u)
#define PWM_INTR REG(PWM_BASE + 0xa4u)
#define PWM_INTE REG(PWM_BASE + 0xa8u)
#define NVIC_ISER REG(0xe000e100u)
#define VTOR REG(0xe000ed08u)

volatile uint32_t checksum;
static uint32_t fade;
static uint32_t falling;

void pwm_irq_handler(void) {
    PWM_INTR = 1u << 4;
    if (falling) {
        if (fade == 0) {
            falling = 0;
            ++fade;
        } else {
            --fade;
        }
    } else if (fade == 255) {
        falling = 1;
        --fade;
    } else {
        ++fade;
    }
    REG(SLICE4 + 0x0cu) = fade * fade << 16;
}

void reset_handler(void) {
    RESETS_RESET = 0;
    while ((RESETS_DONE & 0x01ffffffu) != 0x01ffffffu) {}

    VTOR = 0x20000000u;
    GPIO25_CTRL = 4;
    REG(SLICE4 + 0x04u) = 4u << 4;
    REG(SLICE4 + 0x10u) = 0xffffu;
    REG(SLICE4 + 0x0cu) = 0;
    PWM_INTR = 1u << 4;
    PWM_INTE = 1u << 4;
    NVIC_ISER = 1u << 4;
    REG(SLICE4) = 1;

    uint32_t x = 1;
    for (;;) {
        x = x * 1664525u + 1013904223u;
        checksum = x ^ (x >> 16);
    }
}
