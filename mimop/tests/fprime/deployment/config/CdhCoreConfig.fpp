module CdhCoreConfig {
    constant BASE_ID = 0x01000000

    module QueueSizes {
        constant cmdDisp = 10
        # Each 10 Hz poll admits ten commands with three events each, plus overflow warnings.
        constant events = 36
        constant tlmSend = 10
        constant $health = 25
    }

    # Zephyr requires an exact match with CONFIG_DYNAMIC_THREAD_STACK_SIZE.
    module StackSizes {
        constant cmdDisp = 8 * 1024
        constant events = 8 * 1024
        constant tlmSend = 8 * 1024
    }

    # Zephyr clamps priorities above 14. Keep dispatch ahead of event and telemetry work.
    module Priorities {
        constant cmdDisp = 10
        constant $health = 11
        constant events = 12
        constant tlmSend = 13
    }

    module CpuAffinities {
        constant cmdDisp = Os.TASK_DEFAULT
        constant events = Os.TASK_DEFAULT
        constant tlmSend = Os.TASK_DEFAULT
    }
}
