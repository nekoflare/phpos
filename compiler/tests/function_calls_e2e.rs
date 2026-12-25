use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn dir() -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("aphp-call-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn named_default_method_and_variadic_arguments_execute() {
    let d = dir();
    let php = d.join("calls.php");
    let bin = d.join("calls");
    fs::write(&php, r#"<?php
declare(strict_types=1);
function subtract(int $left, int $right = 2): int { return $left - $right; }
function argument_count(int ...$values): int { return count($values); }
class Numbers {
    public function add(int $left, int $right = 1): int { return $left + $right; }
}
echo subtract(right: 2, left: 9);
echo subtract(9);
$n = new Numbers();
echo $n->add(right: 8, left: 3);
echo argument_count(4, 5, 6);
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"77113");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_duplicate_unknown_missing_and_misordered_arguments() {
    for call in [
        "target(left: 1, left: 2)",
        "target(unknown: 1)",
        "target()",
        "target(left: 1, 2)",
    ] {
        let d = dir();
        let php = d.join("bad.php");
        fs::write(&php, format!("<?php declare(strict_types=1); function target(int $left, int $right): int {{ return $left + $right; }} {call};")).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
        assert!(!check.status.success(), "unexpected acceptance: {call}");
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn first_class_function_reference_and_statically_known_unpack_execute() {
    let d = dir();
    let php = d.join("unpack.php");
    let bin = d.join("unpack");
    fs::write(&php, r#"<?php
declare(strict_types=1);
function subtract(int $left, int $right = 2): int { return $left - $right; }
function argument_count(int ...$values): int { return count($values); }
$callable = subtract(...);
echo $callable(9, 2);
echo subtract(...[9, 2]);
echo subtract(...["right" => 2, "left" => 9]);
echo subtract(...["left" => 9]);
echo argument_count(...[4, 5, 6]);
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"77773");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_dynamically_unknown_argument_unpack() {
    let d = dir();
    let php = d.join("dynamic_unpack.php");
    fs::write(&php, "<?php declare(strict_types=1); function target(int $x): int { return $x; } function main(): int { $values = [1]; return target(...$values); }").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("statically known array literal"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_first_class_references_that_escape_static_resolution() {
    let d = dir();
    let php = d.join("escaping_callable.php");
    fs::write(&php, "<?php declare(strict_types=1); function target(int $x): int { return $x; } echo target(...);").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("first-class callable"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn validates_calls_through_statically_resolved_callable_variables() {
    let d = dir();
    let php = d.join("bad_callable_call.php");
    fs::write(&php, "<?php declare(strict_types=1); function target(int $x): int { return $x; } $callable = target(...); $callable('wrong');").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success());
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(stderr.contains("has type string") && stderr.contains("int"), "{stderr}");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn arrow_and_closure_value_captures_execute() {
    let d = dir();
    let php = d.join("closures.php");
    let bin = d.join("closures");
    fs::write(&php, r#"<?php
declare(strict_types=1);
$base = 10;
$arrow = static fn(int $n): int => $base + $n;
echo $arrow(2);
$offset = 4;
$closure = fn(int $n): int => $offset + $n;
$offset = 90;
echo $closure(3);
$block = function(int $n) use ($offset): int { return $offset + $n; };
echo $block(2);
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"12792");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn statically_checks_typed_arrow_calls() {
    let d = dir();
    let php = d.join("bad_closure_call.php");
    fs::write(&php, "<?php declare(strict_types=1); $f = fn(int $n): int => $n; $f('wrong');").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success(), "typed closure call unexpectedly accepted");
    assert!(String::from_utf8_lossy(&check.stderr).contains("expected int"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_this_inside_static_arrow() {
    let d = dir();
    let php = d.join("static_arrow_this.php");
    let bin = d.join("static_arrow_this");
    fs::write(&php, "<?php declare(strict_types=1); class C { public function make(): int { $f = static fn(): int => $this->value; return 1; } }").unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(!compile.status.success(), "static arrow unexpectedly accepted $this");
    assert!(String::from_utf8_lossy(&compile.stderr).contains("static arrow functions cannot use `$this`"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn first_class_instance_and_static_method_callables_execute() {
    let d = dir();
    let php = d.join("method_callables.php");
    let bin = d.join("method_callables");
    fs::write(&php, r#"<?php
declare(strict_types=1);
class Numbers {
    public function add(int $a, int $b = 1): int { return $a + $b; }
    public static function twice(int $value): int { return $value * 2; }
}
$numbers = new Numbers();
$add = $numbers->add(...);
echo $add(3, 4);
$twice = Numbers::twice(...);
echo $twice(5);
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"710");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_invalid_first_class_method_callable_targets() {
    for source in [
        "class C { public function run(int $x): int { return $x; } } C::run(...);",
        "class C { public static function run(int $x): int { return $x; } } $c = new C(); $c->run(...);",
        "class C { public function run(int $x): int { return $x; } } $c = new C(); $call = $c->missing(...);",
    ] {
        let d = dir();
        let php = d.join("bad_method_callable.php");
        fs::write(&php, format!("<?php declare(strict_types=1); {source}")).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
        assert!(!check.status.success(), "unexpected acceptance: {source}");
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn statically_checks_arguments_through_first_class_method_callables() {
    let d = dir();
    let php = d.join("bad_method_callable_arg.php");
    fs::write(&php, "<?php declare(strict_types=1); class C { public function run(int $x): int { return $x; } } $c = new C(); $call = $c->run(...); $call('bad');").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("expected int"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn by_reference_function_arguments_mutate_the_callers_local() {
    let d = dir();
    let php = d.join("by_reference.php");
    let bin = d.join("by_reference");
    fs::write(&php, r#"<?php
declare(strict_types=1);
function adjust(int &$value, int $amount = 1): void { $value = $value + $amount; }
function mixedArgs(int $copy, int &$shared): void { $copy = 99; $shared = 12; }
function defaultReference(int &$value = 2): int { $value = $value + 1; return $value; }
$number = 4;
$other = 7;
adjust(amount: 3, value: $number);
mixedArgs(1, $other);
echo $number;
echo $other;
echo defaultReference();
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"7123");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_non_lvalues_for_by_reference_function_parameters() {
    for argument in ["1", "$x + 1", "new C()"] {
        let d = dir();
        let php = d.join("bad_by_reference.php");
        fs::write(&php, format!("<?php declare(strict_types=1); class C {{}} function mutate(int &$value): void {{ $value = 4; }} $x = 1; mutate({argument});")).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
        assert!(!check.status.success(), "non-lvalue was accepted: {argument}");
        assert!(String::from_utf8_lossy(&check.stderr).contains("by-reference argument"));
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn preserves_typed_checks_for_by_reference_arguments() {
    let d = dir();
    let php = d.join("bad_by_reference_type.php");
    fs::write(&php, "<?php declare(strict_types=1); function mutate(int &$value): void { $value = 4; } $x = 'wrong'; mutate($x);").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
    assert!(!check.status.success());
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(stderr.contains("has type string") && stderr.contains("int"), "{stderr}");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_by_reference_variadic_parameters() {
    let source = "function mutate(...&$values): void {} $x = 0; mutate($x);";
    let diagnostic = "by-reference variadic parameters are not supported";
        let d = dir();
        let php = d.join("unsupported_by_reference.php");
        fs::write(&php, format!("<?php declare(strict_types=1); {source}")).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
        assert!(!check.status.success(), "unsupported by-reference variadic was accepted: {source}");
        assert!(String::from_utf8_lossy(&check.stderr).contains(diagnostic), "{}", String::from_utf8_lossy(&check.stderr));
        fs::remove_dir_all(d).unwrap();
}

#[test]
fn by_reference_method_static_and_constructor_arguments_mutate_callers() {
    let d = dir();
    let php = d.join("by_reference_methods.php");
    let bin = d.join("by_reference_methods");
    fs::write(&php, r#"<?php
declare(strict_types=1);
class RefOps {
    public function adjust(int &$value, int $amount = 1): void { $value = $value + $amount; }
    public static function replace(int &$value, int $next): void { $value = $next; }
}
class Holder { public function __construct(int &$value) { $value = $value + 6; } }
$ops = new RefOps();
$number = 2;
$ops->adjust(amount: 3, value: $number);
RefOps::replace(next: 8, value: $number);
$held = 4;
$holder = new Holder(value: $held);
echo $number;
echo $held;
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"810");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn rejects_non_lvalues_for_by_reference_method_static_and_constructor_arguments() {
    for source in [
        "class C { public function mutate(int &$x): void { $x = 1; } } $c = new C(); $x = 0; $c->mutate($x + 1);",
        "class C { public static function mutate(int &$x): void { $x = 1; } } C::mutate(0);",
        "class C { public function __construct(int &$x) {} } $c = new C(1);",
    ] {
        let d = dir();
        let php = d.join("bad_method_by_reference.php");
        fs::write(&php, format!("<?php declare(strict_types=1); {source}")).unwrap();
        let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&php).output().unwrap();
        assert!(!check.status.success(), "non-lvalue by-reference argument was accepted: {source}");
        assert!(String::from_utf8_lossy(&check.stderr).contains("by-reference argument"), "{}", String::from_utf8_lossy(&check.stderr));
        fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn by_reference_closure_captures_share_outer_local_across_calls() {
    let d = dir();
    let php = d.join("by_reference_closure.php");
    let bin = d.join("by_reference_closure");
    fs::write(&php, r#"<?php
declare(strict_types=1);
function increment(int &$value): void { $value = $value + 1; }
$value = 2;
$closure = function() use (&$value): void { $value = $value + 1; };
$closure();
echo $value;
$closure();
echo $value;
$nested = function() use (&$value): void { increment($value); };
$nested();
echo $value;
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"345");
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn diagnoses_unsupported_by_reference_closure_capture_lvalues() {
    let d = dir();
    let php = d.join("bad_by_reference_capture.php");
    let bin = d.join("bad_by_reference_capture");
    fs::write(&php, "<?php declare(strict_types=1); class C { public function make(): int { $f = function() use (&$this): int { return 1; }; return 1; } }").unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(!compile.status.success());
    assert!(String::from_utf8_lossy(&compile.stderr).contains("by-reference closure capture `$this` must be an existing local variable"));
    fs::remove_dir_all(d).unwrap();
}

#[test]
fn typed_php_values_keep_the_tagged_abi_across_locals_and_calls() {
    let d = dir();
    let php = d.join("typed_value_abi.php");
    let bin = d.join("typed_value_abi");
    fs::write(&php, r#"<?php
declare(strict_types=1);
function stringIdentity(string $value): string { return $value; }
function boolIdentity(bool $value): bool { return $value; }
function arrayIdentity(array $value): array { return $value; }
function objectIdentity(object $value): object { return $value; }
class Marker {}
$text = stringIdentity("é");
echo strlen($text), "|", ($text === "é"), "|";
echo boolIdentity(true), "|", boolIdentity(false), "|";
echo count(arrayIdentity([1, 2])), "|";
echo objectIdentity(new Marker());
"#).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("compile").arg(&php).arg("--output").arg(&bin).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&bin).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"2|1|1||2|Object");
    fs::remove_dir_all(d).unwrap();
}
