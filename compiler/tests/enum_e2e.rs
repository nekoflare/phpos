use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn php_file(contents: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-enum-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("enum.php");
    fs::write(&file, format!("<?php declare(strict_types=1);\n{contents}")).unwrap();
    (dir, file)
}

fn compile_and_run(contents: &str) -> Vec<u8> {
    let (dir, file) = php_file(contents);
    let binary = dir.join("enum");
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&file).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    let stdout = run.stdout;
    fs::remove_dir_all(dir).unwrap();
    stdout
}

fn assert_rejected(contents: &str, fragment: &str) {
    let (dir, file) = php_file(contents);
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&file).output().unwrap();
    assert!(!check.status.success(), "invalid enum program was accepted: {contents}");
    let diagnostic = String::from_utf8_lossy(&check.stderr);
    assert!(diagnostic.contains(fragment), "{diagnostic}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unit_enum_cases_are_singletons_and_cases_returns_the_cases() {
    let output = compile_and_run(r#"
enum Direction { case North; case South; }
$north = Direction::North;
$same = Direction::North;
$all = Direction::cases();
echo $north->name;
if ($north === $same) { echo "|same"; }
echo "|" . count($all);
if ($all[0] === $north) { echo "|cases-singleton"; }
"#);
    assert_eq!(output, b"North|same|2|cases-singleton");
}

#[test]
fn enum_cases_are_case_sensitive_and_distinct() {
    let output = compile_and_run(r#"
enum Letter { case Foo; case foo; }
echo Letter::Foo->name . "|" . Letter::foo->name;
if (Letter::Foo !== Letter::foo) { echo "|distinct"; }
"#);
    assert_eq!(output, b"Foo|foo|distinct");
}

#[test]
fn backed_enum_cases_expose_name_and_value_and_support_from_tryfrom() {
    let output = compile_and_run(r#"
enum Status: string { case Draft = "draft"; case Published = "published"; }
$published = Status::from("published");
$draft = Status::tryFrom("draft");
$missing = Status::tryFrom("missing");
$all = Status::cases();
echo $published->name . ":" . $published->value;
if ($published === Status::Published) { echo "|singleton"; }
echo "|" . $draft->name . ":" . $draft->value;
if ($missing === null) { echo "|null"; }
echo "|" . count($all);
"#);
    assert_eq!(output, b"Published:published|singleton|Draft:draft|null|2");
}

#[test]
fn from_throws_value_error_when_backing_value_has_no_case() {
    let output = compile_and_run(r#"
enum Code: int { case Ok = 200; }
try { Code::from(404); }
catch (ValueError $error) { echo "value-error"; }
"#);
    assert_eq!(output, b"value-error");
}

#[test]
fn integer_backed_enum_from_and_tryfrom_match_integer_cases() {
    let output = compile_and_run(r#"
enum Code: int { case Ok = 200; case Missing = 404; }
$code = Code::from(200);
$missing = Code::tryFrom(404);
echo $code->name . ":" . $code->value;
if ($missing === Code::Missing) { echo "|canonical"; }
"#);
    assert_eq!(output, b"Ok:200|canonical");
}

#[test]
fn from_and_tryfrom_throw_typeerror_for_wrong_input_types() {
    let output = compile_and_run(r#"
enum Code: int { case Ok = 200; }
function check_from(mixed $value): void {
    try { Code::from($value); }
    catch (TypeError $error) { echo "|from-type"; }
}
function check_try_from(mixed $value): void {
    try { Code::tryFrom($value); }
    catch (TypeError $error) { echo "|try-type"; }
}
check_from("200");
check_try_from("200");
"#);
    assert_eq!(output, b"|from-type|try-type");
}

#[test]
fn enums_implicitly_implement_unit_and_backed_interfaces() {
    let output = compile_and_run(r#"
enum Plain { case First; }
enum Number: int { case One = 1; }
function unit_case(UnitEnum $case): string { return $case->name; }
function backed_case(BackedEnum $case): string { return $case->name; }
echo unit_case(Plain::First) . "|" . backed_case(Number::One);
"#);
    assert_eq!(output, b"First|One");
}

#[test]
fn enum_can_implement_and_execute_an_interface_method() {
    let output = compile_and_run(r#"
interface Labelled { public function label(): string; }
enum Direction implements Labelled {
    case North;
    public function label(): string { return $this->name . "!"; }
}
$direction = Direction::North;
echo $direction->label();
"#);
    assert_eq!(output, b"North!");
}

#[test]
fn enum_interface_implementation_resolves_namespace_aliases() {
    let output = compile_and_run(r#"
namespace Contracts { interface Label { public function text(): string; } }
namespace App {
    use Contracts\Label as LabelInterface;
    enum State implements LabelInterface {
        case Ready;
        public function text(): string { return $this->name; }
    }
    echo State::Ready->text();
}
"#);
    assert_eq!(output, b"Ready");
}

#[test]
fn rejects_invalid_backed_and_unit_case_declarations() {
    assert_rejected("enum E: int { case Missing; }", "must have a value");
    assert_rejected("enum E { case HasValue = 1; }", "cannot have a backing value");
    assert_rejected("enum E: string { case A = 'same'; case B = 'same'; }", "duplicate backing value");
    assert_rejected("enum E: int { case Wrong = 'one'; }", "must be int");
    assert_rejected("enum E { case A; function __construct(): void {} }", "cannot declare a constructor or destructor");
}

#[test]
fn rejects_enum_helper_misuse_and_case_property_mutation() {
    assert_rejected("enum E { case A; } E::cases(1);", "expects no arguments");
    assert_rejected("enum E { case A; } E::from(1);", "only available on backed enums");
    assert_rejected("enum E: int { case A = 1; } E::from();", "expects exactly one argument");
    assert_rejected("enum E { case A; } $a = E::A; $a->name = 'B';", "cannot modify readonly property");
    assert_rejected("enum E { case A; function rename(): void { $this->name = 'B'; } }", "cannot modify readonly case properties");
    assert_rejected("enum E { case A; } function f(E $case): void { echo $case->value; }", "has no property '$value'");
}
