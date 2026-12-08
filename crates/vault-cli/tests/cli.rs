use std::process::Command;

#[test]
fn generates_a_password_and_a_totp() {
    let password = Command::new(env!("CARGO_BIN_EXE_vault-cli"))
        .args(["gen-password", "--length", "16"])
        .output()
        .unwrap();
    assert!(password.status.success());
    assert_eq!(String::from_utf8(password.stdout).unwrap().trim().len(), 16);

    let code = Command::new(env!("CARGO_BIN_EXE_vault-cli"))
        .args([
            "totp",
            "--uri",
            "otpauth://totp/Test:alice?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=Test",
        ])
        .output()
        .unwrap();
    assert!(code.status.success(), "{}", String::from_utf8_lossy(&code.stderr));
    assert_eq!(String::from_utf8(code.stdout).unwrap().trim().len(), 6);
}
