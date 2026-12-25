use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn echoes_float_literals_without_reinterpreting_their_bits() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-float-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("float.php");
    let binary = dir.join("float");
    fs::write(&source, "<?php declare(strict_types=1); echo 3.5;").unwrap();

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg(&source)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"3.5");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn echoes_float_returned_from_a_typed_function() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-float-fn-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("float_fn.php");
    let binary = dir.join("float_fn");
    fs::write(
        &source,
        "<?php declare(strict_types=1); function plus_quarter(float $value): float { return $value + 0.25; } echo plus_quarter(3.5);",
    )
    .unwrap();

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg(&source)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"3.75");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn echoes_float_assigned_to_a_local_variable() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-float-local-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("float_local.php");
    let binary = dir.join("float_local");
    fs::write(
        &source,
        "<?php declare(strict_types=1); function local_float(): float { $value = 3.5; return $value; } echo local_float();",
    )
    .unwrap();

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg(&source)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"3.5");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compares_float_arguments_and_prints_boolean_result() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-float-cmp-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("float_cmp.php");
    let binary = dir.join("float_cmp");
    fs::write(
        &source,
        "<?php declare(strict_types=1); function above(float $value): bool { return $value > 3.0; } echo above(3.5);",
    )
    .unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"1");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn integer_division_produces_a_float() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-division-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("division.php");
    let binary = dir.join("division");
    fs::write(&source, "<?php declare(strict_types=1); echo 5 / 2;").unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"2.5");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn float_truthiness_uses_zero_as_false() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-float-truth-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("truth.php");
    let binary = dir.join("truth");
    fs::write(
        &source,
        "<?php declare(strict_types=1); if (0.0) { echo 'bad'; } else { echo 'zero'; } if (-0.5) { echo 'true'; }",
    ).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"zerotrue");
    fs::remove_dir_all(dir).unwrap();
}
