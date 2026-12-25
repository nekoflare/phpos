use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn compile_run(source_text: &str) -> Vec<u8> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-e2e-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("arrays.php");
    let binary = dir.join("arrays");
    fs::write(&source, source_text).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&source).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "{run:?}");
    fs::remove_dir_all(dir).unwrap();
    run.stdout
}

#[test]
fn associative_and_sparse_integer_keys_are_preserved() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$items = ["name" => "Ada", 7 => "seven", "01" => "leading", "appended"];
echo $items["name"], "|", $items[7], "|", $items["01"], "|", $items[8], "|";
echo array_key_exists("name", $items), array_key_exists("7", $items), array_key_exists(0, $items), "|";
echo array_search("seven", $items);
"#);
    // PHP echo renders false as an empty string.
    assert_eq!(output, b"Ada|seven|leading|appended|11|7");
}

#[test]
fn mutating_an_array_copy_uses_copy_on_write() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$original = [10, 20];
$copy = $original;
$copy[0] = 99;
$copy[3] = 40;
echo $original[0], "|", $copy[0], "|", $original[3] ?? "missing", "|", $copy[3];
"#);
    assert_eq!(output, b"10|99|missing|40");
}

#[test]
fn boolean_null_and_float_keys_follow_php_key_coercion() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$items = [true => "true", false => "false", null => "null", 2.8 => "float"];
echo $items[1], "|", $items[0], "|", $items[""], "|", $items[2];
"#);
    assert_eq!(output, b"true|false|null|float");
}

#[test]
fn nested_array_mutation_does_not_change_the_original_copy() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$original = ["child" => [10, 20]];
$copy = $original;
$copy["child"][0] = 99;
echo $original["child"][0], "|", $copy["child"][0];
"#);
    assert_eq!(output, b"10|99");
}

#[test]
fn nested_children_survive_copying_array_results_and_parent_cleanup() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function nested_values(): array {
    $child = [11, 22];
    return ["child" => $child];
}
$values = array_values(nested_values());
$reversed = array_reverse($values);
$sliced = array_slice($reversed, 0, 1);
echo $values[0][0], "|", $reversed[0][1], "|", $sliced[0][0];
"#);
    assert_eq!(output, b"11|22|11");
}

#[test]
fn extracted_array_string_survives_replacing_its_parent_slot() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function extract_then_replace() {
    $items = ["payload" . "-kept"];
    $child = $items[0];
    $items[0] = "replacement";
    return $child;
}
echo extract_then_replace();
"#);
    assert_eq!(output, b"payload-kept");
}

#[test]
fn returning_an_extracted_array_keeps_it_alive_after_argument_cleanup() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function child(array $parent) { return $parent["child"]; }
$result = child(["child" => ["kept" . "-alive"]]);
echo $result[0];
"#);
    assert_eq!(output, b"kept-alive");
}

#[test]
fn foreach_value_retains_managed_element_after_source_cleanup() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function last_value() {
    $items = ["first" . "-value", "last" . "-value"];
    foreach ($items as $value) { }
    return $value;
}
echo last_value();
"#);
    assert_eq!(output, b"last-value");
}

#[test]
fn foreach_array_value_remains_live_after_source_cleanup() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function last_child() {
    $items = [[1, 2], [3, 4]];
    foreach ($items as $value) { }
    return $value;
}
$child = last_child();
echo $child[1];
"#);
    assert_eq!(output, b"4");
}

#[test]
fn direct_array_reads_survive_print_and_call_then_release() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function consume($value) { echo "|", $value; }
$items = ["direct" . "-read"];
echo $items[0];
consume($items[0]);
$items[0] = "replacement";
echo "|", $items[0];
"#);
    assert_eq!(output, b"direct-read|direct-read|replacement");
}

#[test]
fn owned_read_argument_stays_alive_when_the_callee_returns_it() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function identity($value) { return $value; }
$items = ["returned" . "-read"];
$child = identity($items[0]);
$items[0] = "replacement";
echo $child;
"#);
    assert_eq!(output, b"returned-read");
}

#[test]
fn array_pop_detaches_shared_array_and_returns_the_removed_value() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$original = [[10, 20], [30, 40]];
$copy = $original;
$popped = array_pop($copy);
echo count($original), "|", count($copy), "|";
echo $original[1][0], "|", $copy[0][1], "|", $popped[0], "|";
$numbers = [50];
echo array_pop($numbers);
"#);
    assert_eq!(output, b"2|1|30|20|30|50");
}

#[test]
fn array_pop_rejects_non_variable_arguments_with_a_diagnostic() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-pop-invalid-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("invalid.php");
    fs::write(&source, "<?php declare(strict_types=1); array_pop([1, 2]);").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!check.status.success());
    assert!(
        String::from_utf8_lossy(&check.stderr).contains("array_pop() requires exactly one array variable argument"),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn array_push_detaches_shared_array_and_returns_the_new_count() {
    let output = compile_run(r#"<?php declare(strict_types=1);
$original = [1, 2];
$copy = $original;
$count = array_push($copy, 3, 4);
echo count($original), "|", count($copy), "|", $count, "|";
echo $original[1], "|", $copy[2], "|", $copy[3];
"#);
    assert_eq!(output, b"2|4|4|2|3|4");
}

#[test]
fn array_push_requires_a_variable_for_its_by_reference_array() {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-array-push-invalid-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("invalid.php");
    fs::write(&source, "<?php declare(strict_types=1); array_push([1], 2);").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!check.status.success());
    assert!(
        String::from_utf8_lossy(&check.stderr).contains("array_push() requires an array variable as its first argument"),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn managed_and_static_strings_survive_in_returned_array_keys_and_values() {
    let output = compile_run(r#"<?php declare(strict_types=1);
function make_strings(): array {
    $key = "dynamic-" . "key";
    $value = "dynamic-" . "value";
    return [$key => $value, "static-key" => "static-value"];
}
$strings = make_strings();
echo $strings["dynamic-key"], "|", $strings["static-key"];
"#);
    assert_eq!(output, b"dynamic-value|static-value");
}

#[test]
fn object_stays_managed_when_its_local_is_held_by_a_returned_array() {
    let output = compile_run(r#"<?php declare(strict_types=1);
class Item {}
function make_items(): array {
    $item = new Item();
    return [$item];
}
$items = make_items();
echo $items[0];
"#);
    assert_eq!(output, b"Object");
}
