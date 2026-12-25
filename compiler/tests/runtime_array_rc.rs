use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn nested_arrays_release_children_only_after_the_last_parent_copy() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-runtime-array-rc-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let harness = dir.join("array_rc.c");
    let binary = dir.join("array_rc");
    fs::write(
        &harness,
        r#"
#include <stdint.h>
#include <string.h>
#include "value.h"

extern int64_t php_array_new(void);
extern int64_t php_array_set(int64_t array, int64_t key, int64_t value);
extern int64_t php_array_values(int64_t array);
extern int64_t php_array_reverse(int64_t array);
extern int64_t php_array_pop(int64_t array);
extern int64_t php_array_retain_value(int64_t value);
extern int64_t php_strtolower(int64_t value);
extern void* rc_alloc(int64_t data_size);
extern void rc_release(void* ptr);
extern int64_t rc_refcount(void* ptr);
extern int rc_is_managed(void* ptr);

int main(void) {
    int64_t child = php_array_new();
    int64_t parent = php_array_new();
    parent = php_array_set(parent, make_int(0), child);
    if (rc_refcount(as_ptr(child)) != 2) return 1;

    int64_t copy = php_array_retain_value(parent);
    copy = php_array_set(copy, make_int(1), make_int(7));
    if (rc_refcount(as_ptr(child)) != 3) return 2;

    int64_t values = php_array_values(parent);
    if (rc_refcount(as_ptr(child)) != 4) return 3;
    rc_release(as_ptr(values));
    if (rc_refcount(as_ptr(child)) != 3) return 4;

    rc_release(as_ptr(copy));
    if (rc_refcount(as_ptr(child)) != 2) return 5;
    rc_release(as_ptr(parent));
    if (rc_refcount(as_ptr(child)) != 1) return 6;
    rc_release(as_ptr(child));

    child = php_array_new();
    parent = php_array_set(php_array_new(), make_int(0), child);
    int64_t popped = php_array_pop(parent);
    if (popped != child || rc_refcount(as_ptr(child)) != 2) return 7;
    rc_release(as_ptr(parent));
    if (rc_refcount(as_ptr(child)) != 2) return 8;
    rc_release(as_ptr(popped));
    if (rc_refcount(as_ptr(child)) != 1) return 9;
    rc_release(as_ptr(child));

    // Dynamic strings are RC-managed and a string stored as both key and
    // value receives one reference for each owning array slot.
    char* dynamic_string = (char*)rc_alloc(8);
    memcpy(dynamic_string, "Dynamic", 8);
    int64_t dynamic_value = make_string(dynamic_string);
    int64_t string_array = php_array_set(php_array_new(), dynamic_value, dynamic_value);
    if (rc_refcount(dynamic_string) != 3) return 10;
    rc_release(dynamic_string);
    if (rc_refcount(as_ptr(dynamic_value)) != 2) return 11;
    int64_t shared_strings = php_array_retain_value(string_array);
    int64_t string_copy = php_array_set(shared_strings, make_int(0), make_int(9));
    if (rc_refcount(as_ptr(dynamic_value)) != 4) return 12;
    rc_release(as_ptr(string_copy));
    if (rc_refcount(as_ptr(dynamic_value)) != 2) return 13;
    int64_t reversed_strings = php_array_reverse(string_array);
    if (rc_refcount(as_ptr(dynamic_value)) != 4) return 14;
    rc_release(as_ptr(reversed_strings));
    if (rc_refcount(as_ptr(dynamic_value)) != 2) return 15;
    int64_t string_values = php_array_values(string_array);
    if (rc_refcount(as_ptr(dynamic_value)) != 3) return 16;
    rc_release(as_ptr(string_values));
    if (rc_refcount(as_ptr(dynamic_value)) != 2) return 17;
    rc_release(as_ptr(string_array));
    if (rc_is_managed(dynamic_string)) return 18;

    // Immutable globals are never read through an assumed RC header.
    static const _Alignas(8) char literal[] = "static-key";
    int64_t static_value = make_string((void*)literal);
    int64_t static_array = php_array_set(php_array_new(), static_value, static_value);
    if (rc_is_managed((void*)literal)) return 19;
    rc_release(as_ptr(static_array));
    if (strcmp(literal, "static-key") != 0) return 20;

    // Runtime string helpers return managed blocks too.
    int64_t lower = php_strtolower(static_value);
    if (!rc_is_managed(as_ptr(lower))) return 21;
    rc_release(as_ptr(lower));

    // A retained object remains live after its original variable is released.
    void* object_ptr = rc_alloc(8);
    int64_t object = make_object(object_ptr);
    int64_t object_array = php_array_set(php_array_new(), make_int(0), object);
    if (rc_refcount(object_ptr) != 2) return 22;
    rc_release(object_ptr);
    if (rc_refcount(as_ptr(object)) != 1) return 23;
    rc_release(as_ptr(object_array));
    if (rc_is_managed(object_ptr)) return 24;
    return 0;
}
"#,
    )
    .unwrap();

    let runtime = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
    let compile = Command::new("clang")
        .arg("-std=c11")
        .arg("-I")
        .arg(&runtime)
        .arg(runtime.join("rc.c"))
        .arg(runtime.join("php_stdlib.c"))
        .arg(&harness)
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    let run = Command::new(&binary).output().unwrap();
    assert!(run.status.success(), "runtime ownership assertion failed: {run:?}");
    fs::remove_dir_all(dir).unwrap();
}
