use std::process::Command;
#[test]
fn demo_explicitly_does_not_join() {
    let out = Command::new(env!("CARGO_BIN_EXE_compat-inspect"))
        .arg("common-demo")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("NOT joined"));
}
#[test]
fn fixture_inspection() {
    let out = Command::new(env!("CARGO_BIN_EXE_compat-inspect"))
        .args([
            "frozen",
            concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/frozen-items.bin"),
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout)
        .unwrap()
        .contains("demo:items"));
}
#[test]
fn bad_usage_has_nonzero_exit() {
    let out = Command::new(env!("CARGO_BIN_EXE_compat-inspect"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}
#[test]
fn launcher_profile_inspection_valid_and_invalid() {
    let dir = std::env::temp_dir().join(format!("compat-inspect-launcher-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let valid_path = dir.join("valid.profile");
    let invalid_path = dir.join("invalid.profile");
    let valid_text = format!(
        "minecraft=1.21.1\nprotocol=767\nneoforge=21.1.248\npack_sha256={}\nadapter=demo:mod\n",
        "ab".repeat(32)
    );
    std::fs::write(&valid_path, valid_text).unwrap();
    let ok = Command::new(env!("CARGO_BIN_EXE_compat-inspect"))
        .args(["launcher-profile", valid_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(ok.status.success());
    let stdout = String::from_utf8(ok.stdout).unwrap();
    assert!(stdout.contains("neoforge=21.1.248"));
    assert!(stdout.contains("pack_sha256_prefix=abababababababab"));
    assert!(stdout.contains("transfer=refuse"));
    assert!(stdout.contains("split_opt_in=false"));
    assert!(stdout.contains("NOT joined; production finish refusals remain"));

    std::fs::write(
        &invalid_path,
        format!(
            "minecraft=1.21.1\nprotocol=767\nneoforge=21.1.249\npack_sha256={}\n",
            "ab".repeat(32)
        ),
    )
    .unwrap();
    let bad = Command::new(env!("CARGO_BIN_EXE_compat-inspect"))
        .args(["launcher-profile", invalid_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}
