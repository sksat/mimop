#ifndef DEMO_TOPOLOGY_DEFS_HPP
#define DEMO_TOPOLOGY_DEFS_HPP
#include "Svc/Subtopologies/CdhCore/PingEntries.hpp"
#include "Svc/Subtopologies/ComFprime/PingEntries.hpp"
#include "Svc/Subtopologies/CdhCore/SubtopologyTopologyDefs.hpp"
#include "Svc/Subtopologies/ComFprime/SubtopologyTopologyDefs.hpp"
#include "Svc/Subtopologies/ComFprime/Ports_ComPacketQueueEnumAc.hpp"
#include "Svc/Subtopologies/ComFprime/Ports_ComBufferQueueEnumAc.hpp"
#include "Top/FppConstantsAc.hpp"
#include <zephyr/drivers/uart.h>
namespace PingEntries {
namespace Demo_rateGroup10Hz {
enum { WARN = 3, FATAL = 5 };
}
namespace Demo_rateGroup1Hz {
enum { WARN = 3, FATAL = 5 };
}
}
namespace Demo {
struct TopologyState {
    const device* uart;
    U32 baudRate;
    CdhCore::SubtopologyState cdhCore;
    ComFprime::SubtopologyState comFprime;
};
namespace PingEntries = ::PingEntries;
}
#endif
