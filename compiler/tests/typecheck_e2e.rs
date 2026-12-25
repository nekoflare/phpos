use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn php_file(contents: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-types-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("case.php");
    fs::write(&file, format!("<?php declare(strict_types=1);\n{contents}")).unwrap();
    (dir, file)
}

#[test]
fn check_accepts_matching_types() {
    let (dir, file) = php_file("function add(int $a, int $b): int { return $a + $b; }");
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn check_and_compile_reject_typed_argument_mismatch() {
    let (dir, file) = php_file("function take(int $x): int { return $x; } function main(): int { return take('2'); }");
    for command in ["check", "compile"] {
        let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg(command).arg(&file).output().unwrap();
        assert!(!result.status.success(), "{command} unexpectedly accepted a string for int");
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(diagnostic.contains("argument 1"), "{diagnostic}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn match_result_type_combines_all_arm_values() {
    let (dir, file) = php_file(
        "function choose(bool $flag): int|string { return match ($flag) { true => 1, false => 'no' }; }",
    );
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}
