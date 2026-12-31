"""Run the cached probe-rs 0.32 CMSIS loaders without a TCP listener (requires PyYAML)."""

import base64
import os
from pathlib import Path
import subprocess
import tempfile

import yaml


def main():
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    targets = next(home.glob("registry/src/*/probe-rs-0.32.0/targets"))
    command = ["cargo", "test", "-j4", "--locked"]
    for soc in ("f4", "f103", "g071", "l476"):
        command.extend(["-p", "mimop-stm32" + soc])
    with tempfile.TemporaryDirectory() as directory:
        for part in ("F411RE", "F446RE", "F103C8", "G071RB", "L476RG"):
            path = targets / f"STM32{part[:2]}_Series.yaml"
            family = yaml.load(path.read_text(), Loader=yaml.BaseLoader)
            chip = next(v for v in family["variants"] if v["name"] == "STM32" + part)
            algorithm = next(
                a for a in family["flash_algorithms"]
                if a["name"] == chip["flash_algorithms"][0]
            )
            name = part[:4].lower()
            Path(directory, name + ".bin").write_bytes(
                base64.b64decode(algorithm["instructions"])
            )
        subprocess.run(
            command + ["--test", "bmp", "--test", "f446_bmp", "--no-fail-fast", "--", "--include-ignored"],
            env=dict(os.environ, STM32_ALGORITHMS=directory),
            check=True,
        )


if __name__ == "__main__":
    main()
