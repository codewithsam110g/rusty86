; Prints the primes below 100, separated by spaces, by trial division.
; Exercises DIV, CALL/RET, conditional jumps and the stack.
cpu 8086
org 0x100

    mov bx, 2               ; candidate
candidate:
    cmp bx, 100
    jae finished
    mov cx, 2               ; divisor
try:
    mov ax, cx
    mul cx                  ; divisor squared
    cmp ax, bx
    ja prime
    mov ax, bx
    xor dx, dx
    div cx
    test dx, dx
    jz not_prime
    inc cx
    jmp try
prime:
    mov ax, bx
    call print_number
    mov dl, ' '
    mov ah, 0x02
    int 0x21
not_prime:
    inc bx
    jmp candidate
finished:
    mov dl, 13
    mov ah, 0x02
    int 0x21
    mov dl, 10
    int 0x21
    mov ax, 0x4c00
    int 0x21

; Prints AX in decimal. Keeps BX and CX.
print_number:
    push bx
    push cx
    mov bx, 10
    xor cx, cx
.divide:
    xor dx, dx
    div bx
    push dx
    inc cx
    test ax, ax
    jnz .divide
.print:
    pop dx
    add dl, '0'
    mov ah, 0x02
    int 0x21
    loop .print
    pop cx
    pop bx
    ret
