<?php
// Framebuffer console: a VT100/ANSI terminal drawn with the VGA 8x16 font
// on the Limine framebuffer. It understands what programs actually emit:
// CR/LF/BS/TAB, UTF-8, SGR colours (16, 256 and truecolour, folded to the
// 16-colour palette), cursor movement, erase, insert/delete, scroll regions
// (DECSTBM), save/restore cursor, cursor visibility and status reports.
//
// Every cell is mirrored in a grid (char | fg << 8 | bg << 16) so the
// cursor can be drawn and undrawn and lines can be shifted.

const FONT_W = 8;
const FONT_H = 16;
const DEF_FG = 7;
const DEF_BG = 0;

final class Fb
{
    public static bool $on = false;
    public static int $addr = 0;
    public static int $w = 0;
    public static int $h = 0;
    public static int $pitch = 0;
    public static int $cols = 0;
    public static int $rows = 0;
    public static int $cells = 0;
    public static int $pal = 0;
    public static int $par = 0;
    // cursor and attributes
    public static int $cx = 0;
    public static int $cy = 0;
    public static bool $wrap = false;   // deferred wrap at the last column
    public static int $fg = DEF_FG;
    public static int $bg = DEF_BG;
    public static bool $bold = false;
    public static bool $rev = false;
    public static int $top = 0;         // scroll region [top, bot)
    public static int $bot = 0;
    public static int $sx = 0;          // saved cursor
    public static int $sy = 0;
    public static bool $cvis = true;    // DECTCEM
    public static bool $cdrawn = false;
    public static int $cdx = 0;
    public static int $cdy = 0;
    // escape parser: 0 normal, 1 ESC, 2 CSI, 3 ESC ( / ) charset byte
    public static int $st = 0;
    public static int $np = 0;
    public static int $priv = 0;
    public static int $uneed = 0;       // UTF-8 continuation bytes left
    public static int $ucp = 0;
}

function fb_chan(int $v8, int $size, int $shift): int
{
    if ($size >= 8) {
        return ($v8 << ($size - 8)) << $shift;
    }
    return ($v8 >> (8 - $size)) << $shift;
}

function fb_rgb(int $rgb): int
{
    $f = boot_fb_format();
    return fb_chan(($rgb >> 16) & 0xFF, $f & 0xFF, ($f >> 8) & 0xFF)
        | fb_chan(($rgb >> 8) & 0xFF, ($f >> 16) & 0xFF, ($f >> 24) & 0xFF)
        | fb_chan($rgb & 0xFF, ($f >> 32) & 0xFF, ($f >> 40) & 0xFF);
}

// Linux console colours, ANSI order.
function ansi_rgb(int $i): int
{
    switch ($i) {
        case 0: return 0x000000;
        case 1: return 0xAA0000;
        case 2: return 0x00AA00;
        case 3: return 0xAA5500;
        case 4: return 0x0000AA;
        case 5: return 0xAA00AA;
        case 6: return 0x00AAAA;
        case 7: return 0xAAAAAA;
        case 8: return 0x555555;
        case 9: return 0xFF5555;
        case 10: return 0x55FF55;
        case 11: return 0xFFFF55;
        case 12: return 0x5555FF;
        case 13: return 0xFF55FF;
        case 14: return 0x55FFFF;
        default: return 0xFFFFFF;
    }
}

function fbcon_init(): void
{
    $a = boot_fb_addr();
    if ($a == 0 || boot_fb_bpp() != 32) {
        return;
    }
    Fb::$addr = $a;
    Fb::$w = boot_fb_width();
    Fb::$h = boot_fb_height();
    Fb::$pitch = boot_fb_pitch();
    $cols = intdiv(Fb::$w, FONT_W);
    $rows = intdiv(Fb::$h, FONT_H);
    if ($cols > 256) {
        $cols = 256;
    }
    if ($rows > intdiv(con_cells_max(), $cols)) {
        $rows = intdiv(con_cells_max(), $cols);
    }
    if ($cols < 2 || $rows < 2) {
        return;
    }
    Fb::$cols = $cols;
    Fb::$rows = $rows;
    Fb::$cells = con_cells_addr();
    Fb::$pal = con_palette_addr();
    Fb::$par = con_params_addr();
    $i = 0;
    while ($i < 16) {
        wr32(Fb::$pal + $i * 4, fb_rgb(ansi_rgb($i)));
        $i++;
    }
    Fb::$on = true;
    fbcon_reset();
    Tty::$rows = $rows;
    Tty::$cols = $cols;
}

function fbcon_reset(): void
{
    Fb::$fg = DEF_FG;
    Fb::$bg = DEF_BG;
    Fb::$bold = false;
    Fb::$rev = false;
    Fb::$top = 0;
    Fb::$bot = Fb::$rows;
    Fb::$cvis = true;
    Fb::$cdrawn = false;
    Fb::$st = 0;
    Fb::$uneed = 0;
    // Clear the whole framebuffer, including any margin past the grid.
    $bgp = rd32(Fb::$pal + DEF_BG * 4);
    $y = 0;
    while ($y < Fb::$h) {
        kmemset32(Fb::$addr + $y * Fb::$pitch, $bgp, Fb::$w);
        $y++;
    }
    kmemset32(Fb::$cells, 32 | (DEF_FG << 8) | (DEF_BG << 16), Fb::$cols * Fb::$rows);
    fb_goto(0, 0);
}

// Cell value for character $ch in the current attributes.
function fb_cell(int $ch): int
{
    $fg = Fb::$fg;
    $bg = Fb::$bg;
    if (Fb::$bold && $fg < 8) {
        $fg += 8;
    }
    if (Fb::$rev) {
        $t = $fg;
        $fg = $bg;
        $bg = $t;
    }
    return $ch | ($fg << 8) | ($bg << 16);
}

function fb_blank(): int
{
    $bg = Fb::$rev ? Fb::$fg : Fb::$bg;
    return 32 | (DEF_FG << 8) | ($bg << 16);
}

function fb_draw(int $x, int $y, bool $inv): void
{
    $v = rd32(Fb::$cells + ($y * Fb::$cols + $x) * 4);
    $fgi = ($v >> 8) & 15;
    $bgi = ($v >> 16) & 15;
    if ($inv) {
        $t = $fgi;
        $fgi = $bgi;
        $bgi = $t;
    }
    $fgp = rd32(Fb::$pal + $fgi * 4);
    $bgp = rd32(Fb::$pal + $bgi * 4);
    $g = font_glyph($v & 0xFF);
    $p = Fb::$addr + $y * FONT_H * Fb::$pitch + $x * FONT_W * 4;
    $r = 0;
    while ($r < FONT_H) {
        $bits = rd8($g + $r);
        if ($bits == 0) {
            kmemset32($p, $bgp, FONT_W);
        } else if ($bits == 0xFF) {
            kmemset32($p, $fgp, FONT_W);
        } else {
            $i = 0;
            while ($i < FONT_W) {
                wr32($p + $i * 4, ($bits & (0x80 >> $i)) != 0 ? $fgp : $bgp);
                $i++;
            }
        }
        $p += Fb::$pitch;
        $r++;
    }
}

function fbcon_cursor_show(): void
{
    if (!Fb::$on || !Fb::$cvis || Fb::$cdrawn) {
        return;
    }
    Fb::$cdx = Fb::$cx;
    Fb::$cdy = Fb::$cy;
    fb_draw(Fb::$cdx, Fb::$cdy, true);
    Fb::$cdrawn = true;
}

function fbcon_cursor_hide(): void
{
    if (Fb::$cdrawn) {
        Fb::$cdrawn = false;
        fb_draw(Fb::$cdx, Fb::$cdy, false);
    }
}

// Blank cells [x0, x1) of row $y in the current background.
function fb_clear_span(int $y, int $x0, int $x1): void
{
    if ($x1 <= $x0) {
        return;
    }
    $blank = fb_blank();
    kmemset32(Fb::$cells + ($y * Fb::$cols + $x0) * 4, $blank, $x1 - $x0);
    $bgp = rd32(Fb::$pal + (($blank >> 16) & 15) * 4);
    $p = Fb::$addr + $y * FONT_H * Fb::$pitch + $x0 * FONT_W * 4;
    $l = 0;
    while ($l < FONT_H) {
        kmemset32($p, $bgp, ($x1 - $x0) * FONT_W);
        $p += Fb::$pitch;
        $l++;
    }
}

// Move rows [src, src+n) to [dst, dst+n), cells and pixels.
function fb_move_rows(int $dst, int $src, int $n): void
{
    if ($n <= 0) {
        return;
    }
    $rb = Fb::$cols * 4;
    kmemmove(Fb::$cells + $dst * $rb, Fb::$cells + $src * $rb, $n * $rb);
    $pb = FONT_H * Fb::$pitch;
    kmemmove(Fb::$addr + $dst * $pb, Fb::$addr + $src * $pb, $n * $pb);
}

function fb_scroll_up(int $top, int $bot, int $n): void
{
    if ($n > $bot - $top) {
        $n = $bot - $top;
    }
    fb_move_rows($top, $top + $n, $bot - $top - $n);
    $y = $bot - $n;
    while ($y < $bot) {
        fb_clear_span($y, 0, Fb::$cols);
        $y++;
    }
}

function fb_scroll_down(int $top, int $bot, int $n): void
{
    if ($n > $bot - $top) {
        $n = $bot - $top;
    }
    fb_move_rows($top + $n, $top, $bot - $top - $n);
    $y = $top;
    while ($y < $top + $n) {
        fb_clear_span($y, 0, Fb::$cols);
        $y++;
    }
}

function fb_clamp(int $v, int $lo, int $hi): int
{
    if ($v < $lo) {
        return $lo;
    }
    if ($v > $hi) {
        return $hi;
    }
    return $v;
}

function fb_goto(int $x, int $y): void
{
    Fb::$cx = fb_clamp($x, 0, Fb::$cols - 1);
    Fb::$cy = fb_clamp($y, 0, Fb::$rows - 1);
    Fb::$wrap = false;
}

function fb_linefeed(): void
{
    if (Fb::$cy == Fb::$bot - 1) {
        fb_scroll_up(Fb::$top, Fb::$bot, 1);
    } else if (Fb::$cy < Fb::$rows - 1) {
        Fb::$cy = Fb::$cy + 1;
    }
}

function fb_reverse_index(): void
{
    if (Fb::$cy == Fb::$top) {
        fb_scroll_down(Fb::$top, Fb::$bot, 1);
    } else if (Fb::$cy > 0) {
        Fb::$cy = Fb::$cy - 1;
    }
}

function fb_glyph(int $ch): void
{
    if (Fb::$wrap) {
        Fb::$cx = 0;
        Fb::$wrap = false;
        fb_linefeed();
    }
    wr32(Fb::$cells + (Fb::$cy * Fb::$cols + Fb::$cx) * 4, fb_cell($ch));
    fb_draw(Fb::$cx, Fb::$cy, false);
    if (Fb::$cx == Fb::$cols - 1) {
        Fb::$wrap = true;
    } else {
        Fb::$cx = Fb::$cx + 1;
    }
}

// Unicode code point -> CP437 glyph (the font's layout).
function cp437(int $cp): int
{
    if ($cp < 128) {
        return $cp;
    }
    switch ($cp) {
        case 0x00A0: return 32;
        case 0x00B0: return 0xF8;   // °
        case 0x00B1: return 0xF1;   // ±
        case 0x00B7: return 0xFA;   // ·
        case 0x00E4: return 0x84;
        case 0x00E9: return 0x82;
        case 0x00F6: return 0x94;
        case 0x00FC: return 0x81;
        case 0x2022: return 0x07;   // •
        case 0x2190: return 0x1B;   // ←
        case 0x2191: return 0x18;
        case 0x2192: return 0x1A;
        case 0x2193: return 0x19;
        case 0x2500: return 0xC4;   // ─
        case 0x2502: return 0xB3;   // │
        case 0x250C: return 0xDA;
        case 0x2510: return 0xBF;
        case 0x2514: return 0xC0;
        case 0x2518: return 0xD9;
        case 0x251C: return 0xC3;
        case 0x2524: return 0xB4;
        case 0x252C: return 0xC2;
        case 0x2534: return 0xC1;
        case 0x253C: return 0xC5;
        case 0x2550: return 0xCD;   // ═
        case 0x2551: return 0xBA;   // ║
        case 0x2554: return 0xC9;
        case 0x2557: return 0xBB;
        case 0x255A: return 0xC8;
        case 0x255D: return 0xBC;
        case 0x2580: return 0xDF;   // ▀
        case 0x2584: return 0xDC;   // ▄
        case 0x2588: return 0xDB;   // █
        case 0x2591: return 0xB0;   // ░
        case 0x2592: return 0xB1;
        case 0x2593: return 0xB2;
        case 0x25A0: return 0xFE;   // ■
        default: return 0x3F;       // ?
    }
}

function fb_par(int $i): int
{
    if ($i > Fb::$np) {
        return 0;
    }
    return rd64(Fb::$par + $i * 8);
}

function fb_par1(int $i): int
{
    $v = fb_par($i);
    return $v == 0 ? 1 : $v;
}

// Fold an RGB colour to the nearest-ish of the 16 ANSI colours.
function rgb_to_ansi(int $r, int $g, int $b): int
{
    $max = $r;
    if ($g > $max) {
        $max = $g;
    }
    if ($b > $max) {
        $max = $b;
    }
    $c = ($r > 85 ? 1 : 0) | ($g > 85 ? 2 : 0) | ($b > 85 ? 4 : 0);
    if ($c == 0) {
        return $max > 50 ? 8 : 0;
    }
    if ($max > 200) {
        $c |= 8;
    }
    return $c;
}

function xterm256_to_ansi(int $i): int
{
    if ($i < 16) {
        return $i;
    }
    if ($i >= 232) {
        $l = ($i - 232) * 10 + 8;
        return rgb_to_ansi($l, $l, $l);
    }
    $i -= 16;
    return rgb_to_ansi(intdiv($i, 36) * 51, (intdiv($i, 6) % 6) * 51, ($i % 6) * 51);
}

// 38/48 extended colour at parameter $i; returns params consumed after $i
// and stores the colour in Fb::$ucp (-1 if none).
function fb_sgr_ext(int $i): int
{
    $mode = fb_par($i + 1);
    if ($mode == 5) {
        Fb::$ucp = xterm256_to_ansi(fb_par($i + 2) & 0xFF);
        return 2;
    }
    if ($mode == 2) {
        Fb::$ucp = rgb_to_ansi(fb_par($i + 2), fb_par($i + 3), fb_par($i + 4));
        return 4;
    }
    Fb::$ucp = -1;
    return 1;
}

function fb_sgr(): void
{
    $i = 0;
    while ($i <= Fb::$np) {
        $v = fb_par($i);
        if ($v == 0) {
            Fb::$fg = DEF_FG;
            Fb::$bg = DEF_BG;
            Fb::$bold = false;
            Fb::$rev = false;
        } else if ($v == 1) {
            Fb::$bold = true;
        } else if ($v == 22) {
            Fb::$bold = false;
        } else if ($v == 7) {
            Fb::$rev = true;
        } else if ($v == 27) {
            Fb::$rev = false;
        } else if ($v >= 30 && $v <= 37) {
            Fb::$fg = $v - 30;
        } else if ($v == 39) {
            Fb::$fg = DEF_FG;
        } else if ($v >= 40 && $v <= 47) {
            Fb::$bg = $v - 40;
        } else if ($v == 49) {
            Fb::$bg = DEF_BG;
        } else if ($v >= 90 && $v <= 97) {
            Fb::$fg = $v - 90 + 8;
        } else if ($v >= 100 && $v <= 107) {
            Fb::$bg = $v - 100 + 8;
        } else if ($v == 38 || $v == 48) {
            $skip = fb_sgr_ext($i);
            if (Fb::$ucp >= 0) {
                if ($v == 38) {
                    Fb::$fg = Fb::$ucp;
                } else {
                    Fb::$bg = Fb::$ucp;
                }
            }
            $i += $skip;
        }
        $i++;
    }
}

function fb_redraw_row(int $y, int $x0): void
{
    $x = $x0;
    while ($x < Fb::$cols) {
        fb_draw($x, $y, false);
        $x++;
    }
}

// ICH / DCH: shift the rest of the cursor's row by $n cells.
function fb_insert_chars(int $n): void
{
    $n = fb_clamp($n, 1, Fb::$cols - Fb::$cx);
    $row = Fb::$cells + Fb::$cy * Fb::$cols * 4;
    kmemmove($row + (Fb::$cx + $n) * 4, $row + Fb::$cx * 4, (Fb::$cols - Fb::$cx - $n) * 4);
    kmemset32($row + Fb::$cx * 4, fb_blank(), $n);
    fb_redraw_row(Fb::$cy, Fb::$cx);
}

function fb_delete_chars(int $n): void
{
    $n = fb_clamp($n, 1, Fb::$cols - Fb::$cx);
    $row = Fb::$cells + Fb::$cy * Fb::$cols * 4;
    kmemmove($row + Fb::$cx * 4, $row + (Fb::$cx + $n) * 4, (Fb::$cols - Fb::$cx - $n) * 4);
    kmemset32($row + (Fb::$cols - $n) * 4, fb_blank(), $n);
    fb_redraw_row(Fb::$cy, Fb::$cx);
}

function fb_csi(int $f): void
{
    $cx = Fb::$cx;
    $cy = Fb::$cy;
    if (Fb::$priv == 63) {           // '?': DEC private modes
        if (($f == 104 || $f == 108) && fb_par(0) == 25) {   // h / l
            Fb::$cvis = $f == 104;
        }
        return;
    }
    if (Fb::$priv != 0) {
        return;
    }
    switch ($f) {
        case 65: fb_goto($cx, $cy - fb_par1(0)); return;              // A
        case 66: fb_goto($cx, $cy + fb_par1(0)); return;              // B
        case 67: fb_goto($cx + fb_par1(0), $cy); return;              // C
        case 68: fb_goto($cx - fb_par1(0), $cy); return;              // D
        case 69: fb_goto(0, $cy + fb_par1(0)); return;                // E
        case 70: fb_goto(0, $cy - fb_par1(0)); return;                // F
        case 71:                                                      // G
        case 96: fb_goto(fb_par1(0) - 1, $cy); return;                // `
        case 100: fb_goto($cx, fb_par1(0) - 1); return;               // d
        case 72:                                                      // H
        case 102: fb_goto(fb_par1(1) - 1, fb_par1(0) - 1); return;    // f
        case 74:                                                      // J
            $m = fb_par(0);
            if ($m == 0) {
                fb_clear_span($cy, $cx, Fb::$cols);
                $y = $cy + 1;
                while ($y < Fb::$rows) {
                    fb_clear_span($y, 0, Fb::$cols);
                    $y++;
                }
            } else if ($m == 1) {
                $y = 0;
                while ($y < $cy) {
                    fb_clear_span($y, 0, Fb::$cols);
                    $y++;
                }
                fb_clear_span($cy, 0, $cx + 1);
            } else {
                $y = 0;
                while ($y < Fb::$rows) {
                    fb_clear_span($y, 0, Fb::$cols);
                    $y++;
                }
            }
            return;
        case 75:                                                      // K
            $m = fb_par(0);
            if ($m == 0) {
                fb_clear_span($cy, $cx, Fb::$cols);
            } else if ($m == 1) {
                fb_clear_span($cy, 0, $cx + 1);
            } else {
                fb_clear_span($cy, 0, Fb::$cols);
            }
            return;
        case 88: fb_clear_span($cy, $cx, fb_clamp($cx + fb_par1(0), 0, Fb::$cols)); return; // X
        case 64: fb_insert_chars(fb_par1(0)); return;                 // @
        case 80: fb_delete_chars(fb_par1(0)); return;                 // P
        case 76:                                                      // L
            if ($cy >= Fb::$top && $cy < Fb::$bot) {
                fb_scroll_down($cy, Fb::$bot, fb_par1(0));
                Fb::$cx = 0;
            }
            return;
        case 77:                                                      // M
            if ($cy >= Fb::$top && $cy < Fb::$bot) {
                fb_scroll_up($cy, Fb::$bot, fb_par1(0));
                Fb::$cx = 0;
            }
            return;
        case 83: fb_scroll_up(Fb::$top, Fb::$bot, fb_par1(0)); return;   // S
        case 84: fb_scroll_down(Fb::$top, Fb::$bot, fb_par1(0)); return; // T
        case 109: fb_sgr(); return;                                   // m
        case 114:                                                     // r
            $t = fb_par1(0) - 1;
            $b = fb_par(1) == 0 ? Fb::$rows : fb_par(1);
            if ($t < $b - 1 && $b <= Fb::$rows) {
                Fb::$top = $t;
                Fb::$bot = $b;
                fb_goto(0, 0);
            }
            return;
        case 115: Fb::$sx = $cx; Fb::$sy = $cy; return;               // s
        case 117: fb_goto(Fb::$sx, Fb::$sy); return;                  // u
        case 110:                                                     // n
            if (fb_par(0) == 6) {
                con_inject(27);
                con_inject(91);
                con_inject_dec($cy + 1);
                con_inject(59);
                con_inject_dec($cx + 1);
                con_inject(82);
            } else if (fb_par(0) == 5) {
                con_inject(27);
                con_inject(91);
                con_inject(48);
                con_inject(110);
            }
            return;
        case 99:                                                      // c: "VT102"
            con_inject(27);
            con_inject(91);
            con_inject(63);
            con_inject(54);
            con_inject(99);
            return;
        default:
            return;
    }
}

function fb_esc(int $c): void
{
    Fb::$st = 0;
    switch ($c) {
        case 91:                    // [
            Fb::$st = 2;
            Fb::$np = 0;
            Fb::$priv = 0;
            kmemset(Fb::$par, 0, 16 * 8);
            return;
        case 40:                    // ( and ): designate charset, eat one byte
        case 41:
            Fb::$st = 3;
            return;
        case 99: fbcon_reset(); return;                         // c
        case 55: Fb::$sx = Fb::$cx; Fb::$sy = Fb::$cy; return;  // 7
        case 56: fb_goto(Fb::$sx, Fb::$sy); return;             // 8
        case 68: fb_linefeed(); return;                         // D
        case 69: Fb::$cx = 0; fb_linefeed(); return;            // E
        case 77: fb_reverse_index(); return;                    // M
        default: return;
    }
}

function fb_byte(int $c): void
{
    if (Fb::$st == 1) {
        fb_esc($c);
        return;
    }
    if (Fb::$st == 3) {
        Fb::$st = 0;
        return;
    }
    if (Fb::$st == 2) {
        if ($c >= 48 && $c <= 57) {
            $p = Fb::$par + Fb::$np * 8;
            wr64($p, rd64($p) * 10 + ($c - 48));
        } else if ($c == 59 || $c == 58) {
            if (Fb::$np < 15) {
                Fb::$np = Fb::$np + 1;
            }
        } else if ($c >= 60 && $c <= 63) {
            Fb::$priv = $c;
        } else if ($c >= 64 && $c <= 126) {
            Fb::$st = 0;
            fb_csi($c);
        } else if ($c == 27) {
            Fb::$st = 1;
        } else if ($c == 24 || $c == 26) {
            Fb::$st = 0;
        }
        return;
    }
    if ($c >= 128) {
        if (($c & 0xC0) == 0x80) {
            if (Fb::$uneed > 0) {
                Fb::$ucp = (Fb::$ucp << 6) | ($c & 0x3F);
                Fb::$uneed = Fb::$uneed - 1;
                if (Fb::$uneed == 0) {
                    fb_glyph(cp437(Fb::$ucp));
                }
            }
        } else if (($c & 0xE0) == 0xC0) {
            Fb::$uneed = 1;
            Fb::$ucp = $c & 0x1F;
        } else if (($c & 0xF0) == 0xE0) {
            Fb::$uneed = 2;
            Fb::$ucp = $c & 0x0F;
        } else if (($c & 0xF8) == 0xF0) {
            Fb::$uneed = 3;
            Fb::$ucp = $c & 0x07;
        }
        return;
    }
    Fb::$uneed = 0;
    if ($c >= 32 && $c < 127) {
        fb_glyph($c);
        return;
    }
    switch ($c) {
        case 27: Fb::$st = 1; return;
        case 13: Fb::$cx = 0; Fb::$wrap = false; return;
        case 10:
        case 11:
        case 12: Fb::$wrap = false; fb_linefeed(); return;
        case 8:
            if (Fb::$cx > 0) {
                Fb::$cx = Fb::$cx - 1;
            }
            Fb::$wrap = false;
            return;
        case 9:
            Fb::$cx = fb_clamp((Fb::$cx | 7) + 1, 0, Fb::$cols - 1);
            return;
        default:
            return;
    }
}

function fbcon_putc(int $c): void
{
    if (!Fb::$on) {
        return;
    }
    fbcon_cursor_hide();
    fb_byte($c);
}
