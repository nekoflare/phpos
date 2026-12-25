use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn compile_run(source_text: &str) -> Vec<u8> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-unset-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("unset.php");
    let binary = dir.join("unset");
    fs::write(&source, source_text).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    fs::remove_dir_all(dir).unwrap();
    run.stdout
}

#[test]
fn unset_releases_an_object_immediately_and_cleanup_does_not_release_it_twice() {
    let output = compile_run(r#"<?php declare(strict_types=1);
class Resource {
    public function __destruct(): void { echo "D"; }
}
function run_unset(): void {
    $value = new Resource();
    echo "A";
    unset($value);
    echo "B";
    unset($value);
}
run_unset();
"#);
    assert_eq!(output, b"ADB");
}

#[test]
fn conditional_unset_still_releases_the_value_when_branch_is_not_taken() {
    let output = compile_run(r#"<?php declare(strict_types=1);
class Resource {
    public function __destruct(): void { echo "D"; }
}
function maybe_unset(bool $remove): void {
    $value = new Resource();
    if ($remove) { unset($value); }
    echo "E";
}
maybe_unset(false);
echo "|";
maybe_unset(true);
"#);
    assert_eq!(output, b"ED|DE");
}

#[test]
fn unset_releases_managed_strings_and_leaves_the_local_null() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$value = "managed" . "-string";
unset($value);
echo $value;
"#);
    assert_eq!(output, b"");
}

#[test]
fn unset_rejects_non_variable_targets_with_a_compile_diagnostic() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-unset-invalid-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("invalid.php");
    fs::write(&source, "<?php declare(strict_types=1); $values = [1]; unset($values[0]);").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&source).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("unset() currently requires one or more simple local variables"));
    fs::remove_dir_all(dir).unwrap();
}
