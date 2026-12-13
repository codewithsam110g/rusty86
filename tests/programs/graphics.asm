; A boot sector that draws in the CGA graphics modes through the BIOS.
;
; In 320x200 it fills four bands of 50 lines with colours 0 to 3, straight
; into video memory, and draws a diagonal in colour 3 with INT 10h's pixel
; call. A key switches to 640x200 and stripes the screen, and another to
; 320x200 again with the cyan, magenta and white palette.

        cpu 8086
        org 0x7C00

start:
        cli
        xor ax, ax
        mov ds, ax
        mov ss, ax
        mov sp, 0x7C00
        sti
        mov ax, 0xB800
        mov es, ax

        mov ax, 0x0004          ; 320x200, four colours
        int 0x10
        call bands
        call wait_key

        mov ax, 0x0006          ; 640x200, two colours
        int 0x10
        xor di, di
        mov ax, 0xF0F0          ; four on, four off
        mov cx, 0x2000
        rep stosw
        call wait_key

        mov ax, 0x0004
        int 0x10
        mov ax, 0x0B00          ; background blue
        mov bx, 0x0001
        int 0x10
        mov ax, 0x0B00          ; palette 1
        mov bx, 0x0101
        int 0x10
        call bands
done:
        hlt
        jmp done

; Bands of colour 0 to 3, 50 lines each, then a diagonal from (0,0) to
; (49,49) in colour 3.
bands:
        xor dx, dx              ; line
.line:
        mov ax, dx
        mov bl, 50
        div bl                  ; AL = band
        mov bl, 0x55
        mul bl                  ; colour in every pixel of the byte
        mov bx, ax
        mov ax, dx
        shr ax, 1
        mov cl, 80
        mul cl
        mov di, ax
        test dl, 1
        jz .even
        add di, 0x2000
.even:
        mov al, bl
        mov cx, 80
        rep stosb
        inc dx
        cmp dx, 200
        jb .line

        xor cx, cx
.dot:
        mov dx, cx
        mov ax, 0x0C03
        push cx
        int 0x10
        pop cx
        inc cx
        cmp cx, 50
        jb .dot
        ret

wait_key:
        xor ax, ax
        int 0x16
        ret

        times 510 - ($ - $$) db 0
        dw 0xAA55
