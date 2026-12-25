# phpkernel: C/asm shim + PHP compiled by aphp --freestanding.
.SUFFIXES:

APHP := ../../compiler/target/debug/aphp
CC := clang
LD := ld.lld

CFLAGS := -g -O2 -pipe -fno-omit-frame-pointer

# The kernel never uses FP/SIMD registers itself (userspace does; their
# state belongs to the user program), so no x87/MMX/SSE code may be emitted.
override CFLAGS += \
    -Wall -Wextra -std=gnu11 -nostdinc -ffreestanding \
    -fno-stack-protector -fno-stack-check -fno-lto -fno-PIC \
    -ffunction-sections -fdata-sections \
    -target x86_64-unknown-none-elf -m64 -march=x86-64 -mabi=sysv \
    -mno-80387 -mno-mmx -mno-sse -mno-sse2 -mno-red-zone -mcmodel=kernel

override CPPFLAGS := \
    -I src/c -I limine-protocol/include \
    -isystem freestanding-c-hdrs/include -MMD -MP

override LDFLAGS := \
    -m elf_x86_64 -nostdlib -static -z max-page-size=0x1000 \
    --gc-sections -T linker-scripts/x86_64.lds

override CFILES := $(shell find -L src/c cc-runtime/src -type f -name '*.c' | LC_ALL=C sort)
override SFILES := $(shell find -L src/c -type f -name '*.S' | LC_ALL=C sort)
override OBJ := $(addprefix obj/,$(CFILES:.c=.c.o) $(SFILES:.S=.S.o))

# aphp has no include/require: every PHP file is stitched into one unit,
# ctypes.php first (the extern signatures need its marker classes) and
# kmain.php last. Order among the rest doesn't matter.
override PHP_FILES := $(shell find -L src/php -type f -name '*.php' | LC_ALL=C sort)
override PHP_MIDDLE := $(filter-out src/php/ctypes.php src/php/kmain.php,$(PHP_FILES))
override PHP_UNIT := obj/kernel.php
override PHP_OBJ := obj/kernel.php.o

.PHONY: all
all: bin/kernel

-include $(OBJ:.o=.d)

bin/kernel: GNUmakefile linker-scripts/x86_64.lds $(OBJ) $(PHP_OBJ)
	@mkdir -p "$(dir $@)"
	$(LD) $(LDFLAGS) $(OBJ) $(PHP_OBJ) -o $@

# The vDSO: a tiny position-independent shared object for userspace,
# embedded into the kernel by src/c/vdso_image.c.
VDSO_CFLAGS := -target x86_64-unknown-linux-gnu -O2 -fPIC -ffreestanding \
    -fno-stack-protector -fno-builtin -mno-sse -mno-mmx -mno-red-zone \
    -fasynchronous-unwind-tables -Wall -Wextra

obj/vdso.so: src/vdso/vdso.c src/vdso/vdso.lds src/vdso/vdso.ver GNUmakefile
	@mkdir -p "$(dir $@)"
	$(CC) $(VDSO_CFLAGS) -c src/vdso/vdso.c -o obj/vdso.o
	$(LD) -shared -nostdlib -soname linux-vdso.so.1 --hash-style=both \
	    --eh-frame-hdr --build-id=none -z max-page-size=0x1000 \
	    -T src/vdso/vdso.lds --version-script src/vdso/vdso.ver \
	    obj/vdso.o -o $@.tmp
	llvm-objcopy --strip-debug $@.tmp $@
	rm -f $@.tmp

obj/src/c/vdso_image.c.o: obj/vdso.so

obj/%.c.o: %.c GNUmakefile
	@mkdir -p "$(dir $@)"
	$(CC) $(CFLAGS) $(CPPFLAGS) -c $< -o $@

obj/%.S.o: %.S GNUmakefile
	@mkdir -p "$(dir $@)"
	$(CC) $(CFLAGS) $(CPPFLAGS) -c $< -o $@

$(PHP_UNIT): $(PHP_FILES) GNUmakefile
	@mkdir -p "$(dir $@)"
	echo '<?php declare(strict_types=1);' > $@
	for f in src/php/ctypes.php $(PHP_MIDDLE) src/php/kmain.php; do \
		echo "// ---- $$f" >> $@; \
		sed '1{/^<?php/d}' $$f >> $@; \
	done

$(PHP_OBJ): $(PHP_UNIT) $(APHP)
	$(APHP) compile $(PHP_UNIT) -o $@ --freestanding

$(APHP): FORCE
	cd ../../compiler && cargo build -q

.PHONY: FORCE
FORCE:

.PHONY: clean
clean:
	rm -rf bin obj
