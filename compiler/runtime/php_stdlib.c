#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <setjmp.h>
#include <stdarg.h>
#include "value.h"

// ============================================================
// aPHP Standard Library — Tagged Value System
//
// All values are tagged i64. Functions receive tagged values,
// unbox arguments, do work, and return tagged results.
// ============================================================

// ============================================================
// Array layout: [count] [capacity] [keys[capacity]] [values[capacity]].
// Keys and values are parallel tagged-value vectors; values remain contiguous
// for the existing array algorithms. The pointer points to count (TAG_ARRAY).
// ============================================================
static inline int64_t* arr_count(void* ptr) { return (int64_t*)ptr; }
static inline int64_t* arr_cap(void* ptr) { return (int64_t*)ptr + 1; }
static inline int64_t* arr_keys(void* ptr) { return (int64_t*)ptr + 2; }
static inline int64_t* arr_elems(void* ptr) { return (int64_t*)ptr + 2 + *arr_cap(ptr); }

extern void* rc_alloc(int64_t data_size);
extern void* rc_alloc_with_destructor(int64_t data_size, void (*destructor)(void*));
extern void* rc_realloc(void* ptr, int64_t new_data_size);
extern void rc_retain(void* ptr);
extern void rc_release(void* ptr);
extern void rc_retain_if_managed(void* ptr);
extern void rc_release_if_managed(void* ptr);
extern int64_t rc_refcount(void* ptr);
static void php_array_destroy(void* data);
static void php_array_release_value(int64_t value);
int64_t php_array_retain_value(int64_t value);

// Enum cases are process-wide singleton objects. The cache owns their initial
// reference for the lifetime of the process; PHP references stored in arrays,
// properties, or locals may retain/release additional references normally.
typedef struct php_enum_case_entry {
    uint64_t class_id;
    uint64_t case_index;
    int64_t tagged_object;
    struct php_enum_case_entry* next;
} php_enum_case_entry;

static php_enum_case_entry* php_enum_cases;
static void php_enum_case_destroy(void* data) {
    int64_t* object = (int64_t*)data;
    php_array_release_value(object[1]);
    php_array_release_value(object[2]);
}

int64_t php_enum_case_get(uint64_t class_id, uint64_t case_index, int64_t name, int64_t has_value, int64_t backing_value) {
    for (php_enum_case_entry* item = php_enum_cases; item; item = item->next) {
        if (item->class_id == class_id && item->case_index == case_index) return item->tagged_object;
    }
    int64_t* object = (int64_t*)rc_alloc_with_destructor(3 * (int64_t)sizeof(int64_t), php_enum_case_destroy);
    object[0] = (int64_t)class_id;
    object[1] = name;
    object[2] = has_value ? backing_value : make_null();
    php_enum_case_entry* item = (php_enum_case_entry*)malloc(sizeof(php_enum_case_entry));
    if (!item) abort();
    item->class_id = class_id;
    item->case_index = case_index;
    item->tagged_object = make_object(object);
    item->next = php_enum_cases;
    php_enum_cases = item;
    return item->tagged_object;
}

static int64_t* php_array_allocate(int64_t capacity) {
    if (capacity < 4) capacity = 4;
    int64_t* ptr = (int64_t*)rc_alloc_with_destructor(
        (2 + 2 * capacity) * (int64_t)sizeof(int64_t), php_array_destroy);
    ptr[0] = 0;
    ptr[1] = capacity;
    return ptr;
}

static void php_array_destroy(void* data) {
    int64_t* ptr = (int64_t*)data;
    if (!ptr) return;
    int64_t count = ptr[0];
    int64_t capacity = ptr[1];
    int64_t* keys = ptr + 2;
    int64_t* values = ptr + 2 + capacity;
    for (int64_t i = 0; i < count; i++) {
        php_array_release_value(keys[i]);
        php_array_release_value(values[i]);
    }
}

static int64_t php_array_normalize_key(int64_t key) {
    if (get_tag(key) == TAG_NULL) {
        // PHP converts null array keys to the empty string.
        static const _Alignas(8) char empty_key[8] = "";
        return make_string((void*)empty_key);
    }
    if (get_tag(key) == TAG_BOOL) {
        // Boolean keys are converted to integer 0 or 1.
        return make_int((key >> 3) & 1);
    }
    if (get_tag(key) != TAG_STRING) return key;
    const char* s = (const char*)as_ptr(key);
    if (!s || !*s) return key;
    // PHP converts canonical decimal integer strings to integer keys; leading
    // zeroes (except "0"), a leading plus, and whitespace remain string keys.
    if (s[0] == '+' || (s[0] == '0' && s[1] != '\0') ||
        (s[0] == '-' && (s[1] == '\0' || (s[1] == '0' && s[2] != '\0')))) return key;
    char* end = NULL;
    long long n = strtoll(s, &end, 10);
    if (end == s || *end != '\0') return key;
    char canonical[32];
    snprintf(canonical, sizeof(canonical), "%lld", n);
    if (strcmp(canonical, s) != 0) return key;
    return make_int((int64_t)n);
}

static void php_array_release_value(int64_t value) {
    int tag = get_tag(value);
    if (tag == TAG_STRING || tag == TAG_ARRAY || tag == TAG_OBJECT) {
        rc_release_if_managed(as_ptr(value));
    }
}

static int php_array_key_equal(int64_t a, int64_t b) {
    a = php_array_normalize_key(a);
    b = php_array_normalize_key(b);
    if (get_tag(a) == TAG_INT && get_tag(b) == TAG_INT) return as_int(a) == as_int(b);
    if (get_tag(a) == TAG_STRING && get_tag(b) == TAG_STRING) {
        const char* sa = (const char*)as_ptr(a);
        const char* sb = (const char*)as_ptr(b);
        return sa && sb && strcmp(sa, sb) == 0;
    }
    return a == b;
}

static int64_t php_array_copy_if_shared(int64_t tagged) {
    if (get_tag(tagged) != TAG_ARRAY) return tagged;
    int64_t* old = (int64_t*)as_ptr(tagged);
    if (rc_refcount(old) <= 1) return tagged;
    int64_t count = old[0], capacity = old[1];
    int64_t* copy = php_array_allocate(capacity);
    copy[0] = count;
    for (int64_t i = 0; i < count; i++) {
        arr_keys(copy)[i] = php_array_retain_value(arr_keys(old)[i]);
        arr_elems(copy)[i] = php_array_retain_value(arr_elems(old)[i]);
    }
    rc_release(old);
    return make_array(copy);
}

int64_t php_array_retain_value(int64_t value) {
    int tag = get_tag(value);
    if (tag == TAG_STRING || tag == TAG_ARRAY || tag == TAG_OBJECT) {
        rc_retain_if_managed(as_ptr(value));
    }
    return value;
}

void php_value_release(int64_t value) {
    php_array_release_value(value);
}

void php_value_store_slot(int64_t* slot, int64_t value) {
    if (!slot) return;
    int64_t retained = php_array_retain_value(value);
    php_array_release_value(*slot);
    *slot = retained;
}

int64_t php_array_new(void) {
    return make_array(php_array_allocate(4));
}

int64_t php_array_set(int64_t arr_val, int64_t key, int64_t value) {
    if (get_tag(arr_val) != TAG_ARRAY) return arr_val;
    int64_t* ptr = (int64_t*)as_ptr(php_array_copy_if_shared(arr_val));
    key = php_array_normalize_key(key);
    int64_t count = ptr[0], capacity = ptr[1];
    int64_t* keys = arr_keys(ptr);
    int64_t* values = arr_elems(ptr);
    for (int64_t i = 0; i < count; i++) {
        if (php_array_key_equal(keys[i], key)) {
            if (values[i] == value) return make_array(ptr);
            php_array_release_value(values[i]);
            values[i] = php_array_retain_value(value);
            return make_array(ptr);
        }
    }
    if (count >= capacity) {
        int64_t new_capacity = capacity < 4 ? 4 : capacity * 2;
        int64_t* grown = (int64_t*)rc_realloc(ptr, (2 + 2 * new_capacity) * (int64_t)sizeof(int64_t));
        memmove(arr_elems(grown), (int64_t*)grown + 2 + capacity, (size_t)count * sizeof(int64_t));
        grown[1] = new_capacity;
        ptr = grown;
        keys = arr_keys(ptr);
        values = arr_elems(ptr);
    }
    keys[count] = php_array_retain_value(key);
    values[count] = php_array_retain_value(value);
    ptr[0] = count + 1;
    return make_array(ptr);
}

int64_t php_array_append(int64_t arr_val, int64_t value) {
    if (get_tag(arr_val) != TAG_ARRAY) return arr_val;
    int64_t* ptr = (int64_t*)as_ptr(arr_val);
    int64_t next = 0;
    int64_t* keys = arr_keys(ptr);
    for (int64_t i = 0; i < ptr[0]; i++) {
        if (get_tag(keys[i]) == TAG_INT && as_int(keys[i]) >= next) next = as_int(keys[i]) + 1;
    }
    return php_array_set(arr_val, make_int(next), value);
}

int64_t php_array_get(int64_t arr_val, int64_t key) {
    if (get_tag(arr_val) != TAG_ARRAY) return make_null();
    int64_t* ptr = (int64_t*)as_ptr(arr_val);
    key = php_array_normalize_key(key);
    int64_t* keys = arr_keys(ptr);
    int64_t* values = arr_elems(ptr);
    for (int64_t i = 0; i < ptr[0]; i++) {
        if (php_array_key_equal(keys[i], key)) return values[i];
    }
    return make_null();
}

// ============================================================
// Exception frames. The LLVM side allocates this frame on the stack and
// passes it to setjmp; keeping jmp_buf first makes the pointer usable by
// both libc and these helpers.
// ============================================================
typedef struct php_exception_frame {
    jmp_buf env;
    struct php_exception_frame* previous;
} php_exception_frame;

static _Thread_local php_exception_frame* php_active_exception_frame;
static _Thread_local int64_t php_current_exception_value;

uint64_t php_exception_frame_size(void) { return sizeof(php_exception_frame); }

void* php_exception_push(void* frame_ptr) {
    php_exception_frame* frame = (php_exception_frame*)frame_ptr;
    frame->previous = php_active_exception_frame;
    php_active_exception_frame = frame;
    return frame->previous;
}

void php_exception_pop(void* previous) {
    php_active_exception_frame = (php_exception_frame*)previous;
}

int64_t php_exception_current(void) { return php_current_exception_value; }

uint64_t php_exception_class_id(int64_t value) {
    if (get_tag(value) != TAG_OBJECT) return 0;
    int64_t* object = (int64_t*)as_ptr(value);
    return object ? (uint64_t)object[0] : 0;
}

__attribute__((noreturn)) void php_exception_throw(int64_t value) {
    php_current_exception_value = value;
    if (php_active_exception_frame) {
        longjmp(php_active_exception_frame->env, 1);
    }
    fputs("Uncaught exception in aPHP program\n", stderr);
    abort();
}

static uint64_t php_builtin_class_id(const char* name) {
    uint32_t hash = 2166136261u;
    for (const unsigned char* p = (const unsigned char*)name; *p; p++) {
        hash = (hash ^ *p) * 16777619u;
    }
    return (uint64_t)(hash | 1u);
}

static __attribute__((noreturn)) void php_enum_throw_builtin(const char* class_name) {
    int64_t* object = (int64_t*)rc_alloc(sizeof(int64_t));
    object[0] = (int64_t)php_builtin_class_id(class_name);
    php_exception_throw(make_object(object));
}

static int php_enum_backing_equal(int64_t left, int64_t right) {
    if (get_tag(left) != get_tag(right)) return 0;
    if (get_tag(left) == TAG_INT) return as_int(left) == as_int(right);
    if (get_tag(left) == TAG_STRING) {
        const char* a = (const char*)as_ptr(left);
        const char* b = (const char*)as_ptr(right);
        return a && b && strcmp(a, b) == 0;
    }
    return left == right;
}

// Varargs are pairs of (backing value, singleton object), emitted statically
// from the enum declaration by codegen.
int64_t php_enum_from(uint64_t class_id, int64_t value, int64_t expected_tag,
                      int64_t try_from, int64_t count, ...) {
    if (get_tag(value) != expected_tag) php_enum_throw_builtin("TypeError");
    va_list args;
    va_start(args, count);
    for (int64_t i = 0; i < count; i++) {
        int64_t backing = va_arg(args, int64_t);
        int64_t object = va_arg(args, int64_t);
        if (php_enum_backing_equal(value, backing)) {
            va_end(args);
            return object;
        }
    }
    va_end(args);
    if (try_from) return make_null();
    (void)class_id;
    php_enum_throw_builtin("ValueError");
}

// ============================================================
// Echo — the only function that needs to inspect tags
// ============================================================

void php_echo(int64_t val) {
    int tag = get_tag(val);
    switch (tag) {
        case TAG_NULL:
            // echo null prints nothing
            break;
        case TAG_INT:
            printf("%ld", (long)as_int(val));
            break;
        case TAG_BOOL:
            // The payload is stored above the low-bit tag, like tagged ints.
            // Testing bit zero reads TAG_BOOL itself and makes false print 1.
            if ((val >> 3) & 1) printf("1");
            break;
        case TAG_STRING: {
            const char* s = (const char*)as_ptr(val);
            if (s) printf("%s", s);
            break;
        }
        case TAG_ARRAY:
            printf("Array");
            break;
        case TAG_OBJECT:
            printf("Object");
            break;
        default:
            printf("%ld", (long)val);
            break;
    }
}

// LLVM keeps PHP float literals as native doubles until a context requires a
// boxed value. Keep echo on that native path so printing a literal does not
// accidentally reinterpret its IEEE-754 bits as an integer/tagged value.
void php_echo_float(double val) {
    printf("%.14g", val);
}

// ============================================================
// String Functions
// ============================================================

// strlen(s): receives tagged string, returns tagged int
int64_t php_strlen(int64_t val) {
    if (get_tag(val) != TAG_STRING) return make_int(0);
    const char* s = (const char*)as_ptr(val);
    if (!s) return make_int(0);
    return make_int((int64_t)strlen(s));
}

// strpos(haystack, needle): returns tagged int
int64_t php_strpos(int64_t haystack_val, int64_t needle_val) {
    if (get_tag(haystack_val) != TAG_STRING || get_tag(needle_val) != TAG_STRING)
        return make_int(-1);
    const char* haystack = (const char*)as_ptr(haystack_val);
    const char* needle = (const char*)as_ptr(needle_val);
    if (!haystack || !needle) return make_int(-1);
    const char* pos = strstr(haystack, needle);
    if (!pos) return make_int(-1);
    return make_int((int64_t)(pos - haystack));
}

// strtolower(s): receives tagged string, returns new tagged string
int64_t php_strtolower(int64_t str_val) {
    if (get_tag(str_val) != TAG_STRING) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    int64_t len = (int64_t)strlen(s);
    char* result = (char*)rc_alloc(len + 1);
    for (int64_t i = 0; i < len; i++) {
        char c = s[i];
        if (c >= 'A' && c <= 'Z') c += 32;
        result[i] = c;
    }
    result[len] = '\0';
    return make_string(result);
}

int64_t php_strtoupper(int64_t str_val) {
    if (get_tag(str_val) != TAG_STRING) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    int64_t len = (int64_t)strlen(s);
    char* result = (char*)rc_alloc(len + 1);
    for (int64_t i = 0; i < len; i++) {
        char c = s[i];
        if (c >= 'a' && c <= 'z') c -= 32;
        result[i] = c;
    }
    result[len] = '\0';
    return make_string(result);
}

// strrev(s): reverse the byte sequence in a PHP string.
int64_t php_strrev(int64_t str_val) {
    if (get_tag(str_val) != TAG_STRING) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    int64_t len = (int64_t)strlen(s);
    char* result = (char*)rc_alloc(len + 1);
    for (int64_t i = 0; i < len; i++) result[i] = s[len - 1 - i];
    result[len] = '\0';
    return make_string(result);
}

int64_t php_str_repeat(int64_t str_val, int64_t times_val) {
    int64_t times = as_int(times_val);
    if (get_tag(str_val) != TAG_STRING || times <= 0) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    int64_t slen = (int64_t)strlen(s);
    int64_t total = slen * times;
    char* result = (char*)rc_alloc(total + 1);
    for (int64_t i = 0; i < times; i++) {
        memcpy(result + i * slen, s, (size_t)slen);
    }
    result[total] = '\0';
    return make_string(result);
}

int64_t php_trim(int64_t str_val) {
    if (get_tag(str_val) != TAG_STRING) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    while (*s == ' ' || *s == '\t' || *s == '\n' || *s == '\r') s++;
    int64_t len = (int64_t)strlen(s);
    while (len > 0 && (s[len-1] == ' ' || s[len-1] == '\t' || s[len-1] == '\n' || s[len-1] == '\r')) len--;
    char* result = (char*)rc_alloc(len + 1);
    memcpy(result, s, (size_t)len);
    result[len] = '\0';
    return make_string(result);
}

int64_t php_str_contains(int64_t haystack_val, int64_t needle_val) {
    if (get_tag(haystack_val) != TAG_STRING || get_tag(needle_val) != TAG_STRING)
        return make_int(0);
    const char* h = (const char*)as_ptr(haystack_val);
    const char* n = (const char*)as_ptr(needle_val);
    if (!h || !n) return make_int(0);
    return make_bool(strstr(h, n) != NULL);
}

int64_t php_str_starts_with(int64_t str_val, int64_t prefix_val) {
    if (get_tag(str_val) != TAG_STRING || get_tag(prefix_val) != TAG_STRING)
        return make_int(0);
    const char* s = (const char*)as_ptr(str_val);
    const char* p = (const char*)as_ptr(prefix_val);
    if (!s || !p) return make_int(0);
    return make_bool(strncmp(s, p, strlen(p)) == 0);
}

int64_t php_str_ends_with(int64_t str_val, int64_t suffix_val) {
    if (get_tag(str_val) != TAG_STRING || get_tag(suffix_val) != TAG_STRING)
        return make_int(0);
    const char* s = (const char*)as_ptr(str_val);
    const char* p = (const char*)as_ptr(suffix_val);
    if (!s || !p) return make_int(0);
    int64_t slen = (int64_t)strlen(s);
    int64_t plen = (int64_t)strlen(p);
    if (plen > slen) return make_int(0);
    return make_bool(strcmp(s + slen - plen, p) == 0);
}

int64_t php_substr(int64_t str_val, int64_t start_val, int64_t length_val) {
    int64_t start = as_int(start_val);
    int64_t length = as_int(length_val);
    if (get_tag(str_val) != TAG_STRING) return make_string(NULL);
    const char* s = (const char*)as_ptr(str_val);
    if (!s) return make_string(NULL);
    int64_t len = (int64_t)strlen(s);
    if (start < 0) start = len + start;
    if (start < 0) start = 0;
    if (start >= len) return make_string(NULL);
    if (get_tag(length_val) == TAG_NULL) length = len - start;
    else if (length < 0) length = len - start + length;
    if (length < 0) length = 0;
    if (start + length > len) length = len - start;
    char* result = (char*)rc_alloc(length + 1);
    memcpy(result, s + start, (size_t)length);
    result[length] = '\0';
    return make_string(result);
}

int64_t php_strcmp(int64_t s1_val, int64_t s2_val) {
    if (s1_val == s2_val) return make_int(0);
    if (get_tag(s1_val) != TAG_STRING) return make_int(-1);
    if (get_tag(s2_val) != TAG_STRING) return make_int(1);
    const char* s1 = (const char*)as_ptr(s1_val);
    const char* s2 = (const char*)as_ptr(s2_val);
    return make_int((int64_t)strcmp(s1 ? s1 : "", s2 ? s2 : ""));
}

int64_t php_str_replace(int64_t search_val, int64_t replace_val, int64_t subject_val) {
    if (get_tag(subject_val) != TAG_STRING) return subject_val;
    const char* subject = (const char*)as_ptr(subject_val);
    const char* search = (get_tag(search_val) == TAG_STRING) ? (const char*)as_ptr(search_val) : "";
    const char* replace = (get_tag(replace_val) == TAG_STRING) ? (const char*)as_ptr(replace_val) : "";
    if (!subject) return subject_val;

    const char* pos = strstr(subject, search);
    if (!pos) return subject_val;

    int64_t slen = (int64_t)strlen(subject);
    int64_t search_len = (int64_t)strlen(search);
    int64_t replace_len = (int64_t)strlen(replace);
    int64_t new_len = slen - search_len + replace_len;
    char* result = (char*)rc_alloc(new_len + 1);
    int64_t prefix_len = (int64_t)(pos - subject);
    memcpy(result, subject, (size_t)prefix_len);
    memcpy(result + prefix_len, replace, (size_t)replace_len);
    memcpy(result + prefix_len + replace_len, pos + search_len, (size_t)(slen - prefix_len - search_len));
    result[new_len] = '\0';
    return make_string(result);
}

// ============================================================
// Type Functions
// ============================================================

int64_t php_is_int(int64_t val) {
    return make_bool(get_tag(val) == TAG_INT);
}

int64_t php_is_string(int64_t val) {
    return make_bool(get_tag(val) == TAG_STRING);
}

int64_t php_is_array(int64_t val) {
    return make_bool(get_tag(val) == TAG_ARRAY);
}

int64_t php_is_bool(int64_t val) {
    return make_bool(get_tag(val) == TAG_BOOL);
}

int64_t php_is_null(int64_t val) {
    return make_bool(get_tag(val) == TAG_NULL);
}

int64_t php_is_object(int64_t val) {
    return make_bool(get_tag(val) == TAG_OBJECT);
}

int64_t php_is_numeric(int64_t val) {
    int tag = get_tag(val);
    return make_bool(tag == TAG_INT || tag == TAG_BOOL);
}

int64_t php_intval(int64_t val) {
    int tag = get_tag(val);
    if (tag == TAG_INT) return val; // already tagged int
    if (tag == TAG_BOOL) return make_int((val >> 3) & 1);
    if (tag == TAG_NULL) return make_int(0);
    if (tag == TAG_STRING) {
        const char* s = (const char*)as_ptr(val);
        return make_int(s ? (int64_t)strtol(s, NULL, 10) : 0);
    }
    return make_int(0);
}

int64_t php_floatval(int64_t val) {
    return php_intval(val);
}

int64_t php_strval(int64_t val) {
    int tag = get_tag(val);
    if (tag == TAG_STRING) return val; // already a string
    char buf[32];
    if (tag == TAG_INT) {
        snprintf(buf, sizeof(buf), "%ld", (long)as_int(val));
    } else if (tag == TAG_BOOL) {
        if ((val >> 3) & 1) snprintf(buf, sizeof(buf), "1");
        else snprintf(buf, sizeof(buf), "");
    } else {
        return make_string(NULL); // null/object → empty
    }
    char* s = (char*)rc_alloc((int64_t)strlen(buf) + 1);
    strcpy(s, buf);
    return make_string(s);
}

// Return an owned tagged string for scalar values used by PHP's `.` operator.
// Strings are retained so callers may release every converted operand after
// copying it. Unsupported compound values currently stringify as PHP's array
// label or the empty string for null-like values.
int64_t php_stringify_value(int64_t val) {
    int tag = get_tag(val);
    if (tag == TAG_STRING) {
        rc_retain_if_managed(as_ptr(val));
        return val;
    }

    char buf[32];
    const char* text = buf;
    if (tag == TAG_INT) {
        snprintf(buf, sizeof(buf), "%ld", (long)as_int(val));
    } else if (tag == TAG_BOOL) {
        if ((val >> 3) & 1) snprintf(buf, sizeof(buf), "1");
        else buf[0] = '\0';
    } else if (tag == TAG_ARRAY) {
        text = "Array";
    } else {
        buf[0] = '\0';
    }

    size_t len = strlen(text);
    char* result = (char*)rc_alloc((int64_t)len + 1);
    memcpy(result, text, len + 1);
    return make_string(result);
}

int64_t php_float_to_string(double val) {
    char buf[64];
    snprintf(buf, sizeof(buf), "%.14G", val);
    size_t len = strlen(buf);
    char* result = (char*)rc_alloc((int64_t)len + 1);
    memcpy(result, buf, len + 1);
    return make_string(result);
}

int64_t php_boolval(int64_t val) {
    return make_bool(to_bool(val));
}

// ============================================================
// Array Functions — all arguments/returns are tagged values
// ============================================================

int64_t php_count(int64_t val) {
    int tag = get_tag(val);
    if (tag == TAG_NULL) return make_int(0);
    if (tag != TAG_ARRAY) return make_int(1);
    int64_t* ptr = (int64_t*)as_ptr(val);
    if (!ptr) return make_int(0);
    return make_int(ptr[0]);
}

int64_t php_array_push(int64_t arr_val, int64_t elem) {
    return php_array_append(arr_val, elem);
}

int64_t php_array_pop(int64_t arr_val) {
    if (get_tag(arr_val) != TAG_ARRAY) return make_null();
    void* ptr = (void*)as_ptr(arr_val);
    int64_t* count_ptr = arr_count(ptr);
    int64_t count = *count_ptr;
    if (count <= 0) return make_null();
    int64_t* elems = arr_elems(ptr);
    count--;
    int64_t result = elems[count]; // tagged value stored in array
    php_array_release_value(arr_keys(ptr)[count]);
    *count_ptr = count;
    return result;
}

// PHP's array_pop parameter is by-reference. The compiler passes the variable's
// slot so this helper can both detach a shared array and store the new value
// back into the caller's variable while transferring the removed element.
int64_t php_array_pop_ref(int64_t* arr_slot) {
    if (!arr_slot || get_tag(*arr_slot) != TAG_ARRAY) return make_null();
    int64_t* current = (int64_t*)as_ptr(*arr_slot);
    if (!current || current[0] <= 0) return make_null();

    int64_t detached = php_array_copy_if_shared(*arr_slot);
    *arr_slot = detached;
    int64_t* ptr = (int64_t*)as_ptr(detached);
    int64_t count = ptr[0] - 1;
    int64_t result = arr_elems(ptr)[count];
    php_array_release_value(arr_keys(ptr)[count]);
    ptr[0] = count;
    return result;
}

int64_t php_array_push_ref(int64_t* arr_slot, int64_t value) {
    if (!arr_slot || get_tag(*arr_slot) != TAG_ARRAY) return make_int(0);
    int64_t detached = php_array_copy_if_shared(*arr_slot);
    *arr_slot = php_array_append(detached, value);
    return make_int(as_int(php_count(*arr_slot)));
}

int64_t php_array_keys(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* src = (int64_t*)as_ptr(arr_val);
    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;
    for (int64_t i = 0; i < count; i++) {
        arr_elems(new_arr)[i] = php_array_retain_value(arr_keys(src)[i]);
        arr_keys(new_arr)[i] = make_int(i);
    }
    return make_array(new_arr);
}

// PHP's array_key_first/array_key_last return the original key, preserving
// integer and string key types. A string key is returned as an owned value
// because the source array may be released before the caller uses it.
int64_t php_array_key_first(int64_t arr_val) {
    if (get_tag(arr_val) != TAG_ARRAY) return make_null();
    int64_t* ptr = (int64_t*)as_ptr(arr_val);
    if (!ptr || ptr[0] <= 0) return make_null();
    return php_array_retain_value(arr_keys(ptr)[0]);
}

int64_t php_array_key_last(int64_t arr_val) {
    if (get_tag(arr_val) != TAG_ARRAY) return make_null();
    int64_t* ptr = (int64_t*)as_ptr(arr_val);
    if (!ptr || ptr[0] <= 0) return make_null();
    return php_array_retain_value(arr_keys(ptr)[ptr[0] - 1]);
}

int64_t php_array_values(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* src_elems = arr_elems((void*)as_ptr(arr_val));
    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;
    for (int64_t i = 0; i < count; i++) arr_keys(new_arr)[i] = make_int(i);
    for (int64_t i = 0; i < count; i++) {
        arr_elems(new_arr)[i] = php_array_retain_value(src_elems[i]);
    }
    return make_array(new_arr);
}

int64_t php_in_array(int64_t needle, int64_t haystack_val) {
    int64_t count = as_int(php_count(haystack_val));
    if (get_tag(haystack_val) != TAG_ARRAY || count == 0) return make_int(0);
    int64_t* elems = arr_elems((void*)as_ptr(haystack_val));
    for (int64_t i = 0; i < count; i++) {
        if (elems[i] == needle) return make_bool(1); // compare tagged values
    }
    return make_bool(0);
}

int64_t php_array_search(int64_t needle, int64_t haystack_val) {
    int64_t count = as_int(php_count(haystack_val));
    if (get_tag(haystack_val) != TAG_ARRAY || count == 0) return make_bool(0);
    int64_t* elems = arr_elems((void*)as_ptr(haystack_val));
    for (int64_t i = 0; i < count; i++) {
        if (elems[i] == needle) return arr_keys((void*)as_ptr(haystack_val))[i];
    }
    // PHP returns false when the value is absent. Index zero is a valid
    // result, so returning integer zero here makes the two cases ambiguous.
    return make_bool(0);
}

int64_t php_array_reverse(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* src_elems = arr_elems((void*)as_ptr(arr_val));
    int64_t* src = (int64_t*)as_ptr(arr_val);
    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;
    for (int64_t i = 0; i < count; i++) {
        arr_keys(new_arr)[i] = php_array_retain_value(arr_keys(src)[count - 1 - i]);
        arr_elems(new_arr)[i] = php_array_retain_value(src_elems[count - 1 - i]);
    }
    return make_array(new_arr);
}

int64_t php_array_merge(int64_t a1_val, int64_t a2_val) {
    int64_t result = php_array_new();
    int64_t inputs[2] = {a1_val, a2_val};
    for (int source = 0; source < 2; source++) {
        int64_t input = inputs[source];
        if (get_tag(input) != TAG_ARRAY) continue;
        int64_t* ptr = (int64_t*)as_ptr(input);
        for (int64_t i = 0; i < ptr[0]; i++) {
            int64_t key = arr_keys(ptr)[i];
            result = get_tag(key) == TAG_INT
                ? php_array_append(result, arr_elems(ptr)[i])
                : php_array_set(result, key, arr_elems(ptr)[i]);
        }
    }
    return result;
}

int64_t php_array_slice(int64_t arr_val, int64_t offset_val, int64_t length_val) {
    int64_t offset = as_int(offset_val);
    int64_t length = as_int(length_val);
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* src = arr_elems((void*)as_ptr(arr_val));
    if (offset < 0) offset = count + offset;
    if (offset < 0) offset = 0;
    if (offset >= count) {
        return make_array(php_array_allocate(4));
    }
    if (length < 0) length = count - offset + length;
    if (length < 0) length = 0;
    if (offset + length > count) length = count - offset;
    int64_t* source = (int64_t*)as_ptr(arr_val);
    int64_t* new_arr = php_array_allocate(length);
    int64_t out = 0;
    for (int64_t i = offset; i < offset + length; i++) {
        int64_t key = arr_keys(source)[i];
        if (get_tag(key) == TAG_INT) key = make_int(out);
        arr_keys(new_arr)[out] = get_tag(key) == TAG_INT ? key : php_array_retain_value(key);
        arr_elems(new_arr)[out] = php_array_retain_value(src[i]);
        out++;
    }
    new_arr[0] = length;
    return make_array(new_arr);
}

int64_t php_array_key_exists(int64_t key_val, int64_t arr_val) {
    if (get_tag(arr_val) != TAG_ARRAY) return make_bool(0);
    int64_t* ptr = (int64_t*)as_ptr(arr_val);
    int64_t key = php_array_normalize_key(key_val);
    for (int64_t i = 0; i < ptr[0]; i++)
        if (php_array_key_equal(arr_keys(ptr)[i], key)) return make_bool(1);
    return make_bool(0);
}

int64_t php_array_unique(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* src = arr_elems((void*)as_ptr(arr_val));
    int64_t* new_arr = php_array_allocate(count);
    int64_t new_count = 0;
    for (int64_t i = 0; i < count; i++) {
        int found = 0;
        for (int64_t j = 0; j < new_count; j++) {
            if (arr_elems(new_arr)[j] == src[i]) { found = 1; break; }
        }
        if (!found) {
            arr_keys(new_arr)[new_count] = php_array_retain_value(arr_keys((void*)as_ptr(arr_val))[i]);
            arr_elems(new_arr)[new_count++] = php_array_retain_value(src[i]);
        }
    }
    new_arr[0] = new_count;
    return make_array(new_arr);
}

int64_t php_array_sum(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) return make_int(0);
    int64_t* elems = arr_elems((void*)as_ptr(arr_val));
    int64_t sum = 0;
    for (int64_t i = 0; i < count; i++) {
        sum += as_int(elems[i]); // unbox each element
    }
    return make_int(sum);
}

void php_sort(int64_t arr_val) {
    if (get_tag(arr_val) != TAG_ARRAY) return;
    void* ptr = (void*)as_ptr(arr_val);
    int64_t count = as_int(php_count(arr_val));
    int64_t* elems = arr_elems((void*)as_ptr(arr_val));
    for (int64_t i = 0; i < count - 1; i++) {
        for (int64_t j = 0; j < count - 1 - i; j++) {
            if (as_int(elems[j]) > as_int(elems[j + 1])) {
                int64_t tmp = elems[j];
                elems[j] = elems[j + 1];
                elems[j + 1] = tmp;
            }
        }
    }
    for (int64_t i = 0; i < count; i++) arr_keys(ptr)[i] = make_int(i);
}

int64_t php_range(int64_t start_val, int64_t end_val) {
    int64_t start = as_int(start_val);
    int64_t end = as_int(end_val);
    int64_t count = (start <= end) ? (end - start + 1) : (start - end + 1);
    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;
    for (int64_t i = 0; i < count; i++) {
        arr_keys(new_arr)[i] = make_int(i);
        arr_elems(new_arr)[i] = make_int(start + i);
    }
    return make_array(new_arr);
}

int64_t php_array_fill(int64_t start_key_val, int64_t count_val, int64_t value) {
    int64_t start_key = as_int(start_key_val);
    int64_t count = as_int(count_val);
    if (count <= 0) {
        return make_array(php_array_allocate(4));
    }
    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;
    for (int64_t i = 0; i < count; i++) {
        arr_keys(new_arr)[i] = make_int(start_key + i);
        arr_elems(new_arr)[i] = php_array_retain_value(value);
    }
    return make_array(new_arr);
}

int64_t php_array_product(int64_t arr_val) {
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) return make_int(1);
    int64_t* elems = arr_elems((void*)as_ptr(arr_val));
    int64_t product = 1;
    for (int64_t i = 0; i < count; i++) product *= as_int(elems[i]);
    return make_int(product);
}

// ============================================================
// Math Functions
// ============================================================

int64_t php_abs(int64_t val) {
    int64_t n = as_int(val);
    return make_int(n < 0 ? -n : n);
}
int64_t php_min(int64_t a, int64_t b) {
    int64_t ia = as_int(a), ib = as_int(b);
    return make_int(ia < ib ? ia : ib);
}
int64_t php_max(int64_t a, int64_t b) {
    int64_t ia = as_int(a), ib = as_int(b);
    return make_int(ia > ib ? ia : ib);
}
int64_t php_intdiv(int64_t a, int64_t b) {
    int64_t ib = as_int(b);
    return make_int(ib == 0 ? 0 : as_int(a) / ib);
}
int64_t php_clamp(int64_t val, int64_t lo, int64_t hi) {
    int64_t v = as_int(val), l = as_int(lo), h = as_int(hi);
    if (v < l) return make_int(l);
    if (v > h) return make_int(h);
    return make_int(v);
}

// ============================================================
// String join/split
// ============================================================

int64_t php_implode(int64_t sep_val, int64_t arr_val) {
    const char* sep = (get_tag(sep_val) == TAG_STRING) ? (const char*)as_ptr(sep_val) : ",";
    int64_t count = as_int(php_count(arr_val));
    if (get_tag(arr_val) != TAG_ARRAY || count == 0) {
        char* empty = (char*)rc_alloc(1);
        empty[0] = '\0';
        return make_string(empty);
    }
    int64_t* elems = arr_elems((void*)as_ptr(arr_val));
    int64_t est = count * 16 + 1;
    char* result = (char*)rc_alloc(est);
    result[0] = '\0';

    for (int64_t i = 0; i < count; i++) {
        char buf[32];
        snprintf(buf, sizeof(buf), "%ld", (long)as_int(elems[i]));
        if (i > 0) strcat(result, sep);
        strcat(result, buf);
    }
    return make_string(result);
}

int64_t php_explode(int64_t sep_val, int64_t str_val) {
    const char* sep = (get_tag(sep_val) == TAG_STRING) ? (const char*)as_ptr(sep_val) : ",";
    const char* str = (get_tag(str_val) == TAG_STRING) ? (const char*)as_ptr(str_val) : "";
    int64_t sep_len = (int64_t)strlen(sep);

    int64_t count = 1;
    const char* p = str;
    while ((p = strstr(p, sep)) != NULL) { count++; p += sep_len; }

    int64_t* new_arr = php_array_allocate(count);
    new_arr[0] = count;

    p = str;
    for (int64_t i = 0; i < count; i++) {
        const char* next = strstr(p, sep);
        int64_t part_len = next ? (int64_t)(next - p) : (int64_t)strlen(p);
        char* part = (char*)rc_alloc(part_len + 1);
        memcpy(part, p, (size_t)part_len);
        part[part_len] = '\0';
        arr_keys(new_arr)[i] = make_int(i);
        arr_elems(new_arr)[i] = make_string(part);
        if (next) p = next + sep_len;
    }
    return make_array(new_arr);
}

int64_t php_pow(int64_t base_val, int64_t exp_val) {
    int64_t base = as_int(base_val);
    int64_t exp = as_int(exp_val);
    if (exp < 0) {
        // Negative exponent → 0 for int pow (PHP would return float, but we stay int)
        return make_int(0);
    }
    int64_t result = 1;
    int64_t b = base;
    int64_t e = exp;
    while (e > 0) {
        if (e & 1) result *= b;
        b *= b;
        e >>= 1;
    }
    return make_int(result);
}

int64_t php_cast_array(int64_t val) {
    int tag = get_tag(val);
    if (tag == TAG_ARRAY) return php_array_retain_value(val);
    if (tag == TAG_NULL) {
        return make_array(php_array_allocate(4));
    }
    // Wrap scalar as single-element array
    int64_t* arr = php_array_allocate(4);
    arr[0] = 1;
    arr_keys(arr)[0] = make_int(0);
    arr_elems(arr)[0] = php_array_retain_value(val);
    return make_array(arr);
}
