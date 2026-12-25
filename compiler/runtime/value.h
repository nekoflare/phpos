#ifndef APHP_VALUE_H
#define APHP_VALUE_H

#include <stdint.h>

// ============================================================
// aPHP Tagged Value System
//
// All values are i64. The LOW 3 bits encode the type; the rest is payload.
//   - TAG_INT:    signed integer in the top 61 bits (v >> 3)
//   - TAG_STRING: pointer to null-terminated char* (userspace)
//   - TAG_ARRAY:  pointer to array struct
//   - TAG_OBJECT: pointer to object struct
//   - TAG_BOOL:   0 or 1, shifted up by 3 bits same as an int
//   - TAG_NULL:   always the literal value 0
//
// Pointers are tagged by OR-ing the tag into their low 3 bits, never by
// touching anything above that — malloc (and therefore rc_alloc, which
// returns malloc_block + 16) always returns addresses aligned to at least 8
// bytes, so those 3 bits are guaranteed zero on any real pointer going in.
// Unboxing just masks them back off: `as_ptr` never looks at, assumes
// anything about, or discards a single bit of the address itself. This is
// deliberately different from an earlier version of this scheme that kept
// the tag in the top 16 bits and masked pointers down to 48 bits — that
// silently truncated any pointer living above 2^48, which is every kernel
// (canonical high-half) address. Low-bit tagging never has that problem:
// it doesn't care how big the address is, only that it's 8-byte aligned.
// String literals must be emitted with alignment >= 8 for the same reason
// (see codegen's emit_global_string).
// ============================================================

#define TAG_MASK    0x7

#define TAG_NULL    0
#define TAG_INT     1
#define TAG_STRING  2
#define TAG_ARRAY   3
#define TAG_OBJECT  4
#define TAG_BOOL    5

// ============================================================
// Value creation (boxing)
// ============================================================

static inline int64_t make_int(int64_t n) {
    return (n << 3) | TAG_INT;
}

static inline int64_t make_string(void* p) {
    return (int64_t)p | TAG_STRING;
}

static inline int64_t make_array(void* p) {
    return (int64_t)p | TAG_ARRAY;
}

static inline int64_t make_object(void* p) {
    return (int64_t)p | TAG_OBJECT;
}

static inline int64_t make_bool(int64_t b) {
    return ((b & 1) << 3) | TAG_BOOL;
}

static inline int64_t make_null(void) {
    return 0;
}

// ============================================================
// Value extraction (unboxing)
// ============================================================

// Extract integer value. Arithmetic shift sign-extends automatically.
static inline int64_t as_int(int64_t v) {
    return v >> 3;
}

// Extract pointer value — just masks off the tag, never touches the rest.
static inline void* as_ptr(int64_t v) {
    return (void*)(v & ~(int64_t)TAG_MASK);
}

// ============================================================
// Type checking
// ============================================================

static inline int get_tag(int64_t v) {
    return (int)(v & TAG_MASK);
}

static inline int is_null_val(int64_t v) {
    return v == 0;
}

static inline int is_int_val(int64_t v) {
    return get_tag(v) == TAG_INT;
}

static inline int is_string_val(int64_t v) {
    return get_tag(v) == TAG_STRING;
}

static inline int is_array_val(int64_t v) {
    return get_tag(v) == TAG_ARRAY;
}

static inline int is_object_val(int64_t v) {
    return get_tag(v) == TAG_OBJECT;
}

static inline int is_bool_val(int64_t v) {
    return get_tag(v) == TAG_BOOL;
}

static inline int is_numeric_val(int64_t v) {
    int tag = get_tag(v);
    return tag == TAG_INT || tag == TAG_BOOL;
}

// ============================================================
// Boolean coercion (PHP truthiness)
// ============================================================

static inline int to_bool(int64_t v) {
    int tag = get_tag(v);
    switch (tag) {
        case TAG_NULL:  return 0;
        case TAG_BOOL:  return (int)((v >> 3) & 1);
        case TAG_INT:   return as_int(v) != 0;
        case TAG_STRING: {
            const char* s = (const char*)as_ptr(v);
            return (s && s[0] != '\0') ? 1 : 0;
        }
        case TAG_ARRAY: {
            // Check count > 0
            int64_t* ptr = (int64_t*)as_ptr(v);
            return ptr ? (ptr[0] > 0 ? 1 : 0) : 0;
        }
        case TAG_OBJECT: return 1; // objects are always truthy
        default: return 0;
    }
}

#endif // APHP_VALUE_H
