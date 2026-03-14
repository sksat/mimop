import "./styles/workbench.css";
import { ElfLoader } from "./components/ElfLoader";
import { Controls } from "./components/Controls";
import { UartTerminal } from "./components/UartTerminal";
import { StatusBar } from "./components/StatusBar";
import { PicoBoard } from "./components/PicoBoard";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";

export default function App() {
  const emu = useEmulatorWorker("pico");

  if (!emu.wasmReady) {
    return <div className="loading-screen">Initializing emulator</div>;
  }

  return (
    <div className="workbench">
      <div className="workbench-header">
        <h1 className="workbench-title">
          <span aria-hidden="true">&gt;</span> essiun
        </h1>
      </div>

      <StatusBar
        board="Raspberry Pi Pico"
        halted={emu.halted}
        haltReason={emu.haltReason}
        running={emu.running}
        error={emu.error}
      />

      <div className="workbench-main">
        <div className="workbench-sidebar">
          <PicoBoard ledOn={emu.ledOn} />

          <div className="panel">
            <div className="panel-label">Load Firmware</div>
            <ElfLoader onLoad={emu.loadElf} disabled={emu.running} />
          </div>
        </div>

        <div className="workbench-controls">
          <Controls
            running={emu.running}
            loaded={emu.loaded}
            halted={emu.halted}
            tick={emu.tick}
            sysClkHz={emu.sysClkHz}
            speed={emu.speed}
            targetSpeed={emu.targetSpeed}
            onRun={emu.run}
            onPause={emu.pause}
            onStep={emu.step}
            onSetTargetSpeed={emu.setTargetSpeed}
          />

          <div className="uart-container">
            <UartTerminal output={emu.uartOutput} />
          </div>
        </div>
      </div>
    </div>
  );
}
