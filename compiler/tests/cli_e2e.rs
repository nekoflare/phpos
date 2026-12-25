use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

#[test]
fn compiles_and_runs_php_output() {
    let dir = temp_dir();
    let source = dir.join("hello.php");
    let binary = dir.join("hello");
    fs::write(
        &source,
        "<?php declare(strict_types=1); echo \"hello from PHP\\n\";",
    )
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

    let run = Command::new(&binary)
        .output()
        .expect("run compiled program");
    assert!(run.status.success(), "compiled program failed: {run:?}");
    assert_eq!(run.stdout, b"hello from PHP\n");
    fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn check_and_compile_reject_files_without_strict_types() {
    let dir = temp_dir();
    let source = dir.join("loose.php");
    fs::write(&source, "<?php echo 1;").expect("write PHP source");

    let check = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("check")
        .arg(&source)
        .output()
        .expect("run check command");
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("declare(strict_types=1)"));

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg(&source)
        .arg("--output")
        .arg(dir.join("loose"))
        .output()
        .expect("run compile command");
    assert!(!compile.status.success());
    assert!(String::from_utf8_lossy(&compile.stderr).contains("declare(strict_types=1)"));
    fs::remove_dir_all(dir).expect("remove test directory");
}
