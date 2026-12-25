/*
 * wl-hello: minimal Wayland client (wl_shm + xdg-shell).
 *
 * Connects to $WAYLAND_DISPLAY, creates a ~400x300 xdg_toplevel filled with
 * a gradient, and keeps redrawing on frame callbacks. Prints progress to
 * stderr. Exits when the compositor closes the toplevel.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>
#include "xdg-shell-client-protocol.h"

struct app {
	struct wl_display *display;
	struct wl_registry *registry;
	struct wl_compositor *compositor;
	struct wl_shm *shm;
	struct xdg_wm_base *wm_base;
	struct wl_surface *surface;
	struct xdg_surface *xdg_surface;
	struct xdg_toplevel *toplevel;
	int width, height;
	bool configured;
	bool running;
	unsigned frame;
};

static void die(const char *msg) {
	fprintf(stderr, "wl-hello: %s (errno=%d %s)\n", msg, errno, strerror(errno));
	exit(1);
}

static int create_shm_fd(size_t size) {
	int fd = -1;
#ifdef MFD_CLOEXEC
	fd = memfd_create("wl-hello", MFD_CLOEXEC);
#endif
	if (fd < 0) {
		/* fallback: file in XDG_RUNTIME_DIR */
		const char *dir = getenv("XDG_RUNTIME_DIR");
		char path[4096];
		snprintf(path, sizeof(path), "%s/wl-hello-XXXXXX", dir ? dir : "/tmp");
		fd = mkostemp(path, O_CLOEXEC);
		if (fd < 0)
			return -1;
		unlink(path);
	}
	if (ftruncate(fd, (off_t)size) < 0) {
		close(fd);
		return -1;
	}
	return fd;
}

static void buffer_release(void *data, struct wl_buffer *buffer) {
	(void)data;
	wl_buffer_destroy(buffer);
}
static const struct wl_buffer_listener buffer_listener = {
	.release = buffer_release,
};

static struct wl_buffer *draw(struct app *app) {
	int w = app->width, h = app->height, stride = w * 4;
	size_t size = (size_t)stride * h;
	int fd = create_shm_fd(size);
	if (fd < 0)
		die("shm fd");
	uint32_t *px = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	if (px == MAP_FAILED)
		die("mmap");
	struct wl_shm_pool *pool = wl_shm_create_pool(app->shm, fd, (int32_t)size);
	struct wl_buffer *buf = wl_shm_pool_create_buffer(pool, 0, w, h, stride,
		WL_SHM_FORMAT_XRGB8888);
	wl_shm_pool_destroy(pool);
	close(fd);

	unsigned off = app->frame * 2;
	for (int y = 0; y < h; y++) {
		for (int x = 0; x < w; x++) {
			uint8_t r = (uint8_t)(x * 255 / (w > 1 ? w - 1 : 1));
			uint8_t g = (uint8_t)(y * 255 / (h > 1 ? h - 1 : 1));
			uint8_t b = (uint8_t)((x + y + off) & 0xff);
			px[y * w + x] = 0xff000000u | (r << 16) | (g << 8) | b;
		}
	}
	munmap(px, size);
	wl_buffer_add_listener(buf, &buffer_listener, NULL);
	return buf;
}

static const struct wl_callback_listener frame_listener;

static void redraw(struct app *app) {
	struct wl_buffer *buf = draw(app);
	wl_surface_attach(app->surface, buf, 0, 0);
	wl_surface_damage_buffer(app->surface, 0, 0, app->width, app->height);
	struct wl_callback *cb = wl_surface_frame(app->surface);
	wl_callback_add_listener(cb, &frame_listener, app);
	wl_surface_commit(app->surface);
}

static void frame_done(void *data, struct wl_callback *cb, uint32_t time) {
	struct app *app = data;
	(void)time;
	wl_callback_destroy(cb);
	app->frame++;
	if (app->frame <= 5 || app->frame % 60 == 0)
		fprintf(stderr, "wl-hello: frame %u\n", app->frame);
	redraw(app);
}
static const struct wl_callback_listener frame_listener = {
	.done = frame_done,
};

static void wm_base_ping(void *data, struct xdg_wm_base *wm, uint32_t serial) {
	(void)data;
	xdg_wm_base_pong(wm, serial);
}
static const struct xdg_wm_base_listener wm_base_listener = {
	.ping = wm_base_ping,
};

static void xdg_surface_configure(void *data, struct xdg_surface *xs, uint32_t serial) {
	struct app *app = data;
	xdg_surface_ack_configure(xs, serial);
	if (!app->configured) {
		app->configured = true;
		fprintf(stderr, "wl-hello: configured %dx%d\n", app->width, app->height);
		redraw(app);
	}
}
static const struct xdg_surface_listener xdg_surface_listener = {
	.configure = xdg_surface_configure,
};

static void toplevel_configure(void *data, struct xdg_toplevel *t,
		int32_t w, int32_t h, struct wl_array *states) {
	struct app *app = data;
	(void)t;
	(void)states;
	if (w > 0 && h > 0) {
		app->width = w;
		app->height = h;
	}
}
static void toplevel_close(void *data, struct xdg_toplevel *t) {
	struct app *app = data;
	(void)t;
	fprintf(stderr, "wl-hello: close requested\n");
	app->running = false;
}
static const struct xdg_toplevel_listener toplevel_listener = {
	.configure = toplevel_configure,
	.close = toplevel_close,
};

static void registry_global(void *data, struct wl_registry *reg, uint32_t name,
		const char *iface, uint32_t version) {
	struct app *app = data;
	if (strcmp(iface, wl_compositor_interface.name) == 0) {
		app->compositor = wl_registry_bind(reg, name, &wl_compositor_interface,
			version < 4 ? version : 4);
	} else if (strcmp(iface, wl_shm_interface.name) == 0) {
		app->shm = wl_registry_bind(reg, name, &wl_shm_interface, 1);
	} else if (strcmp(iface, xdg_wm_base_interface.name) == 0) {
		app->wm_base = wl_registry_bind(reg, name, &xdg_wm_base_interface, 1);
		xdg_wm_base_add_listener(app->wm_base, &wm_base_listener, app);
	}
}
static void registry_global_remove(void *data, struct wl_registry *reg, uint32_t name) {
	(void)data;
	(void)reg;
	(void)name;
}
static const struct wl_registry_listener registry_listener = {
	.global = registry_global,
	.global_remove = registry_global_remove,
};

int main(void) {
	struct app app = { .width = 400, .height = 300, .running = true };

	app.display = wl_display_connect(NULL);
	if (!app.display)
		die("wl_display_connect failed (is WAYLAND_DISPLAY/XDG_RUNTIME_DIR set?)");
	fprintf(stderr, "wl-hello: connected\n");

	app.registry = wl_display_get_registry(app.display);
	wl_registry_add_listener(app.registry, &registry_listener, &app);
	if (wl_display_roundtrip(app.display) < 0)
		die("roundtrip");
	if (!app.compositor || !app.shm || !app.wm_base) {
		fprintf(stderr, "wl-hello: missing globals: compositor=%p shm=%p xdg_wm_base=%p\n",
			(void *)app.compositor, (void *)app.shm, (void *)app.wm_base);
		return 1;
	}
	fprintf(stderr, "wl-hello: got globals\n");

	app.surface = wl_compositor_create_surface(app.compositor);
	app.xdg_surface = xdg_wm_base_get_xdg_surface(app.wm_base, app.surface);
	xdg_surface_add_listener(app.xdg_surface, &xdg_surface_listener, &app);
	app.toplevel = xdg_surface_get_toplevel(app.xdg_surface);
	xdg_toplevel_add_listener(app.toplevel, &toplevel_listener, &app);
	xdg_toplevel_set_title(app.toplevel, "wl-hello");
	xdg_toplevel_set_app_id(app.toplevel, "wl-hello");
	wl_surface_commit(app.surface);

	while (app.running && wl_display_dispatch(app.display) != -1) {
	}

	fprintf(stderr, "wl-hello: exiting\n");
	xdg_toplevel_destroy(app.toplevel);
	xdg_surface_destroy(app.xdg_surface);
	wl_surface_destroy(app.surface);
	wl_display_disconnect(app.display);
	return 0;
}
