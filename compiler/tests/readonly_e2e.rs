use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn php_file(contents: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-readonly-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("case.php");
    fs::write(&file, format!("<?php declare(strict_types=1);\n{contents}")).unwrap();
    (dir, file)
}

fn assert_rejected(contents: &str, diagnostic_fragment: &str) {
    let (dir, file) = php_file(contents);
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(!result.status.success(), "readonly violation was accepted: {contents}");
    let diagnostic = String::from_utf8_lossy(&result.stderr).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(diagnostic.contains(diagnostic_fragment), "{diagnostic}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn readonly_property_can_be_initialized_once_in_declaring_constructor() {
    let (dir, file) = php_file(r#"
class Box {
    public readonly int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function read(): int { return $this->value; }
}
function read(Box $box): int { return $box->read(); }
"#);
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn readonly_property_can_be_initialized_in_declaring_or_child_class_scope() {
    let (dir, file) = php_file(r#"
class Base {
    public readonly int $value;
    public function initialize(int $value): void { $this->value = $value; }
}
class Child extends Base {
    public function initializeInherited(int $value): void { $this->value = $value; }
}
"#);
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conditionally_initialized_property_may_be_initialized_later_on_another_path() {
    let (dir, file) = php_file(r#"
class Box {
    public readonly int $value;
    public function __construct(bool $initialize) {
        if ($initialize) { $this->value = 1; }
    }
    public function initializeIfNeeded(): void { $this->value = 2; }
}
"#);
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn clone_hook_may_reinitialize_a_readonly_property_once() {
    let (dir, file) = php_file(r#"
class Box {
    public readonly int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function __clone(): void { $this->value = 2; }
}
"#);
    let result = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn readonly_class_makes_its_instance_properties_readonly() {
    assert_rejected(
        "readonly class Box { public int $value; public function __construct(int $v) { $this->value = $v; } } $box = new Box(1); $box->value = 2;",
        "cannot modify readonly property",
    );
}

#[test]
fn readonly_property_rejects_external_and_obvious_second_writes() {
    assert_rejected(
        "class Box { public readonly int $value; public function __construct(int $v) { $this->value = $v; } } $box = new Box(1); $box->value = 2;",
        "cannot modify readonly property",
    );
    assert_rejected(
        "class Box { public readonly int $value; public function __construct(int $v) { $this->value = $v; } public function change(): void { $this->value = 2; } }",
        "initialized more than once",
    );
}

#[test]
fn readonly_property_rejects_second_constructor_write() {
    assert_rejected(
        "class Box { public readonly int $value; public function __construct() { $this->value = 1; $this->value = 2; } }",
        "initialized more than once",
    );
}

#[test]
fn readonly_property_rejects_obvious_reinitialization_after_conditional_write() {
    assert_rejected(
        "class Box { public readonly int $value; public function __construct(bool $flag) { if ($flag) { $this->value = 1; } $this->value = 2; } }",
        "initialized more than once",
    );
}

#[test]
fn readonly_properties_reject_static_untyped_and_default_declarations() {
    assert_rejected("class Box { public static readonly int $value; }", "cannot be static");
    assert_rejected("readonly class Box { public static int $value; }", "cannot declare static property");
    assert_rejected("readonly class Box { public $value; }", "must have a type");
    assert_rejected("class Box { public readonly int $value = 1; }", "cannot have a default value");
    assert_rejected("readonly class Box { public int $value = 1; }", "cannot have a default value");
}

#[test]
fn final_class_modifier_is_parsed_and_prevents_subclassing() {
    assert_rejected("final class Base {} class Child extends Base {}", "cannot extend final class");
}

#[test]
fn readonly_property_cannot_be_modified_through_array_offset() {
    assert_rejected(
        "class Box { public readonly array $values; public function __construct(): void { $this->values = []; $this->values[0] = 1; } }",
        "cannot modify readonly property",
    );
}
