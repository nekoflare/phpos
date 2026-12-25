use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn empty_foreach_cleanup_is_safe_and_preserves_existing_value() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-foreach-empty-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("empty_foreach.php");
    let binary = dir.join("empty_foreach");
    fs::write(&source, r#"<?php declare(strict_types=1);
function no_values(): void {
    foreach ([] as $value) {}
}
function preserve_existing(): void {
    $value = "keep" . "-me";
    foreach ([] as $value) {}
    echo $value;
}
no_values();
preserve_existing();
echo "|ok";
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"keep-me|ok");
    fs::remove_dir_all(dir).unwrap();
}
