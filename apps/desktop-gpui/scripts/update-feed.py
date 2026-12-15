#!/usr/bin/env python3
"""Build a GPUI feed from final installer bytes. Never uploads files or receives a private key."""
from pathlib import Path
import argparse
import base64
import json
import re
import subprocess

root = Path(__file__).resolve().parents[1]
version = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (root / "Cargo.toml").read_text(), re.M)[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("directory", type=Path)
parser.add_argument("--sign", action="store_true", help="Sign all packages with the configured release identity")
args = parser.parse_args()
out = args.directory.resolve()
feed = {"version": version, "platforms": {}}
for target, ext, platforms in [
    ("darwin-universal", "dmg", ["darwin-aarch64", "darwin-x86_64"]),
    ("windows-x86_64", "exe", ["windows-x86_64"]),
    ("windows-x86_64", "msi", ["windows-x86_64"]),
    ("linux-x86_64", "deb", ["linux-x86_64"]),
    ("linux-x86_64", "AppImage", ["linux-x86_64"]),
]:
    package = out / f"LocalVault-GPUI-{version}-{target}.{ext}"
    if not package.is_file() or not package.stat().st_size:
        raise SystemExit(f"Missing package: {package.name}")
    if args.sign:
        subprocess.run(["cargo", "tauri", "signer", "sign", "--app-version", version, str(package)],
                       cwd=root.parent / "desktop/src-tauri", stdout=subprocess.DEVNULL, check=True)
    signature = Path(str(package) + ".sig").read_text().strip()
    comment = base64.b64decode(signature, validate=True).decode().splitlines()[2].split("\t")
    if f"file:{package.name}" not in comment or f"version:{version}" not in comment:
        raise SystemExit(f"Signature metadata mismatch: {package.name}")
    for platform in platforms:
        feed["platforms"][f"gpui-{platform}-{ext}"] = {
            "url": f"https://github.com/Soflutionltd/localvault/releases/download/v{version}/{package.name}",
            "signature": signature,
        }
# Do not overwrite another channel's release manifest.
with (out / "latest.json").open("x") as target:
    json.dump(feed, target, indent=2)
    target.write("\n")
