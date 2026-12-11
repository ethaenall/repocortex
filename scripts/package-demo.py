"""Create an offline, unprivileged local demo from the production web build."""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import argparse

root = Path(__file__).resolve().parents[1]
assets = root / "web/dist"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("output", type=Path)
args = parser.parse_args()
if not (assets / "index.html").is_file():
    parser.error("Run npm ci and npm run build in web/ first.")
# A Python zip application is an ordinary ZIP with __main__.py at its root.
with ZipFile(args.output, "x", compression=ZIP_DEFLATED) as archive:
    archive.write(root / "scripts/serve-demo.py", "__main__.py")
    archive.write(root / "LICENSE", "licenses/RepoCortex.txt")
    for path in sorted(assets.rglob("*")):
        if path.is_file() and not path.is_symlink():
            archive.write(path, path.relative_to(assets).as_posix())
print("Run python3", args.output)
