; Ends with exit code 42 through INT 21h function 4Ch.
cpu 8086
org 0x100

    mov ax, 0x4c2a
    int 0x21
