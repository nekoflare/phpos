use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn namespace_class_import_alias_compiles_and_runs() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-ns-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("namespaces.php");
    let binary = dir.join("namespaces");
    fs::write(
        &source,
        r#"<?php
declare(strict_types=1);
namespace Library\Sub {
    function answer(): int { return 8; }
    class Value {
        public function get(): int { return 7; }
    }
    echo answer(), "|", strlen("hey"), "|";
}
namespace {
    use Library\Sub\{Value as ImportedValue};
    use function Library\Sub\{answer as answerFromLibrary};
    $value = new ImportedValue();
    echo $value->get(), "|", answerFromLibrary();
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
    assert_eq!(run.stdout, b"8|3|7|8");
    fs::remove_dir_all(dir).expect("remove test directory");
}
