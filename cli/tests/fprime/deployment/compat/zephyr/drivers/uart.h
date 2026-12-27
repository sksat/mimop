#pragma once
#include_next <zephyr/drivers/uart.h>
#include <type_traits>

// Zephyr 4.5 made uart_irq_update void. Only ZephyrUartDriver still tests
// for success (1), so only that target sees this compatibility header.
static_assert(std::is_void<decltype(uart_irq_update(nullptr))>::value,
              "Revisit the Zephyr 4.5 UART shim");
#define uart_irq_update(dev) (uart_irq_update(dev), 1)
