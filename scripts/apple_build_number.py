#!/usr/bin/env python3
"""Reserve one Apple build number per package, shared by all checkouts on the build Mac."""
import argparse
import fcntl
import os
from pathlib import Path
import plistlib
import re
import tempfile


def reserve(directory: Path, platform: str, minimum: int) -> int:
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    counter = directory / platform
    with (directory / (platform + ".lock")).open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        previous = 0
        if counter.exists():
            value = counter.read_text().strip()
            if not re.fullmatch(r"[1-9][0-9]*", value):
                raise ValueError(f"Invalid build counter: {counter}")
            previous = int(value)
        number = max(previous + 1, minimum)
        # A failed build can leave a gap, but a reserved number must never be reused.
        with tempfile.NamedTemporaryFile(mode="w", dir=directory, delete=False) as pending:
            pending.write(f"{number}\n")
            pending.flush()
            os.fsync(pending.fileno())
        os.replace(pending.name, counter)
        return number


def minimum_build(platform: str) -> int:
    # Last pre-counter releases were macOS 0.1.25 and iOS 1.0.6 (18).
    if platform == "ios":
        manifest = Path(__file__).resolve().parents[1] / "apps/mobile/pubspec.yaml"
        match = re.search(r"^version: \d+\.\d+\.\d+\+(\d+)$", manifest.read_text(), re.M)
        if not match:
            raise ValueError("Missing mobile build number in pubspec.yaml")
        return max(19, int(match[1]))
    installed = Path("/Applications/LocalVault.app/Contents/Info.plist")
    if installed.exists():
        version = plistlib.loads(installed.read_bytes())["CFBundleVersion"]
        if version.isdecimal():
            return max(26, int(version) + 1)
    return 26


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=["macos", "ios"])
    target = parser.parse_args().platform
    root = Path.home() / "Library/Developer/LocalVault/BuildNumbers"
    print(reserve(root, target, minimum_build(target)))
