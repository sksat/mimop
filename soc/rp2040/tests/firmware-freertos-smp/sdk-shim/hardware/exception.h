/* SPDX-License-Identifier: MPL-2.0 */
#ifndef ESSIUN_EXCEPTION_H
#define ESSIUN_EXCEPTION_H
#include "pico.h"
#define SVCALL_EXCEPTION 11u
#define PENDSV_EXCEPTION 14u
#define SYSTICK_EXCEPTION 15u
static inline void exception_set_exclusive_handler(uint n, void (*handler)(void)) {
    uint32_t vtor = *(volatile uint32_t *)0xe000ed08u;
    ((volatile uintptr_t *)vtor)[n] = (uintptr_t)handler;
}
#endif
