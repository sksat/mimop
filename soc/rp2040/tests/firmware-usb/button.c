#include "tusb.h"

// Supply a button press only while the host has stopped sending frames.
uint32_t __wrap_board_button_read(void) {
    return tud_suspended();
}
