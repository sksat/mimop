#pragma once

namespace {
enum {
    TLMCHAN_NUM_TLM_HASH_SLOTS = 15,
    TLMCHAN_HASH_MOD_VALUE = 99,
    // Each channel reserves a full buffer. The default 500 buckets need about 600 KiB.
    TLMCHAN_HASH_BUCKETS = 40,
    TLMCHAN_MAX_ENTRIES_PER_RUN = TLMCHAN_HASH_BUCKETS,
};
}
