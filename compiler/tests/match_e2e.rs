use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-match-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn compile_and_run(source_text: &str) -> std::process::Output {
    let dir = temp_dir();
    let source = dir.join("match.php");
    let binary = dir.join("match");
    fs::write(&source, source_text).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary)
        .output().expect("run compiler");
    assert!(compile.status.success(), "compile failed: {}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().expect("run compiled program");
    fs::remove_dir_all(dir).unwrap();
    run
}

#[test]
fn match_uses_strict_comparison_and_selects_expression_value() {
    let run = compile_and_run(r#"<?php declare(strict_types=1);
$value = 1;
$result = match ($value) {
    "1" => "string",
    true => "bool",
    1 => "int",
    default => "other",
};
echo $result;
"#);
    assert!(run.status.success(), "program failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(run.stdout, b"int");
}

#[test]
fn match_distinguishes_float_from_integer_and_matches_float_values() {
    let run = compile_and_run(r#"<?php declare(strict_types=1);
$integer = match (1.0) {
    1 => "int",
    1.0 => "float",
    default => "other",
};
$string = match ("1") {
    1 => "int",
    "1" => "string",
    default => "other",
};
echo $integer . ":" . $string;
"#);
    assert!(run.status.success(), "program failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(run.stdout, b"float:string");
}

#[test]
fn match_supports_multiple_conditions_and_default_before_later_cases() {
    let run = compile_and_run(r#"<?php declare(strict_types=1);
$first = match (2) {
    default => "fallback",
    0, 1, 2 => "grouped",
};
$second = match (9) {
    1, 2 => "wrong",
    default => "fallback",
};
echo $first . ":" . $second;
"#);
    assert!(run.status.success(), "program failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(run.stdout, b"grouped:fallback");
}

#[test]
fn unmatched_match_throws_unhandled_match_error() {
    let run = compile_and_run(r#"<?php declare(strict_types=1);
try {
    match (9) { 1 => "one" };
    echo "missed";
} catch (UnhandledMatchError $error) {
    echo "caught";
}
"#);
    assert!(run.status.success(), "program failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(run.stdout, b"caught");
}

#[test]
fn parser_rejects_empty_and_duplicate_default_arms() {
    for source_text in [
        "<?php declare(strict_types=1); $x = match (1) {};",
        "<?php declare(strict_types=1); $x = match (1) { default => 0, default => 1 };",
    ] {
        let dir = temp_dir();
        let source = dir.join("invalid.php");
        fs::write(&source, source_text).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp"))
            .arg("check").arg(&source).output().expect("run checker");
        assert!(!check.status.success(), "invalid match unexpectedly passed: {source_text}");
        fs::remove_dir_all(dir).unwrap();
    }
}

