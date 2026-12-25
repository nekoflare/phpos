use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn compile_and_run(source_text: &str) -> Vec<u8> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-concat-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("concat.php");
    let binary = dir.join("concat");
    fs::write(&source, source_text).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    let stdout = run.stdout;
    fs::remove_dir_all(dir).unwrap();
    stdout
}

#[test]
fn concat_converts_tagged_integer_boolean_and_null_values() {
    let output = compile_and_run(r#"<?php declare(strict_types=1);
echo "i=" . 7 . ",t=" . true . ",f=" . false . ",n=" . null;
echo "|strval=" . strval(false) . "/" . strval(true);
"#);
    assert_eq!(output, b"i=7,t=1,f=,n=|strval=/1");
}

#[test]
fn concat_formats_float_values() {
    let output = compile_and_run(r#"<?php declare(strict_types=1);
echo "float=" . 2.5;
"#);
    assert_eq!(output, b"float=2.5");
}

#[test]
fn concat_offset_handles_strings_longer_than_255_bytes() {
    let output = compile_and_run(r#"<?php declare(strict_types=1);
$left = str_repeat("a", 300);
echo $left . "b";
"#);
    let mut expected = vec![b'a'; 300];
    expected.push(b'b');
    assert_eq!(output, expected);
}
