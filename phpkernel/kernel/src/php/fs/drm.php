<?php
// A DRM/KMS device (/dev/dri/card0, char 226:0) over the boot framebuffer:
// one connector, encoder, CRTC and primary plane, one mode (the
// framebuffer's size at 60 Hz), the legacy modesetting API, dumb buffers
// and PRIME. Scanout copies the framebuffer object to the real
// framebuffer; a page flip completes at the next 60 Hz vblank.
//
// While a master holds the device, fbcon draws into a shadow copy of the
// screen, put back when the master goes away.
//
// Buffer objects (global table, 64 bytes each): 0 refs, 8 backing inode
// (an unlinked regular file in a kernel window, so it can be mapped
// shared), 16 size, 24 width, 32 height, 40 pitch.
// Framebuffers (global, 64 bytes): 0 bo+1, 8 width, 16 height, 24 pitch,
// 32 format, 40 owner file.
// A drm file is one page: 0 master, 8 magic, 16 authenticated,
// 24 universal planes, 32 event head, 40 event count; handles (bo+1) at
// DF_HANDLES; queued 32-byte events at DF_EVENTS.

const DRM_MAJOR = 226;
const DRM_NBO = 256;
const DRM_NFB = 64;
const DF_MASTER = 0;
const DF_MAGIC = 8;
const DF_AUTH = 16;
const DF_UPLANES = 24;
const DF_EVHEAD = 32;
const DF_EVCOUNT = 40;
const DF_HANDLES = 256;      // 256 handles
const DF_NHANDLES = 256;
const DF_EVENTS = 2304;      // 16 events
const DF_NEVENTS = 16;

const DRM_CONN_ID = 31;
const DRM_ENC_ID = 32;
const DRM_CRTC_ID = 33;
const DRM_PLANE_ID = 34;
const DRM_FB_BASE = 64;
const DRM_PROP_DPMS = 1;
const DRM_PROP_TYPE = 2;
const DRM_PROP_CRTC_ID = 3;
const DRM_PROP_FB_ID = 4;
const DRM_OBJECT_CONNECTOR = 0xC0C0C0C0;
const DRM_OBJECT_CRTC = 0xCCCCCCCC;
const DRM_OBJECT_PLANE = 0xEEEEEEEE;
const DRM_FORMAT_XRGB8888 = 0x34325258;
const DRM_FORMAT_ARGB8888 = 0x34325241;
const DRM_BO_MAP_SHIFT = 28;
const EBUSY_ = 16;

final class Drm
{
    public static int $bo = 0;
    public static int $fb = 0;
    public static int $master = 0;      // drm file holding master, or 0
    public static int $magic = 0;
    public static int $w = 0;
    public static int $h = 0;
    public static int $shadow = 0;      // fbcon's screen while a master has it
    public static int $real = 0;        // the real framebuffer
    public static int $scanout = 0;     // fb id on the CRTC
    public static int $dpms = 0;
    public static int $flip_file = 0;   // file awaiting a flip event
    public static int $flip_data = 0;
    public static int $flip_due = 0;
    public static int $seq = 0;
    public static int $files = 0;       // open drm files (page of pointers)
    public static int $nfiles = 0;
}

function drm_init(): void
{
    Drm::$bo = kpage_alloc(intdiv(DRM_NBO * 64, PAGE));
    Drm::$fb = kpage_alloc(1);
    Drm::$files = kpage_alloc(1);
    Drm::$w = Fb::$w;
    Drm::$h = Fb::$h;
    Drm::$real = Fb::$addr;
}

function drm_present(): bool
{
    return Drm::$real != 0 && Drm::$w > 0;
}

function bo_rec(int $b): int
{
    return Drm::$bo + $b * 64;
}

function bo_get(int $b): void
{
    wr64(bo_rec($b), rd64(bo_rec($b)) + 1);
}

function bo_put(int $b): void
{
    $r = bo_rec($b);
    $n = rd64($r) - 1;
    wr64($r, $n);
    if ($n <= 0) {
        $ino = rd64($r + 8);
        kmemset($r, 0, 64);
        ino_map_put($ino);
    }
}

function bo_new(int $w, int $h, int $pitch, int $size): int
{
    $b = 0;
    while ($b < DRM_NBO && rd64(bo_rec($b)) != 0) {
        $b++;
    }
    if ($b >= DRM_NBO) {
        return -ENOSPC;
    }
    $ino = ramw_create_anon(0x180);
    if ($ino < 0) {
        return $ino;
    }
    ino_map_get($ino);           // the buffer object's own reference
    $r = ramw_truncate($ino, $size);
    if ($r < 0) {
        ino_map_put($ino);
        return $r;
    }
    $rec = bo_rec($b);
    wr64($rec, 1);
    wr64($rec + 8, $ino);
    wr64($rec + 16, $size);
    wr64($rec + 24, $w);
    wr64($rec + 32, $h);
    wr64($rec + 40, $pitch);
    return $b;
}

// ---- files -------------------------------------------------------------------

function drm_open(int $ino, int $flags): int
{
    if ((ino_rdev($ino) & 0xFF) != 0 || !drm_present()) {
        return -ENXIO;
    }
    if (Drm::$nfiles >= 64) {
        return -EMFILE;
    }
    $f = obj_alloc();
    if ($f == 0) {
        return -ENOMEM;
    }
    Drm::$magic = Drm::$magic + 1;
    wr64($f + DF_MAGIC, Drm::$magic);
    $fd = kobj_install(K_DRM, $f, $ino, $flags & O_NONBLOCK, ($flags & O_CLOEXEC) != 0);
    if ($fd < 0) {
        obj_free($f);
        return $fd;
    }
    wr64(Drm::$files + Drm::$nfiles * 8, $f);
    Drm::$nfiles = Drm::$nfiles + 1;
    if (Drm::$master == 0) {
        drm_set_master($f);
    }
    return $fd;
}

function drm_set_master(int $f): void
{
    Drm::$master = $f;
    wr64($f + DF_MASTER, 1);
    wr64($f + DF_AUTH, 1);
    if (Drm::$shadow == 0) {
        // fbcon goes on drawing, into a copy.
        $size = page_up(Fb::$pitch * Fb::$h);
        $w = kwin_alloc();
        if ($w != 0 && kwin_grow($w, 0, $size)) {
            fbcon_cursor_hide();
            kmemcpy($w, Drm::$real, Fb::$pitch * Fb::$h);
            Drm::$shadow = $w;
            Fb::$addr = $w;
        }
    }
}

function drm_drop_master(int $f): void
{
    if (Drm::$master != $f) {
        return;
    }
    Drm::$master = 0;
    wr64($f + DF_MASTER, 0);
    Drm::$scanout = 0;
    if (Drm::$shadow != 0) {
        kmemcpy(Drm::$real, Drm::$shadow, Fb::$pitch * Fb::$h);
        Fb::$addr = Drm::$real;
        kwin_free(Drm::$shadow, page_up(Fb::$pitch * Fb::$h));
        Drm::$shadow = 0;
    }
}

function drm_release(int $f): void
{
    $i = 0;
    while ($i < DF_NHANDLES) {
        $h = rd64($f + DF_HANDLES + $i * 8);
        if ($h != 0) {
            bo_put($h - 1);
        }
        $i++;
    }
    // Framebuffers die with the file that made them.
    $k = 0;
    while ($k < DRM_NFB) {
        $r = Drm::$fb + $k * 64;
        if (rd64($r) != 0 && rd64($r + 40) == $f) {
            drm_fb_destroy($k);
        }
        $k++;
    }
    if (Drm::$flip_file == $f) {
        Drm::$flip_file = 0;
        Drm::$flip_due = 0;
    }
    drm_drop_master($f);
    $i = 0;
    while ($i < Drm::$nfiles) {
        if (rd64(Drm::$files + $i * 8) == $f) {
            Drm::$nfiles = Drm::$nfiles - 1;
            wr64(Drm::$files + $i * 8, rd64(Drm::$files + Drm::$nfiles * 8));
            break;
        }
        $i++;
    }
    obj_free($f);
}

function drm_handle_new(int $f, int $b): int
{
    // PRIME import of something we already hold returns the same handle.
    $i = 0;
    while ($i < DF_NHANDLES) {
        if (rd64($f + DF_HANDLES + $i * 8) == $b + 1) {
            return $i + 1;
        }
        $i++;
    }
    $i = 0;
    while ($i < DF_NHANDLES) {
        if (rd64($f + DF_HANDLES + $i * 8) == 0) {
            wr64($f + DF_HANDLES + $i * 8, $b + 1);
            bo_get($b);
            return $i + 1;
        }
        $i++;
    }
    return -ENOSPC;
}

// Buffer object of handle $h in file $f, or -1.
function drm_handle_bo(int $f, int $h): int
{
    if ($h < 1 || $h > DF_NHANDLES) {
        return -1;
    }
    return rd64($f + DF_HANDLES + ($h - 1) * 8) - 1;
}

function drm_handle_close(int $f, int $h): int
{
    $b = drm_handle_bo($f, $h);
    if ($b < 0) {
        return -EINVAL;
    }
    wr64($f + DF_HANDLES + ($h - 1) * 8, 0);
    bo_put($b);
    return 0;
}

function drm_fb_rec(int $id): int
{
    $k = $id - DRM_FB_BASE;
    if ($k < 0 || $k >= DRM_NFB || rd64(Drm::$fb + $k * 64) == 0) {
        return 0;
    }
    return Drm::$fb + $k * 64;
}

function drm_fb_new(int $f, int $b, int $w, int $h, int $pitch, int $fmt): int
{
    if ($fmt != DRM_FORMAT_XRGB8888 && $fmt != DRM_FORMAT_ARGB8888) {
        return -EINVAL;
    }
    if ($w < 1 || $h < 1 || $pitch < $w * 4 || $pitch * $h > rd64(bo_rec($b) + 16)) {
        return -EINVAL;
    }
    $k = 0;
    while ($k < DRM_NFB && rd64(Drm::$fb + $k * 64) != 0) {
        $k++;
    }
    if ($k >= DRM_NFB) {
        return -ENOSPC;
    }
    $r = Drm::$fb + $k * 64;
    wr64($r, $b + 1);
    wr64($r + 8, $w);
    wr64($r + 16, $h);
    wr64($r + 24, $pitch);
    wr64($r + 32, $fmt);
    wr64($r + 40, $f);
    bo_get($b);
    return DRM_FB_BASE + $k;
}

function drm_fb_destroy(int $k): void
{
    $r = Drm::$fb + $k * 64;
    $b = rd64($r) - 1;
    kmemset($r, 0, 64);
    if (Drm::$scanout == DRM_FB_BASE + $k) {
        Drm::$scanout = 0;
    }
    bo_put($b);
}

// Copy framebuffer $id to the screen.
function drm_show(int $id): void
{
    $r = drm_fb_rec($id);
    if ($r == 0 || Drm::$dpms != 0) {
        return;
    }
    $b = rd64($r) - 1;
    $src = ino_data(rd64(bo_rec($b) + 8));
    $w = rd64($r + 8);
    $h = rd64($r + 16);
    $pitch = rd64($r + 24);
    if ($w > Drm::$w) {
        $w = Drm::$w;
    }
    if ($h > Drm::$h) {
        $h = Drm::$h;
    }
    $dst = Drm::$real;
    if ($pitch == Fb::$pitch && $w == Drm::$w) {
        kmemcpy($dst, $src, $pitch * $h);
        return;
    }
    $y = 0;
    while ($y < $h) {
        kmemcpy($dst + $y * Fb::$pitch, $src + $y * $pitch, $w * 4);
        $y++;
    }
}

// Timer tick: deliver a due flip event. True if one was queued.
function drm_tick(int $now): bool
{
    if (Drm::$flip_file == 0 || $now < Drm::$flip_due) {
        return false;
    }
    $f = Drm::$flip_file;
    Drm::$flip_file = 0;
    Drm::$seq = Drm::$seq + 1;
    if (rd64($f + DF_EVCOUNT) >= DF_NEVENTS) {
        return true;
    }
    $slot = (rd64($f + DF_EVHEAD) + rd64($f + DF_EVCOUNT)) % DF_NEVENTS;
    $e = $f + DF_EVENTS + $slot * 32;
    wr32($e, 2);                         // DRM_EVENT_FLIP_COMPLETE
    wr32($e + 4, 32);
    wr64($e + 8, Drm::$flip_data);
    wr32($e + 16, intdiv($now, 1000000000));
    wr32($e + 20, intdiv($now % 1000000000, 1000));
    wr32($e + 24, Drm::$seq);
    wr32($e + 28, DRM_CRTC_ID);
    wr64($f + DF_EVCOUNT, rd64($f + DF_EVCOUNT) + 1);
    return true;
}

// The next 60 Hz vblank after now.
function drm_next_vblank(): int
{
    $now = time_boot_ns();
    $p = 16666667;
    return (intdiv($now, $p) + 1) * $p;
}

function drm_read(int $of, int $f, int $buf, int $n): int
{
    drm_tick(time_boot_ns());
    while (rd64($f + DF_EVCOUNT) == 0) {
        $r = kwait(of_nonblock($of));
        if ($r < 0) {
            return $r;
        }
        drm_tick(time_boot_ns());
    }
    $got = 0;
    while (rd64($f + DF_EVCOUNT) > 0 && $got + 32 <= $n) {
        $h = rd64($f + DF_EVHEAD);
        kmemcpy($buf + $got, $f + DF_EVENTS + $h * 32, 32);
        wr64($f + DF_EVHEAD, ($h + 1) % DF_NEVENTS);
        wr64($f + DF_EVCOUNT, rd64($f + DF_EVCOUNT) - 1);
        $got += 32;
    }
    if ($got == 0) {
        return -EINVAL;
    }
    return $got;
}

function drm_poll(int $f): int
{
    drm_tick(time_boot_ns());
    $r = POLLOUT | POLLWRNORM;
    if (rd64($f + DF_EVCOUNT) > 0) {
        $r |= POLLIN | POLLRDNORM;
    }
    return $r;
}

// mmap of a dumb buffer: hand the VMA code the backing inode.
function drm_mmap(int $of, int $off, int $len): int
{
    $b = ($off >> DRM_BO_MAP_SHIFT) - 1;
    if ($b < 0 || $b >= DRM_NBO || rd64(bo_rec($b)) == 0) {
        return -EINVAL;
    }
    if (($off & ((1 << DRM_BO_MAP_SHIFT) - 1)) + $len > page_up(rd64(bo_rec($b) + 16))) {
        return -EINVAL;
    }
    Dev::$map_ino = rd64(bo_rec($b) + 8);
    Dev::$map_off = $off & ((1 << DRM_BO_MAP_SHIFT) - 1);
    return DEVMAP_INO;
}

// ---- ioctls -----------------------------------------------------------------

// Copy a NUL-free string into a user buffer of $cap bytes; returns its length.
function drm_put_str(int $ubuf, int $cap, string $s): int
{
    $p = cstr_ptr($s);
    $n = kstrlen($p);
    $k = $n < $cap ? $n : $cap;
    if ($ubuf != 0 && $k > 0 && user_ok($ubuf, $k)) {
        kmemcpy($ubuf, $p, $k);
    }
    return $n;
}

function drm_mode_fill(int $m): void
{
    $w = Drm::$w;
    $h = Drm::$h;
    $htotal = $w + 160;
    $vtotal = $h + 23;
    kmemset($m, 0, 68);
    wr32($m, intdiv($htotal * $vtotal * 60, 1000));   // clock, kHz
    wr16($m + 4, $w);
    wr16($m + 6, $w + 48);
    wr16($m + 8, $w + 80);
    wr16($m + 10, $htotal);
    wr16($m + 12, 0);
    wr16($m + 14, $h);
    wr16($m + 16, $h + 3);
    wr16($m + 18, $h + 9);
    wr16($m + 20, $vtotal);
    wr16($m + 22, 0);
    wr32($m + 24, 60);              // vrefresh
    wr32($m + 28, 0x5);             // +hsync +vsync
    wr32($m + 32, 0x48);            // PREFERRED | DRIVER
    $p = $m + 36;
    $n = kput_dec_buf($p, $w);
    wr8($p + $n, 120);              // 'x'
    $n++;
    $n += kput_dec_buf($p + $n, $h);
}

// Decimal into a buffer; returns the length.
function kput_dec_buf(int $p, int $v): int
{
    $t = Sig::$tmp + 3000;
    $n = 0;
    if ($v == 0) {
        wr8($p, 48);
        return 1;
    }
    while ($v > 0) {
        wr8($t + $n, 48 + $v % 10);
        $v = intdiv($v, 10);
        $n++;
    }
    $i = 0;
    while ($i < $n) {
        wr8($p + $i, rd8($t + $n - 1 - $i));
        $i++;
    }
    return $n;
}

// Write $n u32 ids (or u64 values) to user array $ptr if the user's
// count $have is big enough.
function drm_put_u32s(int $ptr, int $have, int $n, int $a, int $b, int $c): bool
{
    if ($ptr == 0 || $have < $n || $n == 0) {
        return true;
    }
    if (!user_ok($ptr, $n * 4)) {
        return false;
    }
    if ($n > 0) {
        wr32($ptr, $a);
    }
    if ($n > 1) {
        wr32($ptr + 4, $b);
    }
    if ($n > 2) {
        wr32($ptr + 8, $c);
    }
    return true;
}

// Properties of an object: ids and current values.
function drm_obj_props(int $id, int $ids, int $vals): int
{
    if ($id == DRM_CONN_ID) {
        wr32($ids, DRM_PROP_DPMS);
        wr64($vals, Drm::$dpms);
        wr32($ids + 4, DRM_PROP_CRTC_ID);
        wr64($vals + 8, Drm::$scanout != 0 ? DRM_CRTC_ID : 0);
        return 2;
    }
    if ($id == DRM_PLANE_ID) {
        wr32($ids, DRM_PROP_TYPE);
        wr64($vals, 1);                 // primary
        wr32($ids + 4, DRM_PROP_FB_ID);
        wr64($vals + 8, Drm::$scanout);
        wr32($ids + 8, DRM_PROP_CRTC_ID);
        wr64($vals + 16, Drm::$scanout != 0 ? DRM_CRTC_ID : 0);
        return 3;
    }
    if ($id == DRM_CRTC_ID) {
        return 0;
    }
    return -1;
}

function drm_ioctl(int $of, int $f, int $req, int $arg): int
{
    if ((($req >> 8) & 0xFF) != 0x64) {
        return -ENOTTY;
    }
    $nr = $req & 0xFF;
    $size = ($req >> 16) & 0x3FFF;
    if ($size > 0 && !user_ok($arg, $size)) {
        return -EFAULT;
    }
    switch ($nr) {
        case 0x00: return drm_version($arg);
        case 0x02:                                   // GET_MAGIC
            wr32($arg, rd64($f + DF_MAGIC));
            return 0;
        case 0x11: return drm_auth_magic($f, rd32($arg));
        case 0x09: return drm_handle_close($f, rd32($arg));   // GEM_CLOSE
        case 0x0C: return drm_get_cap($arg);
        case 0x0D: return drm_set_client_cap($f, $arg);
        case 0x1E:                                   // SET_MASTER
            if (Drm::$master == $f) {
                return 0;
            }
            if (Drm::$master != 0) {
                return -EBUSY;
            }
            drm_set_master($f);
            return 0;
        case 0x1F:                                   // DROP_MASTER
            if (Drm::$master != $f) {
                return -EINVAL;
            }
            drm_drop_master($f);
            return 0;
        case 0x2D: return drm_prime_export($f, $arg);
        case 0x2E: return drm_prime_import($f, $arg);
        case 0xA0: return drm_getresources($arg);
        case 0xA1: return drm_getcrtc($arg);
        case 0xA2: return drm_setcrtc($f, $arg);
        case 0xA3: return 0;                         // CURSOR (software cursors)
        case 0xBB: return 0;                         // CURSOR2
        case 0xA4: return -EINVAL;                   // GETGAMMA: no gamma
        case 0xA5: return -EINVAL;                   // SETGAMMA
        case 0xA6: return drm_getencoder($arg);
        case 0xA7: return drm_getconnector($arg);
        case 0xAA: return drm_getproperty($arg);
        case 0xAB: return drm_setproperty(rd32($arg + 12), rd32($arg + 8), rd64($arg));
        case 0xBA: return drm_setproperty(rd32($arg + 12), rd32($arg + 8), rd64($arg));
        case 0xAC: return -ENOENT;                   // GETPROPBLOB: no blobs
        case 0xAD: return drm_getfb($arg);
        case 0xAE: return drm_addfb($f, $arg);
        case 0xAF: return drm_rmfb(rd32($arg));
        case 0xD0: return drm_rmfb(rd32($arg));      // CLOSEFB
        case 0xB0: return drm_page_flip($f, $arg);
        case 0xB1:                                   // DIRTYFB
            if (rd32($arg) == Drm::$scanout && Drm::$master == $f) {
                drm_show(Drm::$scanout);
            }
            return 0;
        case 0xB2: return drm_create_dumb($f, $arg);
        case 0xB3: return drm_map_dumb($f, $arg);
        case 0xB4: return drm_handle_close($f, rd32($arg));   // DESTROY_DUMB
        case 0xB5: return drm_getplaneresources($arg);
        case 0xB6: return drm_getplane($arg);
        case 0xB7: return drm_setplane($f, $arg);
        case 0xB8: return drm_addfb2($f, $arg);
        case 0xB9: return drm_obj_getprops($arg);
        case 0xBC: return -EINVAL;                   // ATOMIC: not offered
        case 0xBD: return -EINVAL;                   // CREATEPROPBLOB
        case 0xBE: return -EINVAL;                   // DESTROYPROPBLOB
        case 0xC6: return -EINVAL;                   // CREATE_LEASE: no leases
        case 0xC7: return -EINVAL;                   // LIST_LESSEES
        case 0xC8: return -EINVAL;
        case 0xC9: return -EINVAL;
    }
    return -EINVAL;
}

function drm_version(int $a): int
{
    wr32($a, 1);
    wr32($a + 4, 0);
    wr32($a + 8, 0);
    wr64($a + 16, drm_put_str(rd64($a + 24), rd64($a + 16), "phpdrm"));
    wr64($a + 32, drm_put_str(rd64($a + 40), rd64($a + 32), "20261220"));
    wr64($a + 48, drm_put_str(rd64($a + 56), rd64($a + 48), "phpkernel framebuffer"));
    return 0;
}

function drm_auth_magic(int $f, int $magic): int
{
    if (Drm::$master != $f) {
        return -EACCES;
    }
    if ($magic == 0) {
        return -EINVAL;
    }
    $i = 0;
    while ($i < Drm::$nfiles) {
        $o = rd64(Drm::$files + $i * 8);
        if (rd64($o + DF_MAGIC) == $magic) {
            wr64($o + DF_AUTH, 1);
            return 0;
        }
        $i++;
    }
    return -EINVAL;
}

function drm_get_cap(int $a): int
{
    $c = rd64($a);
    $v = -1;
    switch ($c) {
        case 0x1: $v = 1; break;      // DUMB_BUFFER
        case 0x2: $v = 0; break;      // VBLANK_HIGH_CRTC
        case 0x3: $v = 24; break;     // DUMB_PREFERRED_DEPTH
        case 0x4: $v = 0; break;      // DUMB_PREFER_SHADOW
        case 0x5: $v = 3; break;      // PRIME: import | export
        case 0x6: $v = 1; break;      // TIMESTAMP_MONOTONIC
        case 0x7: $v = 0; break;      // ASYNC_PAGE_FLIP
        case 0x8: $v = 64; break;     // CURSOR_WIDTH
        case 0x9: $v = 64; break;     // CURSOR_HEIGHT
        case 0x10: $v = 0; break;     // ADDFB2_MODIFIERS
        case 0x11: $v = 0; break;     // PAGE_FLIP_TARGET
        case 0x12: $v = 1; break;     // CRTC_IN_VBLANK_EVENT
        case 0x13: $v = 0; break;     // SYNCOBJ
        case 0x14: $v = 0; break;     // SYNCOBJ_TIMELINE
        case 0x15: $v = 0; break;     // ATOMIC_ASYNC_PAGE_FLIP
    }
    if ($v < 0) {
        return -EINVAL;
    }
    wr64($a + 8, $v);
    return 0;
}

function drm_set_client_cap(int $f, int $a): int
{
    $c = rd64($a);
    if ($c == 1 || $c == 4) {         // STEREO_3D, ASPECT_RATIO
        return 0;
    }
    if ($c == 2) {                    // UNIVERSAL_PLANES
        wr64($f + DF_UPLANES, rd64($a + 8));
        return 0;
    }
    if ($c == 3) {                    // ATOMIC: legacy modesetting only
        return -EOPNOTSUPP;
    }
    return -EINVAL;
}

function drm_getresources(int $a): int
{
    if (!drm_put_u32s(rd64($a + 8), rd32($a + 36), 1, DRM_CRTC_ID, 0, 0)) {
        return -EFAULT;
    }
    if (!drm_put_u32s(rd64($a + 16), rd32($a + 40), 1, DRM_CONN_ID, 0, 0)) {
        return -EFAULT;
    }
    if (!drm_put_u32s(rd64($a + 24), rd32($a + 44), 1, DRM_ENC_ID, 0, 0)) {
        return -EFAULT;
    }
    wr32($a + 32, 0);                 // count_fbs
    wr32($a + 36, 1);                 // crtcs
    wr32($a + 40, 1);                 // connectors
    wr32($a + 44, 1);                 // encoders
    wr32($a + 48, 1);
    wr32($a + 52, 8192);
    wr32($a + 56, 1);
    wr32($a + 60, 8192);
    return 0;
}

function drm_getcrtc(int $a): int
{
    if (rd32($a + 12) != DRM_CRTC_ID) {
        return -ENOENT;
    }
    wr32($a + 8, 0);
    wr32($a + 16, Drm::$scanout);
    wr32($a + 20, 0);
    wr32($a + 24, 0);
    wr32($a + 28, 0);                 // gamma_size
    if (Drm::$scanout != 0) {
        wr32($a + 32, 1);
        drm_mode_fill($a + 36);
    } else {
        wr32($a + 32, 0);
        kmemset($a + 36, 0, 68);
    }
    return 0;
}

function drm_setcrtc(int $f, int $a): int
{
    if (rd32($a + 12) != DRM_CRTC_ID) {
        return -ENOENT;
    }
    if (Drm::$master != $f) {
        return -EACCES;
    }
    $fb = rd32($a + 16);
    if ($fb == 0 || rd32($a + 32) == 0) {
        Drm::$scanout = 0;            // CRTC off
        return 0;
    }
    if (drm_fb_rec($fb) == 0) {
        return -ENOENT;
    }
    Drm::$scanout = $fb;
    Drm::$dpms = 0;
    drm_show($fb);
    return 0;
}

function drm_setplane(int $f, int $a): int
{
    if (rd32($a) != DRM_PLANE_ID) {
        return -ENOENT;
    }
    if (Drm::$master != $f) {
        return -EACCES;
    }
    $fb = rd32($a + 8);
    if ($fb != 0) {
        if (drm_fb_rec($fb) == 0) {
            return -ENOENT;
        }
        Drm::$scanout = $fb;
        drm_show($fb);
    }
    return 0;
}

function drm_getencoder(int $a): int
{
    if (rd32($a) != DRM_ENC_ID) {
        return -ENOENT;
    }
    wr32($a + 4, 5);                  // DRM_MODE_ENCODER_VIRTUAL
    wr32($a + 8, Drm::$scanout != 0 ? DRM_CRTC_ID : 0);
    wr32($a + 12, 1);
    wr32($a + 16, 0);
    return 0;
}

function drm_getconnector(int $a): int
{
    if (rd32($a + 48) != DRM_CONN_ID) {
        return -ENOENT;
    }
    $modes = rd64($a + 8);
    if ($modes != 0 && rd32($a + 32) >= 1) {
        if (!user_ok($modes, 68)) {
            return -EFAULT;
        }
        drm_mode_fill($modes);
    }
    $props = rd64($a + 16);
    $vals = rd64($a + 24);
    if ($props != 0 && $vals != 0 && rd32($a + 36) >= 2) {
        if (!user_ok($props, 8) || !user_ok($vals, 16)) {
            return -EFAULT;
        }
        drm_obj_props(DRM_CONN_ID, $props, $vals);
    }
    if (!drm_put_u32s(rd64($a), rd32($a + 40), 1, DRM_ENC_ID, 0, 0)) {
        return -EFAULT;
    }
    wr32($a + 32, 1);                 // count_modes
    wr32($a + 36, 2);                 // count_props
    wr32($a + 40, 1);                 // count_encoders
    wr32($a + 44, DRM_ENC_ID);
    wr32($a + 52, 15);                // DRM_MODE_CONNECTOR_VIRTUAL
    wr32($a + 56, 1);
    wr32($a + 60, 1);                 // connected
    wr32($a + 64, intdiv(Drm::$w * 254, 960));   // ~96 dpi, in mm
    wr32($a + 68, intdiv(Drm::$h * 254, 960));
    wr32($a + 72, 0);
    return 0;
}

function drm_getplaneresources(int $a): int
{
    if (!drm_put_u32s(rd64($a), rd32($a + 8), 1, DRM_PLANE_ID, 0, 0)) {
        return -EFAULT;
    }
    wr32($a + 8, 1);
    return 0;
}

function drm_getplane(int $a): int
{
    if (rd32($a) != DRM_PLANE_ID) {
        return -ENOENT;
    }
    wr32($a + 4, Drm::$scanout != 0 ? DRM_CRTC_ID : 0);
    wr32($a + 8, Drm::$scanout);
    wr32($a + 12, 1);
    wr32($a + 16, 0);
    if (!drm_put_u32s(rd64($a + 24), rd32($a + 20), 2, DRM_FORMAT_XRGB8888, DRM_FORMAT_ARGB8888, 0)) {
        return -EFAULT;
    }
    wr32($a + 20, 2);
    return 0;
}

function drm_obj_getprops(int $a): int
{
    $id = rd32($a + 20);
    $t = Sig::$tmp + 3200;
    $n = drm_obj_props($id, $t, $t + 64);
    if ($n < 0) {
        return -ENOENT;
    }
    $ids = rd64($a);
    $vals = rd64($a + 8);
    if ($n > 0 && $ids != 0 && $vals != 0 && rd32($a + 16) >= $n) {
        if (!user_ok($ids, $n * 4) || !user_ok($vals, $n * 8)) {
            return -EFAULT;
        }
        kmemcpy($ids, $t, $n * 4);
        kmemcpy($vals, $t + 64, $n * 8);
    }
    wr32($a + 16, $n);
    return 0;
}

function drm_getproperty(int $a): int
{
    $id = rd32($a + 16);
    $name = "";
    $flags = 0;
    $nenum = 0;
    if ($id == DRM_PROP_DPMS) {
        $name = "DPMS";
        $flags = 8;                   // DRM_MODE_PROP_ENUM
        $nenum = 4;
    } else if ($id == DRM_PROP_TYPE) {
        $name = "type";
        $flags = 8 | 4;               // ENUM | IMMUTABLE
        $nenum = 3;
    } else if ($id == DRM_PROP_CRTC_ID) {
        $name = "CRTC_ID";
        $flags = 64;                  // DRM_MODE_PROP_OBJECT
    } else if ($id == DRM_PROP_FB_ID) {
        $name = "FB_ID";
        $flags = 64;
    } else {
        return -ENOENT;
    }
    wr32($a + 20, $flags);
    kmemset($a + 24, 0, 32);
    $p = cstr_ptr($name);
    kmemcpy($a + 24, $p, kstrlen($p));
    $vals = rd64($a);
    $enums = rd64($a + 8);
    $nvals = $nenum;
    if ($flags == 64) {
        $nvals = 1;
    }
    if ($vals != 0 && rd32($a + 56) >= $nvals) {
        if (!user_ok($vals, $nvals * 8)) {
            return -EFAULT;
        }
        $i = 0;
        while ($i < $nvals) {
            wr64($vals + $i * 8, $flags == 64 ? ($id == DRM_PROP_FB_ID ? 0xFBFBFBFB : DRM_OBJECT_CRTC) : $i);
            $i++;
        }
    }
    if ($nenum > 0 && $enums != 0 && rd32($a + 60) >= $nenum) {
        if (!user_ok($enums, $nenum * 40)) {
            return -EFAULT;
        }
        kmemset($enums, 0, $nenum * 40);
        $i = 0;
        while ($i < $nenum) {
            $e = $enums + $i * 40;
            wr64($e, $i);
            $s = "";
            if ($id == DRM_PROP_DPMS) {
                $s = $i == 0 ? "On" : ($i == 1 ? "Standby" : ($i == 2 ? "Suspend" : "Off"));
            } else {
                $s = $i == 0 ? "Overlay" : ($i == 1 ? "Primary" : "Cursor");
            }
            $sp = cstr_ptr($s);
            kmemcpy($e + 8, $sp, kstrlen($sp));
            $i++;
        }
    }
    wr32($a + 56, $nvals);
    wr32($a + 60, $nenum);
    return 0;
}

function drm_setproperty(int $obj, int $prop, int $val): int
{
    if ($obj == DRM_CONN_ID && $prop == DRM_PROP_DPMS) {
        if ($val < 0 || $val > 3) {
            return -EINVAL;
        }
        Drm::$dpms = $val;
        if ($val == 0 && Drm::$scanout != 0) {
            drm_show(Drm::$scanout);
        }
        return 0;
    }
    return -EINVAL;
}

function drm_create_dumb(int $f, int $a): int
{
    $h = rd32($a);
    $w = rd32($a + 4);
    $bpp = rd32($a + 8);
    if ($w < 1 || $h < 1 || $w > 8192 || $h > 8192 || ($bpp != 32 && $bpp != 24 && $bpp != 16 && $bpp != 8)) {
        return -EINVAL;
    }
    $pitch = (intdiv($w * $bpp + 7, 8) + 63) & ~63;
    $size = page_up($pitch * $h);
    $b = bo_new($w, $h, $pitch, $size);
    if ($b < 0) {
        return $b;
    }
    $hd = drm_handle_new($f, $b);
    bo_put($b);                       // the handle holds it now
    if ($hd < 0) {
        return $hd;
    }
    wr32($a + 16, $hd);
    wr32($a + 20, $pitch);
    wr64($a + 24, $size);
    return 0;
}

function drm_map_dumb(int $f, int $a): int
{
    $b = drm_handle_bo($f, rd32($a));
    if ($b < 0) {
        return -ENOENT;
    }
    wr64($a + 8, ($b + 1) << DRM_BO_MAP_SHIFT);
    return 0;
}

function drm_prime_export(int $f, int $a): int
{
    $b = drm_handle_bo($f, rd32($a));
    if ($b < 0) {
        return -ENOENT;
    }
    $fl = rd32($a + 4);
    $of = of_alloc(rd64(bo_rec($b) + 8), O_RDWR, 0);
    if ($of == 0) {
        return -ENFILE;
    }
    wr64($of + OF_KIND, K_DMABUF);
    wr64($of + OF_OBJ, $b);
    bo_get($b);
    $fd = fd_install_file($of, ($fl & O_CLOEXEC) != 0, 0);
    if ($fd < 0) {
        of_put($of);
        return $fd;
    }
    wr32($a + 8, $fd);
    return 0;
}

function drm_prime_import(int $f, int $a): int
{
    $of = fd_file(s32(rd32($a + 8)));
    if ($of == 0) {
        return -EBADF;
    }
    if (rd64($of + OF_KIND) != K_DMABUF) {
        return -EINVAL;
    }
    $h = drm_handle_new($f, rd64($of + OF_OBJ));
    if ($h < 0) {
        return $h;
    }
    wr32($a, $h);
    return 0;
}

function drm_addfb2(int $f, int $a): int
{
    $b = drm_handle_bo($f, rd32($a + 20));
    if ($b < 0) {
        return -ENOENT;
    }
    if (rd32($a + 52) != 0) {         // offsets[0]
        return -EINVAL;
    }
    $id = drm_fb_new($f, $b, rd32($a + 4), rd32($a + 8), rd32($a + 36), rd32($a + 12));
    if ($id < 0) {
        return $id;
    }
    wr32($a, $id);
    return 0;
}

function drm_addfb(int $f, int $a): int
{
    $b = drm_handle_bo($f, rd32($a + 24));
    if ($b < 0) {
        return -ENOENT;
    }
    if (rd32($a + 16) != 32) {
        return -EINVAL;
    }
    $fmt = rd32($a + 20) == 32 ? DRM_FORMAT_ARGB8888 : DRM_FORMAT_XRGB8888;
    $id = drm_fb_new($f, $b, rd32($a + 4), rd32($a + 8), rd32($a + 12), $fmt);
    if ($id < 0) {
        return $id;
    }
    wr32($a, $id);
    return 0;
}

function drm_getfb(int $a): int
{
    $r = drm_fb_rec(rd32($a));
    if ($r == 0) {
        return -ENOENT;
    }
    wr32($a + 4, rd64($r + 8));
    wr32($a + 8, rd64($r + 16));
    wr32($a + 12, rd64($r + 24));
    wr32($a + 16, 32);
    wr32($a + 20, 24);
    wr32($a + 24, 0);                 // no handle for you
    return 0;
}

function drm_rmfb(int $id): int
{
    if (drm_fb_rec($id) == 0) {
        return -ENOENT;
    }
    drm_fb_destroy($id - DRM_FB_BASE);
    return 0;
}

function drm_page_flip(int $f, int $a): int
{
    if (rd32($a) != DRM_CRTC_ID) {
        return -ENOENT;
    }
    if (Drm::$master != $f) {
        return -EACCES;
    }
    $fb = rd32($a + 4);
    if (drm_fb_rec($fb) == 0) {
        return -ENOENT;
    }
    if (Drm::$scanout == 0) {
        return -EINVAL;               // CRTC is off
    }
    $flags = rd32($a + 8);
    if (Drm::$flip_file != 0) {
        return -EBUSY;
    }
    Drm::$scanout = $fb;
    drm_show($fb);
    if (($flags & 1) != 0) {          // PAGE_FLIP_EVENT
        Drm::$flip_file = $f;
        Drm::$flip_data = rd64($a + 16);
        Drm::$flip_due = drm_next_vblank();
    }
    return 0;
}
