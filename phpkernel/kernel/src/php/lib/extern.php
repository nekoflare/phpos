<?php
// Bindings to src/c/*.c and entry.S. Every value is a 64-bit integer as
// seen by C; aphp ints are 61-bit, so never move raw data through these:
// use kmemcpy/kmemset for bulk bytes.

// raw memory
#[Extern] function rd8(clong $a): clong {}
#[Extern] function rd16(clong $a): clong {}
#[Extern] function rd32(clong $a): clong {}
#[Extern] function rd64(clong $a): clong {}
#[Extern] function wr8(clong $a, clong $v): void {}
#[Extern] function wr16(clong $a, clong $v): void {}
#[Extern] function wr32(clong $a, clong $v): void {}
#[Extern] function wr64(clong $a, clong $v): void {}
#[Extern] function kmemcpy(clong $dst, clong $src, clong $n): void {}
#[Extern] function kmemset(clong $dst, clong $val, clong $n): void {}
#[Extern] function cstr_ptr(cstr $s): clong {}

// port I/O
#[Extern] function inb(clong $port): clong {}
#[Extern] function inw(clong $port): clong {}
#[Extern] function inl(clong $port): clong {}
#[Extern] function outb(clong $port, clong $v): void {}
#[Extern] function outw(clong $port, clong $v): void {}
#[Extern] function outl(clong $port, clong $v): void {}

// CPU
#[Extern] function read_cr0(): clong {}
#[Extern] function read_cr2(): clong {}
#[Extern] function read_cr3(): clong {}
#[Extern] function read_cr4(): clong {}
#[Extern] function write_cr0(clong $v): void {}
#[Extern] function write_cr3(clong $v): void {}
#[Extern] function write_cr4(clong $v): void {}
#[Extern] function rdmsr(clong $msr): clong {}
#[Extern] function wrmsr(clong $msr, clong $v): void {}
#[Extern] function xsetbv(clong $idx, clong $v): void {}
#[Extern] function invlpg(clong $va): void {}
#[Extern] function cpuid_reg(clong $leaf, clong $sub, clong $reg): clong {}
#[Extern] function rdtsc(): clong {}
#[Extern] function cpu_halt(): void {}
#[Extern] function cpu_cli(): void {}
#[Extern] function cpu_sti(): void {}
#[Extern] function cpu_pause(): void {}
#[Extern] function fpu_reset(): void {}

// descriptor tables, stacks, trap glue
#[Extern] function gdt_addr(): clong {}
#[Extern] function tss_addr(): clong {}
#[Extern] function idt_addr(): clong {}
#[Extern] function trap_stack_top(): clong {}
#[Extern] function fault_stack_top(): clong {}
#[Extern] function load_gdt(clong $code, clong $data, clong $tss): void {}
#[Extern] function load_idt(): void {}
#[Extern] function isr_stub_addr(clong $vector): clong {}
#[Extern] function syscall_entry_addr(): clong {}
#[Extern] function set_syscall_stack(clong $top): void {}
#[Extern] function trap_frame(): clong {}
#[Extern] function enter_frame(clong $frame): void {}

// Limine boot info
#[Extern] function boot_revision_ok(): clong {}
#[Extern] function boot_hhdm(): clong {}
#[Extern] function boot_memmap_count(): clong {}
#[Extern] function boot_memmap_base(clong $i): clong {}
#[Extern] function boot_memmap_len(clong $i): clong {}
#[Extern] function boot_memmap_type(clong $i): clong {}
#[Extern] function boot_module_count(): clong {}
#[Extern] function boot_module_addr(clong $i): clong {}
#[Extern] function boot_module_size(clong $i): clong {}
#[Extern] function boot_module_path(clong $i): clong {}
#[Extern] function boot_cmdline(): clong {}

// framebuffer + console tables (boot.c, console.c)
#[Extern] function boot_fb_addr(): clong {}
#[Extern] function boot_fb_width(): clong {}
#[Extern] function boot_fb_height(): clong {}
#[Extern] function boot_fb_pitch(): clong {}
#[Extern] function boot_fb_bpp(): clong {}
#[Extern] function boot_fb_format(): clong {}
#[Extern] function font_glyph(clong $c): clong {}
#[Extern] function con_cells_addr(): clong {}
#[Extern] function con_cells_max(): clong {}
#[Extern] function con_palette_addr(): clong {}
#[Extern] function con_params_addr(): clong {}
#[Extern] function kmemset32(clong $dst, clong $val, clong $n): void {}
#[Extern] function kmemmove(clong $dst, clong $src, clong $n): void {}
#[Extern] function kbd_map(clong $sc, clong $shift): clong {}
#[Extern] function con_inq_addr(): clong {}

// tasks, FPU, signal frames (cpu.c, entry.S)
#[Extern] function switch_stack(clong $save, clong $rsp): void {}
#[Extern] function fork_entry_addr(): clong {}
#[Extern] function cpu_idle(): void {}
#[Extern] function fpu_set_xsave(clong $on, clong $xcr0): void {}
#[Extern] function fpu_area_size(): clong {}
#[Extern] function fpu_save(clong $area): void {}
#[Extern] function fpu_restore(clong $area): void {}
#[Extern] function fpu_sanitize(clong $area): void {}
#[Extern] function sig_save_regs(clong $frame, clong $sc): void {}
#[Extern] function sig_restore_regs(clong $frame, clong $sc): void {}
#[Extern] function kernel_text_start(): clong {}
#[Extern] function kernel_text_end(): clong {}
#[Extern] function lapic_disable(): void {}
#[Extern] function cpu_ident(clong $vendor, clong $brand): void {}
#[Extern] function klog_ring_addr(): clong {}

// multiprocessing (smp.c)
#[Extern] function cpu_id(): clong {}
#[Extern] function smp_ncpu(): clong {}
#[Extern] function smp_cur(clong $c): clong {}
#[Extern] function smp_set_cur(clong $c, clong $t): void {}
#[Extern] function smp_online(clong $c): clong {}
#[Extern] function smp_apic_id(clong $c): clong {}
#[Extern] function smp_prepare(clong $kcr3, clong $tsc_hz): clong {}
#[Extern] function smp_start_ap(clong $c, clong $stack_top): void {}
#[Extern] function smp_ap_lapic(): void {}
#[Extern] function smp_set_online(clong $c): void {}
#[Extern] function smp_idle_halt(clong $c): void {}
#[Extern] function smp_kick_idle(clong $n): void {}
#[Extern] function smp_kick_cpu(clong $c): void {}
#[Extern] function smp_tlb_shootdown(clong $pml4): void {}
#[Extern] function smp_kgen_bump(): void {}
#[Extern] function idle_entry_addr(): clong {}
#[Extern] function vdso_image(): clong {}
#[Extern] function vdso_image_size(): clong {}
