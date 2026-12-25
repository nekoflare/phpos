use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn run_source(source_text: &str) -> (std::process::Output, std::path::PathBuf) {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-trait-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("traits.php");
    let binary = dir.join("traits");
    fs::write(&source, source_text).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary)
        .output().expect("run compiler");
    (compile, dir)
}

#[test]
fn insteadof_selects_provider_and_alias_keeps_loser_method() {
    let (compile, dir) = run_source(r#"<?php
declare(strict_types=1);
trait First { public function value(): int { return 1; } }
trait Second { public function value(): int { return 2; } }
class Combined {
    use First, Second {
        First::value insteadof Second;
        Second::value as otherValue;
    }
}
$item = new Combined();
echo $item->value(), "|", $item->otherValue();
"#);
    assert!(compile.status.success(), "compiler failed: {}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(dir.join("traits")).output().expect("run compiled program");
    assert!(run.status.success(), "program failed: {run:?}");
    assert_eq!(run.stdout, b"1|2");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unresolved_trait_method_conflict_is_a_compile_error() {
    let (compile, dir) = run_source(r#"<?php
declare(strict_types=1);
trait First { public function value(): int { return 1; } }
trait Second { public function value(): int { return 2; } }
class Broken { use First, Second; }
"#);
    assert!(!compile.status.success());
    let stderr = String::from_utf8_lossy(&compile.stderr);
    assert!(stderr.contains("unresolved trait method conflict"), "{stderr}");
    fs::remove_dir_all(dir).unwrap();
}
