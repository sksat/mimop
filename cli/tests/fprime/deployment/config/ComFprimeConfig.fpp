module ComFprimeConfig {
    constant BASE_ID = 0x03000000

    module QueueSizes {
        # Higher priority than producers, so a small ingress queue suffices.
        constant comQueue = 10
    }

    # Zephyr requires an exact match with CONFIG_DYNAMIC_THREAD_STACK_SIZE.
    module StackSizes {
        constant comQueue = 8 * 1024
    }

    # Drain before producers resume, within Zephyr priorities 0..14.
    module Priorities {
        constant comQueue = 5
    }

    module CpuAffinities {
        constant comQueue = Os.TASK_DEFAULT
    }

    module QueueDepths {
        # Buffer three events per accepted command (ten per poll) plus overflow warnings.
        constant events = 36
        # At most one packet per telemetry bucket in an epoch.
        constant tlm = 40
        # No file traffic, but ComQueue needs a nonempty queue.
        constant file = 1
    }

    module QueuePriorities {
        constant events = 0
        constant tlm = 2
        constant file = 1
    }

    module BuffMgr {
        constant frameAccumulatorSize = 2048
        constant commsBuffSize = 2048
        # No file service needs file buffers.
        constant commsFileBuffSize = 0
        # Five shared frames cover concurrent receive and downlink without a large pool.
        constant commsBuffCount = 5
        # No file buffers are allocated.
        constant commsFileBuffCount = 0
        constant commsBuffMgrId = 200
    }
}
