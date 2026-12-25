// The vDSO image (built from src/vdso by the GNUmakefile), embedded so
// exec can map it into every process (src/php/kernel/vdso.php).
#include <stdint.h>

__asm__(
    ".section .rodata\n"
    ".balign 16\n"
    "vdso_blob_start:\n"
    ".incbin \"obj/vdso.so\"\n"
    "vdso_blob_end:\n"
    ".previous\n");

extern const char vdso_blob_start[], vdso_blob_end[];

int64_t vdso_image(void) { return (int64_t)vdso_blob_start; }
int64_t vdso_image_size(void) { return vdso_blob_end - vdso_blob_start; }
