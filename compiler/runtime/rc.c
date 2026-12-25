#include <stdint.h>
#include <stdlib.h>
#include <string.h>

// All heap-allocated values (strings, arrays, objects) have this layout:
//   [destructor (pointer)] [rc (i64)] [data...]
// Keeping the reference count immediately before data preserves the common
// ptr-8 lookup; the extra word lets container values release owned children.

// Allocate a new heap value with RC=1.
// data_size: size of the data portion (excluding the allocation header)
typedef void (*rc_destructor)(void*);
typedef struct {
    rc_destructor destructor;
    int64_t refcount;
} rc_header;
typedef struct rc_entry {
    void* data;
    struct rc_entry* next;
} rc_entry;

// A side registry lets value-level helpers test provenance without reading
// memory before a pointer that might refer to an immutable global string.
static rc_entry* rc_allocations;

static rc_entry** rc_find_entry(void* data) {
    rc_entry** entry = &rc_allocations;
    while (*entry && (*entry)->data != data) entry = &(*entry)->next;
    return entry;
}

void* rc_alloc_with_destructor(int64_t data_size, rc_destructor destructor);

void* rc_alloc(int64_t data_size) {
    return rc_alloc_with_destructor(data_size, NULL);
}

void* rc_alloc_with_destructor(int64_t data_size, rc_destructor destructor) {
    rc_header* block = (rc_header*)malloc(sizeof(rc_header) + (size_t)data_size);
    if (!block) {
        abort();
    }
    block->destructor = destructor;
    block->refcount = 1;
    void* data = block + 1;
    rc_entry* entry = (rc_entry*)malloc(sizeof(rc_entry));
    if (!entry) {
        free(block);
        abort();
    }
    entry->data = data;
    entry->next = rc_allocations;
    rc_allocations = entry;
    return data;
}

// Reallocate a heap value (for array growth).
// ptr: current data pointer (points past RC)
// new_data_size: new total size of the data portion
void* rc_realloc(void* ptr, int64_t new_data_size) {
    if (!ptr) {
        return rc_alloc(new_data_size);
    }
    rc_entry** entry = rc_find_entry(ptr);
    if (!*entry) abort();
    rc_header* block = ((rc_header*)ptr) - 1;
    rc_header* new_block = (rc_header*)realloc(block, sizeof(rc_header) + (size_t)new_data_size);
    if (!new_block) {
        abort();
    }
    void* data = new_block + 1;
    (*entry)->data = data;
    return data;
}

// Increment reference count.
void rc_retain(void* ptr) {
    if (!ptr) return;
    if (!*rc_find_entry(ptr)) return;
    rc_header* header = ((rc_header*)ptr) - 1;
    header->refcount++;
}

// Decrement reference count. Free if RC reaches 0.
void rc_release(void* ptr) {
    if (!ptr) return;
    rc_entry** entry = rc_find_entry(ptr);
    if (!*entry) return;
    rc_header* header = ((rc_header*)ptr) - 1;
    if (header->refcount <= 0) return;
    header->refcount--;
    if (header->refcount <= 0) {
        rc_entry* removed = *entry;
        *entry = removed->next;
        free(removed);
        // Clear the count before destroying children so accidental cycles do
        // not recursively invoke this destructor forever.
        header->refcount = 0;
        if (header->destructor) header->destructor(ptr);
        free(header);
    }
}

int rc_is_managed(void* ptr) {
    return ptr != NULL && *rc_find_entry(ptr) != NULL;
}

void rc_retain_if_managed(void* ptr) {
    rc_retain(ptr);
}

void rc_release_if_managed(void* ptr) {
    rc_release(ptr);
}

int64_t rc_refcount(void* ptr) {
    if (!ptr || !*rc_find_entry(ptr)) return 0;
    return (((rc_header*)ptr) - 1)->refcount;
}

// Copy a plain C string (e.g. returned from an `extern function` call) into a
// fresh rc-managed block, so it can be treated like any other PHP string.
// Needed because the pointer clang hands back isn't rc_alloc'd — storing it
// as-is and later rc_release-ing it would free memory that was never ours.
void* rc_string_from_cstr(const char* s) {
    if (!s) s = "";
    size_t len = strlen(s);
    void* p = rc_alloc((int64_t)len + 1);
    memcpy(p, s, len + 1);
    return p;
}
