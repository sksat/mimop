/* SPDX-License-Identifier: MPL-2.0 */
#ifndef MIMOP_LOCK_CORE_H
#define MIMOP_LOCK_CORE_H
#include "hardware/sync.h"
struct lock_core { spin_lock_t *spin_lock; };
#endif
