#include <Top/DemoTopologyAc.hpp>
#include <Top/Topology.hpp>

namespace Demo {
namespace {
// The 1 ms timer tick gives 10 Hz UART service and 1 Hz housekeeping.
Svc::RateGroupDriver::DividerSet dividers{{{100, 0}, {1000, 0}}};
U32 context[Svc::ActiveRateGroup::CONNECTION_COUNT_MAX] = {};
}

void start(const TopologyState& state) {
    initComponents(state);
    setBaseIds();
    connectComponents();
    regCommands();
    configComponents(state);
    rateGroupDriver.configure(dividers);
    rateGroup10Hz.configure(context, FW_NUM_ARRAY_ELEMENTS(context));
    rateGroup1Hz.configure(context, FW_NUM_ARRAY_ELEMENTS(context));
    loadParameters();
    startTasks(state);
    comDriver.configure(state.uart, state.baudRate);
}

void run() {
    timer.configure(1);
    timer.start();
    while (true) {
        timer.cycle();
    }
}
}
