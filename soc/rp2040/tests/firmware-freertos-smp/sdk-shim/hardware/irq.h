/* SPDX-License-Identifier: MPL-2.0 */
#ifndef ESSIUN_IRQ_H
#define ESSIUN_IRQ_H
#include "pico.h"
#define SIO_IRQ_PROC0 15u
static inline void irq_set_priority(uint n, uint8_t priority) { volatile uint32_t *p = (volatile uint32_t *)0xe000e400u + (n >> 2); *p = (*p & ~(0xffu << (8u * (n & 3u)))) | ((uint32_t)priority << (8u * (n & 3u))); }
static inline void irq_set_exclusive_handler(uint n, void (*handler)(void)) {
    uint32_t vtor = *(volatile uint32_t *)0xe000ed08u;
    ((volatile uintptr_t *)vtor)[16u + n] = (uintptr_t)handler;
}
static inline bool irq_is_enabled(uint n) { return (*(volatile uint32_t *)0xe000e100u & (1u << n)) != 0; }
static inline void irq_set_enabled(uint n, bool enabled) {
    if (enabled) { *(volatile uint32_t *)0xe000e280u = 1u << n; *(volatile uint32_t *)0xe000e100u = 1u << n; }
    else *(volatile uint32_t *)0xe000e180u = 1u << n;
}
#endif
