# phpkernel: kernel + initramfs + bootable ISO.
.SUFFIXES:

QEMU := qemu-system-x86_64
SMP ?= 4
OVMF_CODE := /usr/share/edk2/x64/OVMF_CODE.4m.fd
OVMF_VARS := /usr/share/edk2/x64/OVMF_VARS.4m.fd
# Userspace is built for the host's glibc, which may require x86-64-v3
# (AVX2): use KVM when available, else TCG's "max" CPU model.
QEMU_FLAGS := -M q35 -m 4G -smp $(SMP) -accel kvm -accel tcg -cpu max -serial stdio -no-reboot
# The window shows the framebuffer console (type into it via PS/2); the
# terminal stays attached to COM1. Both feed the same TTY.
QEMU_DISPLAY :=
USER_CC := gcc
USER_CFLAGS := -static -O2 -Wall
BUSYBOX_VER := 1.37.0
BUSYBOX_SHA256 := 3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4
OPENRC_VER := 0.64.4
OPENRC_SHA256 := 98248166607003d06ecb8d323d2f2da3e29d90fad39b1ffa4799a9e3eb87205c
LIBCAP_VER := 2.76
LIBCAP_SHA256 := 629da4ab29900d0f7fcc36227073743119925fd711c99a1689bbf5c9b40c8e6f

.PHONY: all
all: build/phpkernel.iso

.PHONY: kernel
kernel:
	$(MAKE) -C kernel

# ---- busybox (unmodified upstream, static) -----------------------------
build/busybox-$(BUSYBOX_VER).tar.bz2:
	mkdir -p build
	curl -fL -o $@.part https://busybox.net/downloads/busybox-$(BUSYBOX_VER).tar.bz2
	echo "$(BUSYBOX_SHA256)  $@.part" | sha256sum -c -
	mv $@.part $@

build/busybox: build/busybox-$(BUSYBOX_VER).tar.bz2 userspace/busybox.config
	rm -rf build/busybox-$(BUSYBOX_VER)
	tar -C build -xjf $<
	cp userspace/busybox.config build/busybox-$(BUSYBOX_VER)/.config
	yes "" | $(MAKE) -C build/busybox-$(BUSYBOX_VER) oldconfig >/dev/null
	$(MAKE) -C build/busybox-$(BUSYBOX_VER) -j$$(nproc) busybox
	cp build/busybox-$(BUSYBOX_VER)/busybox $@

# ---- libcap (static; OpenRC requires it on Linux) ---------------------
build/libcap-$(LIBCAP_VER).tar.xz:
	mkdir -p build
	curl -fL -o $@.part https://www.kernel.org/pub/linux/libs/security/linux-privs/libcap2/libcap-$(LIBCAP_VER).tar.xz
	echo "$(LIBCAP_SHA256)  $@.part" | sha256sum -c -
	mv $@.part $@

build/sysroot/usr/lib/libcap.a: build/libcap-$(LIBCAP_VER).tar.xz
	rm -rf build/libcap-$(LIBCAP_VER) build/sysroot
	tar -C build -xJf $<
	$(MAKE) -C build/libcap-$(LIBCAP_VER)/libcap -j$$(nproc) SHARED=no PAM_CAP=no \
		GOLANG=no prefix=/usr lib=lib DESTDIR=$(CURDIR)/build/sysroot install-static
	sed -i 's|^prefix=.*|prefix=$(CURDIR)/build/sysroot/usr|; s|^exec_prefix=.*|exec_prefix=$${prefix}|; s|^libdir=.*|libdir=$${prefix}/lib|; s|^includedir=.*|includedir=$${prefix}/include|' \
		build/sysroot/usr/lib/pkgconfig/libcap.pc

# ---- OpenRC (unmodified upstream, static, merged /usr) -----------------
build/openrc-$(OPENRC_VER).tar.gz:
	mkdir -p build
	curl -fL -o $@.part https://github.com/OpenRC/openrc/archive/refs/tags/$(OPENRC_VER).tar.gz
	echo "$(OPENRC_SHA256)  $@.part" | sha256sum -c -
	mv $@.part $@

# Installed into build/openrc-dest. Programs built from the same source
# (einfo/ewarn/..., mark_service_*) are identical: keep one copy and make
# the rest symlinks, since the ramfs has no hard links.
build/openrc-dest/.stamp: build/openrc-$(OPENRC_VER).tar.gz build/sysroot/usr/lib/libcap.a
	rm -rf build/openrc-$(OPENRC_VER) build/openrc-build build/openrc-dest
	tar -C build -xzf $<
	PKG_CONFIG_PATH=$(CURDIR)/build/sysroot/usr/lib/pkgconfig meson setup \
		build/openrc-build build/openrc-$(OPENRC_VER) \
		--prefix=/usr --bindir=bin --sbindir=bin --sysconfdir=/etc --libexecdir=lib \
		-Ddefault_library=static -Dprefer_static=true -Dc_link_args=-static \
		-Dpam=false -Dselinux=disabled -Daudit=disabled -Dpkgconfig=false \
		-Dbash-completions=false -Dzsh-completions=false -Dnewnet=false -Dsysvinit=false
	meson compile -C build/openrc-build
	DESTDIR=$(CURDIR)/build/openrc-dest meson install -C build/openrc-build --strip --quiet
	rm -rf build/openrc-dest/usr/share/man build/openrc-dest/usr/include build/openrc-dest/etc/runlevels
	# There is no networking, so nothing can provide "net".
	rm -f build/openrc-dest/etc/init.d/netmount build/openrc-dest/etc/conf.d/netmount
	cd build/openrc-dest && find . -type f -perm -u+x -exec sha256sum {} + | LC_ALL=C sort | \
		while read h f; do \
			if [ "$$h" = "$$ph" ]; then ln -sfr "$$pf" "$$f"; else ph=$$h; pf=$$f; fi; \
		done
	touch $@

# ---- initramfs ---------------------------------------------------------
# Merged-/usr layout: /bin, /sbin -> usr/bin. OpenRC goes in first, then
# every busybox applet not already provided is a symlink to usr/bin/busybox.
# /init is busybox init, which runs OpenRC from /etc/inittab.
override USER_SRC := $(wildcard userspace/*.c)

build/initramfs.cpio: $(USER_SRC) build/busybox build/openrc-dest/.stamp $(shell find userspace/root ! -type l 2>/dev/null) GNUmakefile userspace/mksys.sh $(shell find build/wl-root 2>/dev/null)
	rm -rf build/initramfs
	mkdir -p build/initramfs/usr/bin
	cp -a build/openrc-dest/. build/initramfs/
	rm -f build/initramfs/.stamp
	mkdir -p build/initramfs/run
	if [ -d userspace/root ]; then cp -a userspace/root/. build/initramfs/; fi
	rm -f build/initramfs/root/.keep
	cp build/busybox build/initramfs/usr/bin/busybox
	for a in $$(build/busybox --list); do \
		[ -e build/initramfs/usr/bin/$$a ] || ln -s busybox build/initramfs/usr/bin/$$a; \
	done
	$(USER_CC) $(USER_CFLAGS) userspace/abitest.c -o build/initramfs/usr/bin/abitest
	$(USER_CC) $(USER_CFLAGS) userspace/hello.c -o build/initramfs/usr/bin/hello
	# Dynamically linked programs: the host's glibc and ld.so.
	mkdir -p build/initramfs/usr/lib
	ln -s usr/lib build/initramfs/lib
	ln -s usr/lib build/initramfs/lib64
	if [ -d build/wl-root ]; then cp -a build/wl-root/. build/initramfs/; fi
	for l in ld-linux-x86-64.so.2 libc.so.6 libm.so.6; do \
		[ -e build/initramfs/usr/lib/$$l ] || cp -L /usr/lib/$$l build/initramfs/usr/lib/$$l; \
	done
	$(USER_CC) -O2 -Wall userspace/hello.c -o build/initramfs/usr/bin/hello-dyn
	$(USER_CC) -O2 -Wall -pthread userspace/abitest.c -o build/initramfs/usr/bin/abitest-dyn
	$(USER_CC) -O2 -Wall -pthread userspace/kotest.c -o build/initramfs/usr/bin/kotest
	$(USER_CC) -O2 -Wall userspace/ptytest.c -o build/initramfs/usr/bin/ptytest
	$(USER_CC) -O2 userspace/udevtest.c -o build/initramfs/usr/bin/udevtest
	$(USER_CC) -O2 -static userspace/ktrace.c -o build/initramfs/usr/bin/ktrace
	$(USER_CC) -O2 userspace/evdump.c -o build/initramfs/usr/bin/evdump
	sh userspace/mksys.sh build/initramfs
	ln -s usr/bin build/initramfs/bin
	ln -s usr/bin build/initramfs/sbin
	ln -s bin build/initramfs/usr/sbin
	ln -s usr/bin/busybox build/initramfs/init
	ln -s motd build/initramfs/etc/motd-link
	cd build/initramfs && find . | LC_ALL=C sort | cpio -o -H newc --owner=0:0 --quiet > ../initramfs.cpio

# ---- ISO ---------------------------------------------------------------
build/phpkernel.iso: kernel build/initramfs.cpio limine.conf
	rm -rf build/iso_root
	mkdir -p build/iso_root/boot/limine build/iso_root/EFI/BOOT
	cp kernel/bin/kernel build/initramfs.cpio build/iso_root/boot/
	cp limine.conf limine-binary/limine-bios.sys limine-binary/limine-bios-cd.bin \
		limine-binary/limine-uefi-cd.bin build/iso_root/boot/limine/
	cp limine-binary/BOOTX64.EFI build/iso_root/EFI/BOOT/
	xorriso -as mkisofs -R -r -J -b boot/limine/limine-bios-cd.bin \
		-no-emul-boot -boot-load-size 4 -boot-info-table -hfsplus \
		-apm-block-size 2048 --efi-boot boot/limine/limine-uefi-cd.bin \
		-efi-boot-part --efi-boot-image --protective-msdos-label \
		build/iso_root -o $@ 2>/dev/null
	limine-binary/limine bios-install $@ 2>/dev/null
	rm -rf build/iso_root

# ---- run ---------------------------------------------------------------
.PHONY: run
run: build/phpkernel.iso
	cp $(OVMF_VARS) build/ovmf_vars.fd
	$(QEMU) $(QEMU_FLAGS) \
		-drive if=pflash,format=raw,file=$(OVMF_CODE),readonly=on \
		-drive if=pflash,format=raw,file=build/ovmf_vars.fd \
		-cdrom build/phpkernel.iso $(QEMU_DISPLAY)

.PHONY: run-bios
run-bios: build/phpkernel.iso
	$(QEMU) $(QEMU_FLAGS) -cdrom build/phpkernel.iso $(QEMU_DISPLAY)

# Serial console only, no window.
.PHONY: run-headless
run-headless: QEMU_DISPLAY := -display none
run-headless: run

.PHONY: clean
clean:
	$(MAKE) -C kernel clean
	rm -rf build/initramfs build/initramfs.cpio build/phpkernel.iso build/ovmf_vars.fd

# Also drop the busybox download and build.
.PHONY: distclean
distclean: clean
	rm -rf build
