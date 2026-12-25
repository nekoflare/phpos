// udevtest: what libudev enumerates (dlopen'd so no headers are needed).
#include <dlfcn.h>
#include <stdio.h>
typedef void *P;
int main(int argc, char **argv)
{
    P h = dlopen("libudev.so.1", RTLD_NOW);
    if (!h) { printf("dlopen: %s\n", dlerror()); return 1; }
#define F(r, n, ...) r (*n)(__VA_ARGS__) = dlsym(h, #n)
    F(P, udev_new, void);
    F(P, udev_enumerate_new, P);
    F(int, udev_enumerate_add_match_subsystem, P, const char *);
    F(int, udev_enumerate_scan_devices, P);
    F(P, udev_enumerate_get_list_entry, P);
    F(P, udev_list_entry_get_next, P);
    F(const char *, udev_list_entry_get_name, P);
    F(P, udev_device_new_from_syspath, P, const char *);
    F(const char *, udev_device_get_devnode, P);
    F(const char *, udev_device_get_subsystem, P);
    F(const char *, udev_device_get_property_value, P, const char *);
    F(int, udev_device_get_is_initialized, P);
    F(const char *, udev_device_get_sysname, P);
    P u = udev_new();
    P e = udev_enumerate_new(u);
    udev_enumerate_add_match_subsystem(e, argc > 1 ? argv[1] : "input");
    printf("scan = %d\n", udev_enumerate_scan_devices(e));
    for (P l = udev_enumerate_get_list_entry(e); l; l = udev_list_entry_get_next(l)) {
        const char *s = udev_list_entry_get_name(l);
        P d = udev_device_new_from_syspath(u, s);
        printf("%s\n  dev=%p sysname=%s node=%s subsys=%s init=%d ID_INPUT=%s seat=%s\n", s, d,
               d ? udev_device_get_sysname(d) : "-", d ? udev_device_get_devnode(d) : "-",
               d ? udev_device_get_subsystem(d) : "-", d ? udev_device_get_is_initialized(d) : -1,
               d ? udev_device_get_property_value(d, "ID_INPUT") : "-",
               d ? udev_device_get_property_value(d, "ID_SEAT") : "-");
    }
    return 0;
}
