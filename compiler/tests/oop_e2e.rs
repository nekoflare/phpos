use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn inherited_constructor_and_method_execute() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-oop-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("inheritance.php");
    let binary = dir.join("inheritance");
    fs::write(&source, r#"<?php
declare(strict_types=1);
class Base {
    public int $value;
    public function __construct(int $value) { $this->value = $value; }
    public function getValue(): int { return $this->value; }
}
class Child extends Base {}
$item = new Child(42);
echo $item->getValue();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"42");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn returned_object_keeps_nested_strings_after_constructor_locals_are_released() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-object-ownership-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("object_ownership.php");
    let binary = dir.join("object_ownership");
    fs::write(&source, r#"<?php declare(strict_types=1);
class Item {
    public array $values;
    public function __construct(array $values) { $this->values = $values; }
    public function first(): mixed { return $this->values[0]; }
}
function make_item(): Item {
    $text = "local-" . "payload";
    $values = [$text];
    return new Item($values);
}
$item = make_item();
echo $item->first();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"local-payload");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn extracted_property_string_survives_replacing_its_parent_property() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-object-property-read-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("property_read.php");
    let binary = dir.join("property_read");
    fs::write(&source, r#"<?php declare(strict_types=1);
class Holder {
    public string $value;
    public function __construct(string $value) { $this->value = $value; }
}
function extract_then_replace(): string {
    $holder = new Holder("property" . "-kept");
    echo $holder->value, "|";
    $child = $holder->value;
    $holder->value = "replacement";
    return $child;
}
echo extract_then_replace();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"property-kept|property-kept");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn returning_an_extracted_property_survives_parent_replacement() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-object-property-return-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("property_return.php");
    let binary = dir.join("property_return");
    fs::write(&source, r#"<?php declare(strict_types=1);
class Holder {
    public string $value;
    public function __construct(string $value) { $this->value = $value; }
}

function child() {
    $holder = new Holder("kept" . "-alive");
    return $holder->value;
}
echo child();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"kept-alive");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn inherited_destructor_runs_once_when_last_local_reference_is_released() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-oop-destructor-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("destructor.php");
    let binary = dir.join("destructor");
    fs::write(&source, r#"<?php declare(strict_types=1);
class Base {
    public string $label;
    public function __construct(string $label) { $this->label = $label; }
    public function __destruct(): void { echo "D" . $this->label; }
}
class Child extends Base {}
function release_one(): void {
    $first = new Child("!");
    $second = $first;
    echo "body";
}
release_one();
echo "end";
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"bodyD!end");
    fs::remove_dir_all(dir).unwrap();
}
