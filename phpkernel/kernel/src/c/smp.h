#pragma once
#include <stdint.h>

// Highest number of CPUs brought up (entry.S has its own copy for the
// syscall stubs). Affinity masks are PHP ints, so stay below 61.
#define MAX_CPUS 32

int64_t cpu_id(void);
