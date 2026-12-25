use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn do_while_executes_body_before_testing_condition() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-do-while-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("once.php");
    let binary = dir.join("once");
    fs::write(&source, "<?php declare(strict_types=1); fn main(): void { do { echo \"once\\n\"; } while (false); }")
        .expect("write PHP source");

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg(&source)
        .arg("--output")
        .arg(&binary)
        .output()
        .expect("run compiler");
    assert!(
        compile.status.success(),
        "compiler failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let run = Command::new(&binary).output().expect("run compiled program");
    assert!(run.status.success(), "compiled program failed: {run:?}");
    assert_eq!(run.stdout, b"once\n");
    fs::remove_dir_all(dir).expect("remove test directory");
}
