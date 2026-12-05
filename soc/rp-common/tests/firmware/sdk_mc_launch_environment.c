// The two hardware_irq entry points multicore_launch_core1_raw calls.
// hardware_irq's irq.c would pull in the SDK's IRQ runtime (vector table
// ownership, user IRQ claims), so these are written for essiun with the same
// NVIC effect: clear a stale pending bit before enabling (ICPR, ISER) and
// disable through ICER.
#include "hardware/irq.h"

#define NVIC_ISER ((volatile uint32_t *)0xe000e100u)
#define NVIC_ICER ((volatile uint32_t *)0xe000e180u)
#define NVIC_ICPR ((volatile uint32_t *)0xe000e280u)

bool irq_is_enabled(uint num) {
    return (NVIC_ISER[num / 32] & (1u << (num % 32))) != 0;
}

void irq_set_enabled(uint num, bool enabled) {
    uint32_t mask = 1u << (num % 32);
    if (enabled) {
        NVIC_ICPR[num / 32] = mask;
        NVIC_ISER[num / 32] = mask;
    } else {
        NVIC_ICER[num / 32] = mask;
    }
}
