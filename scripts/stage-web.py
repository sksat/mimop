"""Stage an existing Vite build before packaging mimop. Never invoke Node from Cargo."""
from pathlib import Path
import shutil

root = Path(__file__).resolve().parents[1]
dist = root / "web/dist"
dest = root / "mimop/web-ui"
if not (dist / "index.html").is_file():
    raise SystemExit("Build web/dist first (cd web && pnpm build)")
if dest.exists():
    shutil.rmtree(dest)
dest.mkdir()
for name in ("index.html", "favicon.ico", "favicon.svg", "apple-touch-icon.png"):
    shutil.copyfile(dist / name, dest / name)
(dest / "assets").mkdir()
for asset in (dist / "assets").iterdir():
    if asset.suffix in {".js", ".css", ".svg", ".png", ".ttf", ".woff2"} and not asset.name.startswith("emulator.worker-"):
        shutil.copyfile(asset, dest / "assets" / asset.name)
