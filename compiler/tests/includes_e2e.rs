use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("aphp-include-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn project_entry_resolves_literal_once_includes_from_source_root() {
    let dir = temp_dir();
    fs::write(
        dir.join("library.php"),
        "<?php declare(strict_types=1); function library_value(): int { return 37; }",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php declare(strict_types=1); require_once 'library.php'; require_once('library.php'); echo library_value();",
    )
    .unwrap();
    let binary = dir.join("program");
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile")
        .arg("--entry")
        .arg(dir.join("main.php"))
        .arg("--src")
        .arg(&dir)
        .arg("--output")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"37");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dynamic_include_paths_are_rejected_during_check() {
    let dir = temp_dir();
    let source = dir.join("dynamic.php");
    fs::write(
        &source,
        "<?php declare(strict_types=1); $path = 'library.php'; include $path;",
    )
    .unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("compile-time string path"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn include_require_and_both_once_forms_expand_relative_files() {
    let dir = temp_dir();
    for (name, function, value) in [
        ("include.php", "included", 1),
        ("require.php", "required", 2),
        ("once.php", "once_loaded", 3),
        ("require_once.php", "required_once", 4),
    ] {
        fs::write(
            dir.join(name),
            format!("<?php declare(strict_types=1); function {function}(): int {{ return {value}; }}"),
        )
        .unwrap();
    }
    let source = dir.join("all.php");
    fs::write(
        &source,
        "<?php declare(strict_types=1); include 'include.php'; require 'require.php'; include_once 'once.php'; include_once 'once.php'; require_once 'require_once.php'; require_once 'require_once.php'; echo included() + required() + once_loaded() + required_once();",
    )
    .unwrap();
    let binary = dir.join("all");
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
    assert_eq!(run.stdout, b"10");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn resolves_string_constant_paths_and_scalar_include_results() {
    let dir = temp_dir();
    fs::create_dir_all(dir.join("parts")).unwrap();
    fs::write(
        dir.join("parts/result.php"),
        "<?php declare(strict_types=1); return 41;",
    )
    .unwrap();
    fs::write(
        dir.join("parts/no_result.php"),
        "<?php declare(strict_types=1);",
    )
    .unwrap();
    fs::write(
        dir.join("parts/once_result.php"),
        "<?php declare(strict_types=1); return 43;",
    )
    .unwrap();
    fs::write(
        dir.join("config.php"),
        "<?php declare(strict_types=1); const PARTS = 'parts';",
    )
    .unwrap();
    let source = dir.join("main.php");
    fs::write(
        &source,
        "<?php declare(strict_types=1); require_once 'config.php'; require_once PARTS . '/result.php'; $value = include 'parts/result.php'; $default = include('parts/no_result.php'); $once = include_once 'parts/once_result.php'; $again = include_once 'parts/once_result.php'; echo $value; echo '|'; echo $default; echo '|'; echo $once; echo '|'; echo $again;",
    )
    .unwrap();
    let binary = dir.join("program");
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
    assert_eq!(run.stdout, b"41|1|43|1");
    fs::remove_dir_all(dir).unwrap();
}
