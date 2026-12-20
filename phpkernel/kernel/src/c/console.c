// Data tables for the framebuffer console and PS/2 keyboard. The console
// and keyboard logic live in PHP (fs/fbcon.php, fs/kbd.php); aphp has no
// arrays in freestanding mode, so constant tables are kept here.
#include <stdint.h>
#include "font_vga_8x16.h"

int64_t font_glyph(int64_t c) { return (int64_t)&font_vga_8x16[(c & 0xFF) * 16]; }

// Console cell grid (one uint32 per cell: char | fg << 8 | bg << 16 |
// flags << 24), the 16-colour palette as pixel values, and CSI params.
#define CON_MAX_CELLS (256 * 128)
static uint32_t con_cells[CON_MAX_CELLS];
static uint32_t con_palette[16];
static int64_t con_params[16];
int64_t con_cells_addr(void) { return (int64_t)con_cells; }
int64_t con_cells_max(void) { return CON_MAX_CELLS; }
int64_t con_palette_addr(void) { return (int64_t)con_palette; }
int64_t con_params_addr(void) { return (int64_t)con_params; }

// Fill n 32-bit words at dst with val.
void kmemset32(int64_t dst, int64_t val, int64_t n) {
    uint32_t v = (uint32_t)val;
    __asm__ volatile("rep stosl" : "+D"(dst), "+c"(n) : "a"(v) : "memory");
}

// Overlap-safe copy (memmove).
void kmemmove(int64_t dst, int64_t src, int64_t n) {
    if (dst <= src || dst >= src + n) {
        __asm__ volatile("rep movsb" : "+D"(dst), "+S"(src), "+c"(n) : : "memory");
    } else {
        dst += n - 1;
        src += n - 1;
        __asm__ volatile("std; rep movsb; cld" : "+D"(dst), "+S"(src), "+c"(n) : : "memory");
    }
}

// PC/AT scancode set 1 (what the 8042 delivers with translation on),
// US layout. 0 = no character.
static const char kbd_plain[128] = {
    0, 27, '1', '2', '3', '4', '5', '6', '7', '8', '9', '0', '-', '=', 127, '\t',
    'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', '[', ']', '\r', 0, 'a', 's',
    'd', 'f', 'g', 'h', 'j', 'k', 'l', ';', '\'', '`', 0, '\\', 'z', 'x', 'c', 'v',
    'b', 'n', 'm', ',', '.', '/', 0, '*', 0, ' ', 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, '7', '8', '9', '-', '4', '5', '6', '+', '1',
    '2', '3', '0', '.', 0, 0, 0, 0, 0,
};
static const char kbd_shift[128] = {
    0, 27, '!', '@', '#', '$', '%', '^', '&', '*', '(', ')', '_', '+', 127, '\t',
    'Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P', '{', '}', '\r', 0, 'A', 'S',
    'D', 'F', 'G', 'H', 'J', 'K', 'L', ':', '"', '~', 0, '|', 'Z', 'X', 'C', 'V',
    'B', 'N', 'M', '<', '>', '?', 0, '*', 0, ' ', 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, '7', '8', '9', '-', '4', '5', '6', '+', '1',
    '2', '3', '0', '.', 0, 0, 0, 0, 0,
};
int64_t kbd_map(int64_t sc, int64_t shift) {
    if (sc < 0 || sc >= 128) return 0;
    return (unsigned char)(shift ? kbd_shift[sc] : kbd_plain[sc]);
}

// Console input queue (keyboard bytes and terminal replies such as the
// cursor-position report), consumed by the TTY.
static uint8_t con_inq[256];
int64_t con_inq_addr(void) { return (int64_t)con_inq; }
