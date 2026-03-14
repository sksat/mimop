interface PicoBoardProps {
  ledOn: boolean | undefined;
}

const LEFT_PINS = [
  "GP0", "GP1", "GND", "GP2", "GP3", "GP4", "GP5",
  "GND", "GP6", "GP7", "GP8", "GP9", "GND",
  "GP10", "GP11", "GP12", "GP13", "GND",
  "GP14", "GP15",
];

const RIGHT_PINS = [
  "VBUS", "VSYS", "GND", "3V3_EN", "3V3",
  "ADC_VREF", "GP28", "GND", "GP27", "GP26",
  "RUN", "GP22", "GND",
  "GP21", "GP20", "GP19", "GP18", "GND",
  "GP17", "GP16",
];

export function PicoBoard({ ledOn }: PicoBoardProps) {
  return (
    <div className="pico-board-container">
      <div className="pico-board">
        {/* USB connector */}
        <div className="pico-usb" />

        {/* Left pins */}
        <div className="pico-pins pico-pins-left">
          {LEFT_PINS.map((_, i) => (
            <div key={`l${i}`} className="pico-pin" />
          ))}
        </div>

        {/* Left pin labels */}
        <div className="pico-pin-labels pico-pin-labels-left">
          {LEFT_PINS.map((label, i) => (
            <div key={`ll${i}`} className="pico-pin-label">{label}</div>
          ))}
        </div>

        {/* Right pins */}
        <div className="pico-pins pico-pins-right">
          {RIGHT_PINS.map((_, i) => (
            <div key={`r${i}`} className="pico-pin" />
          ))}
        </div>

        {/* Right pin labels */}
        <div className="pico-pin-labels pico-pin-labels-right">
          {RIGHT_PINS.map((label, i) => (
            <div key={`rl${i}`} className="pico-pin-label">{label}</div>
          ))}
        </div>

        {/* RP2040 chip */}
        <div className="pico-chip">
          <div className="pico-chip-text">
            RP2040<br />ARM Cortex-M0+
          </div>
        </div>

        {/* LED (GPIO25) */}
        <div
          className="pico-led"
          data-on={ledOn === true ? "true" : "false"}
        />
        <div className="pico-silkscreen pico-led-label">LED</div>

        {/* BOOTSEL button */}
        <div className="pico-bootsel" />
        <div className="pico-silkscreen pico-bootsel-label">BOOTSEL</div>

        {/* Crystal oscillator */}
        <div className="pico-crystal" />

        {/* Decorative SMD components */}
        <div className="pico-smd" style={{ top: 40, left: 50 }} />
        <div className="pico-smd" style={{ top: 40, left: 62 }} />
        <div className="pico-smd" style={{ top: 48, left: 50 }} />
        <div className="pico-smd" style={{ top: 48, left: 62 }} />

        {/* Board name silkscreen */}
        <div className="pico-silkscreen pico-board-name">
          Raspberry Pi Pico
        </div>

        {/* Debug pins */}
        <div className="pico-debug">
          <div className="pico-debug-pin" />
          <div className="pico-debug-pin" />
          <div className="pico-debug-pin" />
        </div>
      </div>

      {/* LED status text below board */}
      {ledOn !== undefined && (
        <div
          className="led-status-text"
          style={{ color: ledOn ? "#00ff44" : "#55556a" }}
        >
          <span>GPIO25 LED: </span><span>{ledOn ? "ON" : "OFF"}</span>
        </div>
      )}
    </div>
  );
}
