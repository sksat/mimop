#include <Os/Os.hpp>
#include <Top/Topology.hpp>
#include <zephyr/kernel.h>

int main() {
    Os::init();
    Demo::TopologyState state{};
    state.uart = DEVICE_DT_GET(DT_CHOSEN(zephyr_console));
    state.baudRate = 115200;
    Demo::start(state);
    Demo::run();
}
