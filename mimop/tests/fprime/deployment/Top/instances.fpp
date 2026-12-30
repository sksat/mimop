module Demo {
  constant QUEUE_SIZE = 10
  constant STACK_SIZE = 8 * 1024
  instance rateGroup10Hz: Svc.ActiveRateGroup base id 0x10001000 \
    queue size QUEUE_SIZE stack size STACK_SIZE priority 3
  instance rateGroup1Hz: Svc.ActiveRateGroup base id 0x10002000 \
    queue size QUEUE_SIZE stack size STACK_SIZE priority 4
  instance chronoTime: Zephyr.ZephyrTime base id 0x10010000
  instance rateGroupDriver: Svc.RateGroupDriver base id 0x10011000
  instance timer: Zephyr.ZephyrRateDriver base id 0x10012000
  instance comDriver: Zephyr.ZephyrUartDriver base id 0x10013000
}
