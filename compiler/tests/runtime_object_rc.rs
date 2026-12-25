use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn object_property_slots_retain_replace_and_release_managed_values() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("aphp-runtime-object-rc-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    let harness = dir.join("object_rc.c");
    let binary = dir.join("object_rc");
    fs::write(
        &harness,
        r#"
#include <stdint.h>
#include <string.h>
#include "value.h"

extern int64_t php_array_new(void);
extern int64_t php_array_set(int64_t array, int64_t key, int64_t value);
extern void php_value_release(int64_t value);
extern void php_value_store_slot(int64_t* slot, int64_t value);
extern void* rc_alloc(int64_t size);
extern void* rc_alloc_with_destructor(int64_t size, void (*destructor)(void*));
extern void rc_release(void* ptr);
extern int64_t rc_refcount(void* ptr);
extern int rc_is_managed(void* ptr);

static void release_object_properties(void* data) {
    php_value_release(((int64_t*)data)[0]);
}

int main(void) {
    int64_t* property = (int64_t*)rc_alloc_with_destructor(8, release_object_properties);
    property[0] = make_null();
    int64_t object = make_object(property);

    char* old_string = (char*)rc_alloc(6);
    memcpy(old_string, "first", 6);
    php_value_store_slot(property, make_string(old_string));
    if (rc_refcount(old_string) != 2) return 1;
    rc_release(old_string);
    if (rc_refcount(old_string) != 1) return 2;

    char* nested_string = (char*)rc_alloc(7);
    memcpy(nested_string, "nested", 7);
    int64_t array = php_array_set(php_array_new(), make_int(0), make_string(nested_string));
    rc_release(nested_string);
    if (rc_refcount(nested_string) != 1) return 3;

    // Replacing the property releases its old value and retains the new array.
    php_value_store_slot(property, array);
    if (rc_is_managed(old_string)) return 4;
    if (rc_refcount(as_ptr(array)) != 2) return 5;
    rc_release(as_ptr(array));
    if (rc_refcount(as_ptr(array)) != 1) return 6;

    // The array and nested string are now owned only by the object's property.
    rc_release(as_ptr(object));
    if (rc_is_managed(as_ptr(array))) return 7;
    if (rc_is_managed(nested_string)) return 8;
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
    assert!(run.status.success(), "object property ownership assertion failed: {run:?}");
    fs::remove_dir_all(dir).unwrap();
}
