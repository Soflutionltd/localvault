"""Run after flutter pub get, before xcodebuild. Never edit the shared pub cache."""
from pathlib import Path
import shutil
import tempfile

packages = Path(__file__).parent / "Flutter/ephemeral/Packages"
manifest = packages / "FlutterGeneratedPluginSwiftPackage/Package.swift"
plugins = packages / ".packages"
upstream = plugins / "mobile_scanner-7.5.1"
local = plugins / "mobile_scanner-localvault-7.5.1"
contents = manifest.read_text()
if not upstream.is_symlink() or not any(
    f'"../.packages/{folder.name}"' in contents for folder in (upstream, local)
):
    raise RuntimeError("Review the scanner texture bridge for the resolved plugin version")

# A public FlutterTexture exposes a CVPixelBufferRef with an invalid ObjC ownership
# qualifier in Swift's generated header. Only Flutter's registry needs this method.
relative = Path("Sources/mobile_scanner/MobileScannerPlugin.swift")
source = (upstream / relative).read_text()
edits = [
    ("FlutterStreamHandler, FlutterTexture,", "FlutterStreamHandler,"),
    ("    // FlutterTexture\n    public func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {\n"
     "        guard let buffer = latestBuffer else {\n"
     "            return nil\n        }\n\n"
     "        return Unmanaged<CVPixelBuffer>.passRetained(buffer)\n    }",
     """    private final class CameraTexture: NSObject, FlutterTexture {
        weak var owner: MobileScannerPlugin?

        init(_ owner: MobileScannerPlugin) {
            self.owner = owner
            super.init()
        }

        func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
            guard let buffer = owner?.latestBuffer else { return nil }
            return Unmanaged.passRetained(buffer)
        }
    }

    private lazy var cameraTexture = CameraTexture(self)"""),
    ("registry.register(self)", "registry.register(cameraTexture)"),
]
for before, after in edits:
    if source.count(before) != 1:
        raise RuntimeError("Unexpected scanner source, review the texture bridge")
    source = source.replace(before, after)
if not local.exists():
    with tempfile.TemporaryDirectory(dir=plugins) as staging:
        copy = Path(staging) / "scanner"
        shutil.copytree(upstream, copy, ignore=shutil.ignore_patterns(".swiftpm", ".build"))
        (copy / relative).write_text(source)
        copy.rename(local)
if local.is_symlink() or (local / relative).read_text() != source:
    raise RuntimeError("Unexpected local scanner package, regenerate Flutter ephemeral files")
manifest.write_text(contents.replace(f'/{upstream.name}"', f'/{local.name}"'))
