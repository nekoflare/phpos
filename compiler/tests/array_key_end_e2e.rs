use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn array_key_first_and_last_preserve_original_key_types_and_handle_empty_arrays() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-key-end-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("array_keys.php");
    let binary = dir.join("array_keys");
    fs::write(&source, r#"<?php declare(strict_types=1);
$data = ["first-key" => 10, 7 => 20, "last-key" => 30];
echo array_key_first($data), "|", array_key_last($data), "|";
$empty = [];
echo (array_key_first($empty) === null), "|", (array_key_last($empty) === null);
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"first-key|last-key|1|1");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn array_key_first_result_keeps_managed_string_key_alive_after_array_scope() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-key-owned-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("array_key_owned.php");
    let binary = dir.join("array_key_owned");
    fs::write(&source, r#"<?php declare(strict_types=1);
function first_key(): mixed {
    $data = ["managed-key" . "-payload" => 1];
    return array_key_first($data);
}
echo first_key();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"managed-key-payload");
    fs::remove_dir_all(dir).unwrap();
}
