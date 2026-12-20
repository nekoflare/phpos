// Limine boot protocol interface: the request structures Limine fills in
// before jumping to kmain(), plus flat int64 accessors so PHP can read the
// responses without knowing any struct layouts.

#include <stdint.h>
#include <stddef.h>
#include <limine.h>

__attribute__((used, section(".limine_requests_start")))
static volatile uint64_t requests_start[] = LIMINE_REQUESTS_START_MARKER;

__attribute__((used, section(".limine_requests")))
static volatile uint64_t base_revision[] = LIMINE_BASE_REVISION(6);

__attribute__((used, section(".limine_requests")))
static volatile struct limine_hhdm_request hhdm_req = { .id = LIMINE_HHDM_REQUEST_ID, .revision = 0 };

__attribute__((used, section(".limine_requests")))
static volatile struct limine_memmap_request memmap_req = { .id = LIMINE_MEMMAP_REQUEST_ID, .revision = 0 };

__attribute__((used, section(".limine_requests")))
static volatile struct limine_module_request module_req = { .id = LIMINE_MODULE_REQUEST_ID, .revision = 0 };

__attribute__((used, section(".limine_requests")))
static volatile struct limine_executable_cmdline_request cmdline_req = { .id = LIMINE_EXECUTABLE_CMDLINE_REQUEST_ID, .revision = 0 };

__attribute__((used, section(".limine_requests")))
static volatile struct limine_framebuffer_request fb_req = { .id = LIMINE_FRAMEBUFFER_REQUEST_ID, .revision = 0 };

__attribute__((used, section(".limine_requests_end")))
static volatile uint64_t requests_end[] = LIMINE_REQUESTS_END_MARKER;

int64_t boot_revision_ok(void) {
    return LIMINE_BASE_REVISION_SUPPORTED(base_revision) ? 1 : 0;
}

int64_t boot_hhdm(void) {
    return hhdm_req.response ? (int64_t)hhdm_req.response->offset : 0;
}

int64_t boot_memmap_count(void) {
    return memmap_req.response ? (int64_t)memmap_req.response->entry_count : 0;
}

static struct limine_memmap_entry *mm_entry(int64_t i) {
    if (!memmap_req.response || i < 0 || (uint64_t)i >= memmap_req.response->entry_count) return NULL;
    return memmap_req.response->entries[i];
}

int64_t boot_memmap_base(int64_t i) { struct limine_memmap_entry *e = mm_entry(i); return e ? (int64_t)e->base : 0; }
int64_t boot_memmap_len(int64_t i)  { struct limine_memmap_entry *e = mm_entry(i); return e ? (int64_t)e->length : 0; }
int64_t boot_memmap_type(int64_t i) { struct limine_memmap_entry *e = mm_entry(i); return e ? (int64_t)e->type : -1; }

int64_t boot_module_count(void) {
    return module_req.response ? (int64_t)module_req.response->module_count : 0;
}

static struct limine_file *module(int64_t i) {
    if (!module_req.response || i < 0 || (uint64_t)i >= module_req.response->module_count) return NULL;
    return module_req.response->modules[i];
}

// Address is a higher-half (HHDM) virtual address.
int64_t boot_module_addr(int64_t i) { struct limine_file *f = module(i); return f ? (int64_t)f->address : 0; }
int64_t boot_module_size(int64_t i) { struct limine_file *f = module(i); return f ? (int64_t)f->size : 0; }
int64_t boot_module_path(int64_t i) { struct limine_file *f = module(i); return f ? (int64_t)f->path : 0; }

// Kernel command line (NUL-terminated), or 0.
int64_t boot_cmdline(void) {
    return cmdline_req.response ? (int64_t)cmdline_req.response->cmdline : 0;
}

extern void kmain_php(void);

void kmain(void) {
    kmain_php();
    for (;;) __asm__ volatile ("cli; hlt");
}

// First framebuffer: geometry, plus pixel format packed as
// rsize | rshift<<8 | gsize<<16 | gshift<<24 | bsize<<32 | bshift<<40.
static struct limine_framebuffer *fb0(void) {
    struct limine_framebuffer_response *r = fb_req.response;
    return (r && r->framebuffer_count > 0) ? r->framebuffers[0] : 0;
}
int64_t boot_fb_addr(void)   { struct limine_framebuffer *f = fb0(); return f ? (int64_t)f->address : 0; }
int64_t boot_fb_width(void)  { struct limine_framebuffer *f = fb0(); return f ? (int64_t)f->width : 0; }
int64_t boot_fb_height(void) { struct limine_framebuffer *f = fb0(); return f ? (int64_t)f->height : 0; }
int64_t boot_fb_pitch(void)  { struct limine_framebuffer *f = fb0(); return f ? (int64_t)f->pitch : 0; }
int64_t boot_fb_bpp(void)    { struct limine_framebuffer *f = fb0(); return f ? (int64_t)f->bpp : 0; }
int64_t boot_fb_format(void) {
    struct limine_framebuffer *f = fb0();
    if (!f) return 0;
    return (int64_t)f->red_mask_size | (int64_t)f->red_mask_shift << 8 |
           (int64_t)f->green_mask_size << 16 | (int64_t)f->green_mask_shift << 24 |
           (int64_t)f->blue_mask_size << 32 | (int64_t)f->blue_mask_shift << 40;
}
