; Prints its command line from the PSP, one character at a time with
; INT 21h function 02h, then ends with RET (to the INT 20h at PSP:0000).
cpu 8086
org 0x100

    mov si, 0x81
    mov cl, [0x80]
    xor ch, ch
    jcxz done
next:
    lodsb
    mov dl, al
    mov ah, 0x02
    int 0x21
    loop next
done:
    ret
