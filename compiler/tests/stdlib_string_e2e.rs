use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn strrev_reverses_bytes_and_returns_a_string() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-strrev-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("strrev.php");
    let binary = dir.join("strrev");
    fs::write(&source, r#"<?php declare(strict_types=1);
$value = "aPHP";
echo strrev($value), "|", strrev(strrev($value)), "|", strrev("é"), "|", strrev('é');
"#).unwrap();

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary)
        .output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"PHPa|aPHP|\xa9\xc3|\xa9\xc3");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn heredoc_and_nowdoc_preserve_utf8_bytes() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-utf8-string-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("strings.php");
    let binary = dir.join("strings");
    fs::write(&source, r#"<?php declare(strict_types=1);
$heredoc = <<<EOT
é
EOT
;
$nowdoc = <<<'EOT'
é
EOT
;
$literal = "é";
echo strlen("é"), "|", strlen($literal), "|", strlen($heredoc), "|", strlen($nowdoc), "|", $heredoc, "|", $nowdoc;
"#).unwrap();

    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary)
        .output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, "2|2|2|2|é|é".as_bytes());
    fs::remove_dir_all(dir).unwrap();
}
