use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-goto-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    dir
}

#[test]
fn forward_and_backward_gotos_execute_in_function_scope() {
    let dir = temp_dir();
    let source = dir.join("labels.php");
    let binary = dir.join("labels");
    fs::write(
        &source,
        r#"<?php declare(strict_types=1);
goto forward;
echo "wrong";
forward: echo "T";
fn helper(): void { forward: echo "H"; }
fn main(): void {
    goto forward;
    echo "wrong";
forward:
    echo "F";
    $i = 0;
backward:
    $i = $i + 1;
    if ($i < 3) { goto backward; }
    echo $i;
}
"#,
    )
    .expect("write source");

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
    assert_eq!(run.stdout, b"TF3");
    fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn duplicate_and_undefined_labels_are_compile_errors() {
    for (file, source) in [
        ("duplicate.php", "<?php declare(strict_types=1); fn main(): void { same: echo 1; same: echo 2; }"),
        ("undefined.php", "<?php declare(strict_types=1); fn main(): void { goto absent; }"),
        ("duplicate_top.php", "<?php declare(strict_types=1); same: echo 1; same: echo 2;"),
        ("undefined_top.php", "<?php declare(strict_types=1); goto absent;"),
    ] {
        let dir = temp_dir();
        let source_path = dir.join(file);
        fs::write(&source_path, source).expect("write invalid source");
        let result = Command::new(env!("CARGO_BIN_EXE_aphp"))
            .arg("compile")
            .arg(&source_path)
            .arg("--output")
            .arg(dir.join("invalid"))
            .output()
            .expect("run compiler");
        assert!(!result.status.success(), "invalid labels unexpectedly compiled: {source}");
        fs::remove_dir_all(dir).expect("remove test directory");
    }
}
