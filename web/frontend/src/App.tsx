import { ElfLoader } from "./components/ElfLoader";
import { Controls } from "./components/Controls";
import { UartTerminal } from "./components/UartTerminal";
import { LedIndicator } from "./components/LedIndicator";
import { StatusBar } from "./components/StatusBar";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";

export default function App() {
  const emu = useEmulatorWorker("pico");

  if (!emu.wasmReady) {
    return <div style={{ padding: 24 }}>Loading WASM...</div>;
  }

  return (
    <div
      style={{
        maxWidth: 720,
        margin: "0 auto",
        padding: 24,
        display: "flex",
        flexDirection: "column",
        gap: 16,
      }}
    >
      <h1 style={{ margin: 0, fontSize: 24 }}>essiun</h1>
      <StatusBar
        board="Raspberry Pi Pico"
        halted={emu.halted}
        haltReason={emu.haltReason}
        running={emu.running}
        error={emu.error}
      />
      <ElfLoader onLoad={emu.loadElf} disabled={emu.running} />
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
      <LedIndicator on={emu.ledOn} />
      <UartTerminal output={emu.uartOutput} />
    </div>
  );
}
