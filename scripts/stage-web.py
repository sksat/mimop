"""Stage an existing Vite build before packaging mimop-cli. Never invoke Node from Cargo."""
from pathlib import Path
import shutil

root = Path(__file__).resolve().parents[1]
dist = root / "web/dist"
dest = root / "cli/web-ui"
if not (dist / "index.html").is_file():
    raise SystemExit("Build web/dist first (cd web && pnpm build)")
if dest.exists():
    shutil.rmtree(dest)
dest.mkdir()
for name in ("index.html", "favicon.ico", "favicon.svg", "apple-touch-icon.png"):
    shutil.copyfile(dist / name, dest / name)
# Present when the page links to it (VITE_THIRD_PARTY_LICENSES).
licenses = "THIRD-PARTY-LICENSES.txt"
if (dist / licenses).is_file():
    shutil.copyfile(dist / licenses, dest / licenses)
# The sample firmware stays out because of its size.
(dest / "firmware").mkdir()
(dest / "firmware/manifest.json").write_text('{"version":1,"samples":[]}\n')
(dest / "assets").mkdir()
for asset in (dist / "assets").iterdir():
    if asset.suffix in {".js", ".css", ".svg", ".png", ".ttf", ".woff2"} and not asset.name.startswith("emulator.worker-"):
        shutil.copyfile(asset, dest / "assets" / asset.name)
