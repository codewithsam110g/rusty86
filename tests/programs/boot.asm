; A boot sector that exercises the BIOS disk services on the emulated PC.
;
; It prints a line, reads the rest of the first track into memory and prints
; the text it finds there, reads a sector two cylinders in (a seek) on the
; other side, writes its own copy to cylinder 2, and reads that back.
; The test that uses it builds the rest of the disk.

        cpu 8086
        org 0x7C00

start:
        cli
        xor ax, ax
        mov ds, ax
        mov es, ax
        mov ss, ax
        mov sp, 0x7C00
        sti
        mov [drive], dl

        mov si, banner
        call print

        ; Sectors 2 to 9 of cylinder 0, head 0, to 0000:8000.
        mov ax, 0x0208
        mov cx, 0x0002
        mov dh, 0
        mov dl, [drive]
        mov bx, 0x8000
        int 0x13
        jc fail
        mov si, 0x8000
        call print

        ; Cylinder 1, head 1, sector 9, to 0000:9000.
        mov ax, 0x0201
        mov cx, 0x0109
        mov dh, 1
        mov dl, [drive]
        mov bx, 0x9000
        int 0x13
        jc fail
        mov si, 0x9000
        call print

        ; Write this sector to cylinder 2, head 0, sector 1.
        mov ax, 0x0301
        mov cx, 0x0201
        mov dh, 0
        mov dl, [drive]
        mov bx, 0x7C00
        int 0x13
        jc fail

        ; Read it back to 0000:A000 and compare.
        mov ax, 0x0201
        mov cx, 0x0201
        mov dh, 0
        mov dl, [drive]
        mov bx, 0xA000
        int 0x13
        jc fail
        mov si, 0x7C00
        mov di, 0xA000
        mov cx, 256
        repe cmpsw
        jne fail
        mov si, done
        call print

halt:
        hlt
        jmp halt

fail:
        mov [status], ah
        mov si, failed
        call print
        mov al, [status]
        call hex
        jmp halt

; Print the zero-terminated string at DS:SI.
print:
        lodsb
        or al, al
        jz .done
        mov ah, 0x0E
        mov bx, 7
        int 0x10
        jmp print
.done:
        ret

; Print AL as two hex digits.
hex:
        push ax
        mov cl, 4
        shr al, cl
        call .digit
        pop ax
        and al, 0x0F
.digit:
        add al, '0'
        cmp al, '9'
        jbe .out
        add al, 'A' - '9' - 1
.out:
        mov ah, 0x0E
        mov bx, 7
        int 0x10
        ret

banner: db "rusty86 boot sector", 13, 10, 0
done:   db "Write and read back match", 13, 10, 0
failed: db "Disk error ", 0
drive:  db 0
status: db 0

        times 510 - ($ - $$) db 0
        dw 0xAA55
