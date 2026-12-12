//! Compiles the shared Swift AutoFill store and its C bridge into a static library on macOS.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=swift/Bridge.swift");
    println!("cargo:rerun-if-changed=swift/System.swift");
    let store = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/macos-autofill/Shared/MacAutofillStore.swift");
    println!("cargo:rerun-if-changed={}", store.display());

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH")
        .expect("target arch")
        .as_str()
    {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported macOS architecture: {other}"),
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let sdk = tool_output("xcrun", &["--sdk", "macosx", "--show-sdk-path"]);
    let swiftc = tool_output("xcrun", &["--find", "swiftc"]);

    let status = Command::new(&swiftc)
        .args([
            "-emit-library",
            "-static",
            "-parse-as-library",
            "-O",
            "-whole-module-optimization",
        ])
        .args(["-module-name", "LocalVaultAutofillBridge"])
        .args(["-target", &format!("{arch}-apple-macos12.0")])
        .args(["-sdk", &sdk])
        .arg(&store)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("swift/Bridge.swift"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("swift/System.swift"))
        .arg("-o")
        .arg(out_dir.join("libLocalVaultAutofillBridge.a"))
        .status()
        .expect("run swiftc");
    assert!(
        status.success(),
        "swiftc failed to build the AutoFill bridge"
    );

    let toolchain_lib = Path::new(&swiftc)
        .parent()
        .and_then(Path::parent)
        .expect("toolchain root")
        .join("lib/swift/macosx");
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo:rustc-link-search=native={}", toolchain_lib.display());
    println!("cargo:rustc-link-lib=static=LocalVaultAutofillBridge");
    for framework in [
        "AppKit",
        "AuthenticationServices",
        "CryptoKit",
        "IOKit",
        "ServiceManagement",
        "Security",
        "Foundation",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn tool_output(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output().expect(program);
    assert!(output.status.success(), "{program} {args:?} failed");
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}
