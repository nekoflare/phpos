use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(prefix: &str) -> std::path::PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn compile_and_run(source: &str, dir: &std::path::Path) -> std::process::Output {
    let php = dir.join("main.php");
    let binary = dir.join("program");
    fs::write(&php, source).unwrap();
    let compile = Command::new(env!("CARGO_BIN_EXE_aphp"))
        .arg("compile").arg(&php).arg("--output").arg(&binary).output().unwrap();
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    Command::new(&binary).output().unwrap()
}

#[test]
fn catch_dispatch_and_finally_cover_normal_and_return_paths() {
    let dir = temp_dir("aphp-exception");
    let run = compile_and_run(r#"<?php
declare(strict_types=1);
class Fault extends Exception {}
class ChildFault extends Fault {}
class OtherFault extends Exception {}
function fail(): void { throw new ChildFault(); }
function caughtReturn(): int {
    try { fail(); }
    catch (Fault $error) { return 9; }
    finally { echo "caught-return"; }
    return 0;
}
function main(): int {
    try {
        try { fail(); echo "unreachable"; }
        catch (OtherFault $error) { echo "wrong"; }
        catch (Fault $error) { echo "caught"; echo $error; }
        finally { echo "finally"; }
    } catch (Throwable $error) { echo "outer"; }
    try { echo "normal"; } finally { echo "normal-finally"; }
    echo caughtReturn();
    try { return 7; } finally { echo "return-finally"; }
    return 0;
}
"#, &dir);
    assert_eq!(run.status.code(), Some(7), "{run:?}");
    assert_eq!(run.stdout, b"caughtObjectfinallynormalnormal-finallycaught-return9return-finally");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rethrow_from_catch_runs_inner_finally_before_outer_catch() {
    let dir = temp_dir("aphp-rethrow");
    let run = compile_and_run(r#"<?php
declare(strict_types=1);
class FirstProblem extends Exception {}
class SecondProblem extends Exception {}
function main(): void {
    try {
        try { throw new FirstProblem(); }
        catch (FirstProblem $first) { echo "inner-catch"; throw new SecondProblem(); }
        finally { echo "inner-finally"; }
    } catch (SecondProblem $second) { echo "outer-catch"; }
    finally { echo "outer-finally"; }
}
"#, &dir);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"inner-catchinner-finallyouter-catchouter-finally");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejects_throwing_non_throwable_values() {
    let dir = temp_dir("aphp-bad-throw");
    let source = dir.join("bad_throw.php");
    fs::write(&source, "<?php declare(strict_types=1); function main(): void { throw 42; }").unwrap();
    let check = Command::new(env!("CARGO_BIN_EXE_aphp")).arg("check").arg(&source).output().unwrap();
    assert!(!check.status.success());
    assert!(String::from_utf8_lossy(&check.stderr).contains("expected a Throwable object"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn built_in_exception_subclasses_match_parent_catches() {
    let dir = temp_dir("aphp-builtin-exception");
    let run = compile_and_run(r#"<?php
declare(strict_types=1);
function main(): void {
    try { throw new RuntimeException(); }
    catch (LogicException $logic) { echo "wrong"; }
    catch (Exception $exception) { echo "caught"; }
}
"#, &dir);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"caught");
    fs::remove_dir_all(dir).unwrap();
}
