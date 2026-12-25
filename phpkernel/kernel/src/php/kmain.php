<?php
// Boot: bring up the CPU and memory, unpack the initramfs, then become
// init (pid 1), the first user process, just like Linux.

final class Boot
{
    public static int $init = 0;     // init= / rdinit= value (kernel buffer)
    public static int $initlen = 0;
}

// Find "rdinit=" or "init=" on the kernel command line.
function cmdline_parse(): void
{
    $c = boot_cmdline();
    if ($c == 0) {
        return;
    }
    $i = 0;
    while (rd8($c + $i) != 0) {
        while (rd8($c + $i) == 32) {
            $i++;
        }
        $s = $i;
        while (rd8($c + $i) != 0 && rd8($c + $i) != 32) {
            $i++;
        }
        $vs = -1;
        if ($i - $s > 7 && mem_eq_str($c + $s, 7, "rdinit=")) {
            $vs = $s + 7;
        } else if ($i - $s > 5 && mem_eq_str($c + $s, 5, "init=")) {
            $vs = $s + 5;
        }
        if ($vs >= 0 && $i - $vs < PATH_MAX) {
            if (Boot::$init == 0) {
                Boot::$init = kpage_alloc(1);
            }
            Boot::$initlen = $i - $vs;
            kmemcpy(Boot::$init, $c + $vs, $i - $vs);
        }
    }
}

function try_exec(int $p, int $n, int $frame): bool
{
    kmemcpy(Path::$src, $p, $n);
    $ino = path_walk($n, true);
    if ($ino < 0) {
        return false;
    }
    $r = exec_kernel($ino, $p, $n, $frame);
    if ($r < 0) {
        klog("Failed to execute ");
        kputmem($p, $n);
        kputs(" (error ");
        kput_dec($r);
        kputs(")\n");
        return false;
    }
    return true;
}

function try_exec_lit(string $s, int $frame): bool
{
    $p = cstr_ptr($s);
    return try_exec($p, kstrlen($p), $frame);
}

function start_init(): void
{
    $t = task_create_init();
    $frame = task_frame($t);
    $ok = false;
    if (Boot::$initlen > 0) {
        $ok = try_exec(Boot::$init, Boot::$initlen, $frame);
    }
    if (!$ok) {
        $ok = try_exec_lit("/init", $frame)
            || try_exec_lit("/sbin/init", $frame)
            || try_exec_lit("/etc/init", $frame)
            || try_exec_lit("/bin/init", $frame)
            || try_exec_lit("/bin/sh", $frame);
    }
    if (!$ok) {
        kpanic("No working init found.");
        return;
    }
    klog("Run ");
    kputmem(Exec::$fname, Exec::$fnlen);
    kputs(" as init process\n");
    // Initial fds 0, 1, 2 on /dev/console.
    $con = ramfs_find_str("dev/console");
    vfs_open($con, O_RDWR);
    vfs_open($con, O_RDWR);
    vfs_open($con, O_RDWR);
    enter_frame($frame);
}

#[Export] function kmain_php(): void
{
    cpu_cli();
    serial_init();
    fbcon_init();
    tsc_calibrate();
    kputs("\n");
    klog("phpkernel 0.2.0 (aphp, x86_64) - Linux ABI\n");
    if (boot_revision_ok() == 0) {
        kpanic("Limine base revision 6 not supported by bootloader");
    }
    $c = boot_cmdline();
    if ($c != 0) {
        klog("Command line: ");
        kputz($c);
        kputs("\n");
    }
    gdt_init();
    idt_init();
    pic_init();
    fpu_init();
    syscall_init();
    klog("x86/fpu: XCR0 ");
    kput_hex(Cpu::$xcr0);
    kputs(", TSC ");
    kput_dec(intdiv(Clock::$hz, 1000000));
    kputs(" MHz\n");
    rtc_init();
    if (Fb::$on) {
        klog("Console: colour fbcon ");
        kput_dec(Fb::$cols);
        kputs("x");
        kput_dec(Fb::$rows);
        kputs(" (");
        kput_dec(Fb::$w);
        kputs("x");
        kput_dec(Fb::$h);
        kputs(" framebuffer)\n");
    }

    pmm_init();
    vmm_init();
    kwin_init();
    klog("Memory: ");
    kput_dec(Pmm::$total * 4);
    kputs("K available\n");

    proc_init();
    path_init();
    fd_init();
    tty_init();
    random_init();
    syscall_init_state();
    ramfs_init();
    mount_init();
    pipe_init();
    kobj_init();
    task_init();
    smp_init();
    vdso_init();
    signal_init();
    kbd_init();
    mouse_init();
    timer_init();
    serial_irq_enable();
    pic_unmask();
    cmdline_parse();
    start_init();
}
