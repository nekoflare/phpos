<?php
// Every entry into the kernel lands here (see src/c/entry.S for the frame
// layout). Vector 256 is the `syscall` instruction.

const F_R15 = 0;
const F_R14 = 8;
const F_R13 = 16;
const F_R12 = 24;
const F_R11 = 32;
const F_R10 = 40;
const F_R9 = 48;
const F_R8 = 56;
const F_RBP = 64;
const F_RDI = 72;
const F_RSI = 80;
const F_RDX = 88;
const F_RCX = 96;
const F_RBX = 104;
const F_RAX = 112;
const F_VEC = 120;
const F_ERR = 128;
const F_RIP = 136;
const F_CS = 144;
const F_RFLAGS = 152;
const F_RSP = 160;
const F_SS = 168;
const FRAME_SIZE = 176;

#[Export] function trap_php(): void
{
    $f = trap_frame();
    $vec = rd64($f + F_VEC);
    $user = (rd64($f + F_CS) & 3) == 3;
    if ($vec == 256) {
        syscall_dispatch($f);
        return;
    }
    if ($vec == VEC_TIMER) {
        ap_tick($user);
    } else if ($vec == VEC_RESCHED) {
        // Woken from idle, or kicked to notice a signal or an affinity change.
        if ($user && !task_allowed(Sched::$cur, Smp::$cpu)) {
            schedule();
        }
    } else if ($vec >= 32 && $vec < 48) {
        irq($vec - 32, $user);
    } else if ($vec == 14) {
        $addr = read_cr2();
        $write = (rd64($f + F_ERR) & 2) != 0;
        if ($addr >= 0 && $addr < USER_TOP && Proc::$mm != 0 && mm_fault($addr, $write)) {
            return;   // resolved: retry the access
        }
        if (!$user) {
            if ($addr >= 0 && $addr < USER_TOP && Proc::$mm != 0) {
                // A bad user pointer the syscall didn't check: Linux would
                // return EFAULT; without fixup tables, kill the process.
                klog("");
                kputz(Proc::$exe);
                kputs(": kernel access to bad user address ");
                kput_hex($addr);
                kputs(" at ");
                kput_hex(rd64($f + F_RIP));
                kputs("\n");
                group_exit(SIGSEGV);
            }
            kernel_fault($f);
            return;
        }
        force_signal(SIGSEGV, $addr);
    } else if ($vec < 32) {
        if (!$user) {
            kernel_fault($f);
            return;
        }
        force_signal(exception_signal($vec), rd64($f + F_RIP));
    }
    if ($user) {
        do_signal($f, -1, 0);
    }
}

// Legacy PIC lines in use: 0 timer, 1 keyboard, 4 COM1.
function irq(int $line, bool $user): void
{
    if ($line == 0) {
        outb(0x20, 0x20);
        timer_tick($user);
        return;
    }
    if ($line == 1 || $line == 4) {
        outb(0x20, 0x20);
        tty_rx_poll();
        return;
    }
    if ($line == 12) {
        outb(0xA0, 0x20);
        outb(0x20, 0x20);
        tty_rx_poll();
        return;
    }
    // Anything else is masked; a spurious IRQ 7/15 needs no EOI.
}

function exception_signal(int $vec): int
{
    if ($vec == 0 || $vec == 16 || $vec == 19) {
        return SIGFPE;
    }
    if ($vec == 1 || $vec == 3) {
        return SIGTRAP;
    }
    if ($vec == 6) {
        return SIGILL;
    }
    if ($vec == 17) {
        return SIGBUS;
    }
    return SIGSEGV;
}

function exception_name(int $vec): string
{
    switch ($vec) {
        case 0: return "divide error";
        case 1: return "debug";
        case 2: return "NMI";
        case 3: return "int3";
        case 4: return "overflow";
        case 5: return "bounds";
        case 6: return "invalid opcode";
        case 7: return "device not available";
        case 8: return "double fault";
        case 10: return "invalid TSS";
        case 11: return "segment not present";
        case 12: return "stack segment";
        case 13: return "general protection fault";
        case 14: return "page fault";
        case 16: return "coprocessor error";
        case 17: return "alignment check";
        case 18: return "machine check";
        case 19: return "SIMD exception";
    }
    return "exception";
}

function dump_reg(string $name, int $v): void
{
    kputs($name);
    kputs(": ");
    kput_hex_w($v, 16);
}

function kernel_fault(int $f): void
{
    $vec = rd64($f + F_VEC);
    klog("BUG: ");
    kputs(exception_name($vec));
    kputs(" in kernel mode, error ");
    kput_hex(rd64($f + F_ERR));
    if ($vec == 14) {
        kputs(", address ");
        kput_hex(read_cr2());
    }
    kputs("\n");
    dump_reg("RIP", rd64($f + F_RIP));
    dump_reg(" RSP", rd64($f + F_RSP));
    dump_reg(" RFLAGS", rd64($f + F_RFLAGS));
    kputs("\n");
    dump_reg("RAX", rd64($f + F_RAX));
    dump_reg(" RBX", rd64($f + F_RBX));
    dump_reg(" RCX", rd64($f + F_RCX));
    kputs("\n");
    dump_reg("RDX", rd64($f + F_RDX));
    dump_reg(" RSI", rd64($f + F_RSI));
    dump_reg(" RDI", rd64($f + F_RDI));
    kputs("\n");
    dump_reg("RBP", rd64($f + F_RBP));
    dump_reg(" R8 ", rd64($f + F_R8));
    dump_reg(" R9 ", rd64($f + F_R9));
    kputs("\n");
    dump_reg("CR3", read_cr3());
    dump_reg(" CS ", rd64($f + F_CS));
    kputs("\n");
    // Heuristic call trace: kernel text addresses found on the stack.
    kputs("Call Trace (stack scan):\n");
    $sp = rd64($f + F_RSP);
    $i = 0;
    $shown = 0;
    while ($i < 512 && $shown < 24) {
        $v = rd64($sp + $i * 8);
        if ($v >= kernel_text_start() && $v < kernel_text_end()) {
            kputs(" ");
            kput_hex_w($v, 16);
            $shown++;
            if ($shown % 4 == 0) {
                kputs("\n");
            }
        }
        $i++;
    }
    kputs("\n");
    kpanic("fatal exception in kernel");
}

