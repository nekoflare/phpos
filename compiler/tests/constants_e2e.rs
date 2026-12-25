use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn global_and_imported_namespaced_constants_execute() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-constants-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("constants.php");
    let binary = dir.join("constants");
    fs::write(
        &source,
        r#"<?php
declare(strict_types=1);
namespace Library {
    const ANSWER = 37;
}
namespace {
    use const Library\ANSWER as IMPORTED_ANSWER;
    const GLOBAL_VALUE = 5;
    echo GLOBAL_VALUE, "|", IMPORTED_ANSWER;
}
"#,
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
    let run = Command::new(&binary).output().expect("run compiled program");
    assert!(run.status.success(), "compiled program failed: {run:?}");
    assert_eq!(run.stdout, b"5|37");
    fs::remove_dir_all(dir).expect("remove test directory");
}
