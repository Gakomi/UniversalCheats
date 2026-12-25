// One small function per entry of a table of virtual functions. Each one tells
// `universalcheats_enter` its number and goes on where that says. All registers
// that can hold arguments stay as they are.
#define SLOTS 1024

#if defined(__aarch64__)

    .text
    .hidden universalcheats_enter
    .globl universalcheats_thunks
    .hidden universalcheats_thunks
    .type universalcheats_thunks, %function
    .balign 8
universalcheats_thunks:
    .set index, 0
    .rept SLOTS
    mov w17, #index
    b common
    .set index, index + 1
    .endr
common:
    sub sp, sp, #208
    stp x0, x1, [sp, #0]
    stp x2, x3, [sp, #16]
    stp x4, x5, [sp, #32]
    stp x6, x7, [sp, #48]
    stp x8, x30, [sp, #64]
    stp q0, q1, [sp, #80]
    stp q2, q3, [sp, #112]
    stp q4, q5, [sp, #144]
    stp q6, q7, [sp, #176]
    mov w0, w17
    bl universalcheats_enter
    mov x16, x0
    ldp x0, x1, [sp, #0]
    ldp x2, x3, [sp, #16]
    ldp x4, x5, [sp, #32]
    ldp x6, x7, [sp, #48]
    ldp x8, x30, [sp, #64]
    ldp q0, q1, [sp, #80]
    ldp q2, q3, [sp, #112]
    ldp q4, q5, [sp, #144]
    ldp q6, q7, [sp, #176]
    add sp, sp, #208
    br x16

#elif defined(__arm__)

    .syntax unified
    .arch armv7-a
    .fpu neon
    .arm
    .text
    .hidden universalcheats_enter
    .globl universalcheats_thunks
    .hidden universalcheats_thunks
    .type universalcheats_thunks, %function
    .balign 8
universalcheats_thunks:
    .set index, 0
    .rept SLOTS
    movw ip, #index
    b common
    .set index, index + 1
    .endr
common:
    push {r0-r3, ip, lr}
    vpush {d0-d7}
    mov r0, ip
    bl universalcheats_enter
    mov ip, r0
    vpop {d0-d7}
    pop {r0-r3}
    ldr lr, [sp, #4]
    add sp, sp, #8
    bx ip

#elif defined(__x86_64__)

    .text
    .hidden universalcheats_enter
    .globl universalcheats_thunks
    .hidden universalcheats_thunks
    .type universalcheats_thunks, @function
    .balign 16
universalcheats_thunks:
    .set index, 0
    .rept SLOTS
    .balign 16
    movl $index, %r11d
    jmp common
    .set index, index + 1
    .endr
common:
    pushq %rdi
    pushq %rsi
    pushq %rdx
    pushq %rcx
    pushq %r8
    pushq %r9
    pushq %rax
    subq $128, %rsp
    movups %xmm0, 0(%rsp)
    movups %xmm1, 16(%rsp)
    movups %xmm2, 32(%rsp)
    movups %xmm3, 48(%rsp)
    movups %xmm4, 64(%rsp)
    movups %xmm5, 80(%rsp)
    movups %xmm6, 96(%rsp)
    movups %xmm7, 112(%rsp)
    movl %r11d, %edi
    call universalcheats_enter
    movq %rax, %r11
    movups 0(%rsp), %xmm0
    movups 16(%rsp), %xmm1
    movups 32(%rsp), %xmm2
    movups 48(%rsp), %xmm3
    movups 64(%rsp), %xmm4
    movups 80(%rsp), %xmm5
    movups 96(%rsp), %xmm6
    movups 112(%rsp), %xmm7
    addq $128, %rsp
    popq %rax
    popq %r9
    popq %r8
    popq %rcx
    popq %rdx
    popq %rsi
    popq %rdi
    jmp *%r11

#endif

    .section .note.GNU-stack, "", %progbits
