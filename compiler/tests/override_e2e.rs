use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn source_file(contents: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-override-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("override.php");
    fs::write(&file, contents).unwrap();
    (dir, file)
}

#[test]
fn override_attribute_accepts_parent_and_transitive_interface_methods() {
    let (dir, source) = source_file(r#"<?php declare(strict_types=1);
interface RootContract { public function value(): int; }
interface ChildContract extends RootContract {}
class ParentClass { public function label(): string { return "parent"; } }
class ChildClass extends ParentClass implements ChildContract {
    #[Override]
    public function label(): string { return "child"; }
    #[\Override]
    public function value(): int { return 42; }
}
$child = new ChildClass();
echo $child->label() . $child->value();
"#);
    let binary = dir.join("override");
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"child42");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn override_attribute_accepts_a_transitive_interface_method() {
    let (dir, source) = source_file(r#"<?php declare(strict_types=1);
interface RootContract { public function value(): int; }
interface ChildContract extends RootContract {}
class ChildClass implements ChildContract {
    #[\Override]
    public function value(): int { return 42; }
}
echo (new ChildClass())->value();
"#);
    let binary = dir.join("interface_override");
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"42");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn override_attribute_rejects_a_method_without_an_ancestor_declaration() {
    let (dir, source) = source_file(r#"<?php declare(strict_types=1);
class ChildClass {
    #[\Override]
    public function fresh(): int { return 42; }
}
"#);
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&source).output().unwrap();
    assert!(!check.status.success(), "invalid #[Override] unexpectedly passed");
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(diagnostic.contains("#[Override]") && diagnostic.contains("parent"), "{diagnostic}");
    fs::remove_dir_all(dir).unwrap();
}
