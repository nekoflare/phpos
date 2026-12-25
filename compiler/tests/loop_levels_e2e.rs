use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn numeric_break_and_continue_target_outer_loops() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-loop-levels-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("levels.php");
    let binary = dir.join("levels");
    fs::write(
        &source,
        r#"<?php declare(strict_types=1);
fn main(): void {
    $i = 0; $j = 0;
    while ($i < 3) {
        $i = $i + 1; $j = 0;
        while ($j < 3) { $j = $j + 1; break 2; }
    }
    echo $i, "|", $j, ";";

    $i = 0; $j = 0;
    while ($i < 2) {
        $i = $i + 1; $j = 0;
        while ($j < 3) { $j = $j + 1; continue 2; }
    }
    echo $i, "|", $j;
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
    assert_eq!(run.stdout, b"1|1;2|1");
    fs::remove_dir_all(dir).expect("remove test directory");
}
