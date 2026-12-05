/* SPDX-License-Identifier: MPL-2.0 */
#ifndef ESSIUN_SYNC_H
#define ESSIUN_SYNC_H
#include "pico.h"
typedef volatile uint32_t spin_lock_t;
#define PICO_SPINLOCK_ID_OS1 14
#define PICO_SPINLOCK_ID_OS2 15
static inline spin_lock_t *spin_lock_instance(uint n) { return (spin_lock_t *)(0xd0000100u + n * 4u); }
static inline uint spin_lock_get_num(spin_lock_t *p) { return ((uintptr_t)p - 0xd0000100u) / 4u; }
static inline bool spin_try_lock_unsafe(spin_lock_t *p) { return *p != 0; }
static inline void __mem_fence_acquire(void) { __asm volatile("dmb" ::: "memory"); }
static inline void __mem_fence_release(void) { __asm volatile("dmb" ::: "memory"); }
static inline void spin_lock_unsafe_blocking(spin_lock_t *p) { while (!*p) tight_loop_contents(); __mem_fence_acquire(); }
static inline void spin_unlock_unsafe(spin_lock_t *p) { __mem_fence_release(); *p = 0; }
static inline uint32_t save_and_disable_interrupts(void) { uint32_t x; __asm volatile("mrs %0, primask\ncpsid i":"=r"(x)::"memory"); return x; }
static inline void restore_interrupts(uint32_t x) { __asm volatile("msr primask, %0"::"r"(x):"memory"); }
static inline uint32_t spin_lock_blocking(spin_lock_t *p) { uint32_t x = save_and_disable_interrupts(); spin_lock_unsafe_blocking(p); return x; }
static inline void spin_unlock(spin_lock_t *p, uint32_t x) { spin_unlock_unsafe(p); restore_interrupts(x); }
static inline void spin_lock_claim(uint n) { (void)n; }
static inline uint next_striped_spin_lock_num(void) { return 16; }
static inline void __sev(void) { __asm volatile("sev"); }
static inline void __wfe(void) { __asm volatile("wfe"); }
static inline void __wfi(void) { __asm volatile("wfi"); }
static inline void __dmb(void) { __asm volatile("dmb":::"memory"); }
static inline bool best_effort_wfe_or_timeout(absolute_time_t t) { if (!time_reached(t)) __wfe(); return time_reached(t); }
#endif
