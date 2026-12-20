/*
 * Trap entry/exit. Every way into the kernel (exception, IRQ, syscall)
 * builds the same frame, so PHP has one register layout to deal with:
 *
 *   off  field         off  field
 *     0  r15           112  rax
 *     8  r14           120  vector (256 = syscall)
 *    16  r13           128  error code
 *    24  r12           136  rip
 *    32  r11           144  cs
 *    40  r10           152  rflags
 *    48  r9            160  rsp
 *    56  r8            168  ss
 *    64  rbp
 *    72  rdi
 *    80  rsi
 *    88  rdx
 *    96  rcx
 *   104  rbx            176  sizeof(frame)
 *
 * Every exit goes through iretq, which restores rip/cs/rflags/rsp/ss.
 */

    .text

/* Vectors that push an error code themselves. */
#define HAS_ERR(v) ((v) == 8 || (v) == 10 || (v) == 11 || (v) == 12 || \
                    (v) == 13 || (v) == 14 || (v) == 17 || (v) == 21 || \
                    (v) == 29 || (v) == 30)

/* 256 stubs, 16 bytes apart: isr_stub_addr(v) = isr_stubs + 16*v. */
    .balign 16
    .globl isr_stubs
isr_stubs:
    .set vec, 0
    .rept 256
    .balign 16
    .if !HAS_ERR(vec)
    pushq $0
    .endif
    pushq $vec
    jmp trap_common
    .set vec, vec + 1
    .endr

trap_common:
    pushq %rax
    pushq %rbx
    pushq %rcx
    pushq %rdx
    pushq %rsi
    pushq %rdi
    pushq %rbp
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    cld
    movq %rsp, %rdi
    call trap_entry_c
    .globl trap_return
trap_return:
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rbp
    popq %rdi
    popq %rsi
    popq %rdx
    popq %rcx
    popq %rbx
    popq %rax
    addq $16, %rsp
    iretq

/*
 * `syscall`: rcx = user rip, r11 = user rflags, IF/DF/TF/AC already
 * cleared via IA32_FMASK. Single CPU, so plain globals are enough for the
 * stack swap (no swapgs / per-CPU area yet). Selectors match the GDT built
 * in PHP: user cs 0x2b, user ss 0x23.
 */
    .globl syscall_entry
syscall_entry:
    movq %rsp, syscall_user_rsp(%rip)
    movq syscall_kernel_rsp(%rip), %rsp
    pushq $0x23
    pushq syscall_user_rsp(%rip)
    pushq %r11
    pushq $0x2b
    pushq %rcx
    pushq $0
    pushq $256
    jmp trap_common

/*
 * switch_stack(&save_rsp, new_rsp): the context switch. Saves the
 * callee-saved registers on the current kernel stack, parks its rsp in
 * *save_rsp and resumes whatever stack new_rsp points at. A fresh task's
 * stack is built to "return" into fork_entry, which leaves the kernel
 * through its trap frame.
 */
    .globl switch_stack
switch_stack:
    pushq %rbp
    pushq %rbx
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    movq %rsp, (%rdi)
    movq %rsi, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %rbx
    popq %rbp
    ret

    .globl fork_entry
fork_entry:
    jmp trap_return

/* enter_frame(frame): load a complete frame and iretq into it. */
    .globl enter_frame
enter_frame:
    movq %rdi, %rsp
    jmp trap_return

    .section .note.GNU-stack, "", @progbits
