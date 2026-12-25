use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn array_search_distinguishes_index_zero_from_not_found() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-search-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("search.php");
    let binary = dir.join("search");
    fs::write(
        &source,
        "<?php declare(strict_types=1); echo array_search(10, [10, 20]); echo '|'; echo array_search(30, [10, 20]);",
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
    assert_eq!(run.stdout, b"0|");
    fs::remove_dir_all(dir).expect("remove test directory");
}
