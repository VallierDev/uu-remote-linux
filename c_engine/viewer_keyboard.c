/* Replay a local compositor shortcut through zwp_virtual_keyboard_v1. The viewer runs on native
   Wayland and keeps a shortcuts inhibitor active while routing keys; to let a configured local
   shortcut execute on the local desktop, it temporarily drops the inhibitor and injects the
   chord as a fresh virtual keyboard. libwayland-client is resolved at runtime so builds without
   Wayland headers and X11-only sessions keep working. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

struct wl_interface;
struct wl_message {
    const char *name;
    const char *signature;
    const struct wl_interface **types;
};
struct wl_interface {
    const char *name;
    int version;
    int method_count;
    const struct wl_message *methods;
    int event_count;
    const struct wl_message *events;
};
struct wl_display;
struct wl_registry;
struct wl_proxy;
struct wl_registry_listener {
    void (*global)(void *data, struct wl_registry *registry, uint32_t name,
                   const char *interface, uint32_t version);
    void (*global_remove)(void *data, struct wl_registry *registry, uint32_t name);
};
struct vk_api {
    void *lib;
    struct wl_display *(*connect_display)(const char *);
    void (*disconnect_display)(struct wl_display *);
    int (*roundtrip)(struct wl_display *);
    int (*flush)(struct wl_display *);
    void *(*marshal_flags)(struct wl_proxy *, uint32_t, const struct wl_interface *,
                           uint32_t, uint32_t, ...);
    int (*add_listener)(struct wl_proxy *, void (**)(void), void *);
};
static struct vk_api api;
static int api_ready;
static const struct wl_interface *registry_iface, *seat_iface;
static struct wl_interface vk_iface;
static struct wl_interface manager_iface;
static const struct wl_interface *manager_types[2];

static int load_api(void) {
    if (api_ready) return api.lib != NULL;
    api.lib = dlopen("libwayland-client.so.0", RTLD_LAZY | RTLD_LOCAL);
    if (!api.lib) { api_ready = 1; return 0; }
#define LOAD(field, symbol) do { *(void **)(&api.field) = dlsym(api.lib, symbol); if (!api.field) goto fail; } while (0)
    LOAD(connect_display, "wl_display_connect");
    LOAD(disconnect_display, "wl_display_disconnect");
    LOAD(roundtrip, "wl_display_roundtrip");
    LOAD(flush, "wl_display_flush");
    LOAD(marshal_flags, "wl_proxy_marshal_flags");
    LOAD(add_listener, "wl_proxy_add_listener");
#undef LOAD
    registry_iface = dlsym(api.lib, "wl_registry_interface");
    seat_iface = dlsym(api.lib, "wl_seat_interface");
    if (!registry_iface || !seat_iface) goto fail;
    static const struct wl_interface *vk_keymap_types[] = {NULL, NULL, NULL, NULL};
    static const struct wl_interface *vk_key_types[] = {NULL, NULL, NULL, NULL};
    static const struct wl_interface *vk_mod_types[] = {NULL, NULL, NULL, NULL};
    static const struct wl_interface *vk_destroy_types[] = {NULL, NULL, NULL, NULL};
    static const struct wl_message vk_requests[] = {
        {"keymap", "uhu", vk_keymap_types},
        {"key", "uuu", vk_key_types},
        {"modifiers", "uuuu", vk_mod_types},
        {"destroy", "", vk_destroy_types},
    };
    static const struct wl_message manager_requests[] = {
        {"create_virtual_keyboard", "on", manager_types},
    };
    vk_iface = (struct wl_interface){"zwp_virtual_keyboard_v1", 1, 4, vk_requests, 0, NULL};
    manager_iface = (struct wl_interface){"zwp_virtual_keyboard_manager_v1", 1, 1,
                                          manager_requests, 0, NULL};
    manager_types[0] = seat_iface;
    manager_types[1] = &vk_iface;
    api_ready = 1;
    return 1;
fail:
    dlclose(api.lib);
    api.lib = NULL;
    api_ready = 1;
    return 0;
}

struct globals {
    uint32_t seat, manager;
};
static void on_global(void *data, struct wl_registry *registry, uint32_t name,
                      const char *interface, uint32_t version) {
    (void)registry; (void)version;
    struct globals *g = data;
    if (!strcmp(interface, "wl_seat") && !g->seat) g->seat = name;
    else if (!strcmp(interface, "zwp_virtual_keyboard_manager_v1") && !g->manager) g->manager = name;
}
static void on_remove(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data; (void)registry; (void)name;
}
static uint32_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint32_t)((uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u);
}

/* mods is the XKB modifier mask: Shift=1, Ctrl=4, Alt=8, Super=64. key is a Linux evdev keycode. */
int uu_viewer_keyboard_replay(uint32_t mods, uint32_t key) {
    if (!key && !mods) return 0;
    if (!load_api()) return 0;
    struct wl_display *display = api.connect_display(NULL);
    if (!display) return 0;
    int ok = 0;
    struct wl_registry *registry = NULL;
    struct wl_proxy *seat = NULL, *manager = NULL, *vk = NULL;
    registry = api.marshal_flags((struct wl_proxy *)display, 1, registry_iface, 1, 0, NULL);
    if (!registry) goto out;
    static const struct wl_registry_listener listener = {on_global, on_remove};
    struct globals g = {0, 0};
    if (api.add_listener((struct wl_proxy *)registry, (void (**)(void))&listener, &g) < 0) goto out;
    if (api.roundtrip(display) < 0 || !g.seat || !g.manager) goto out;
    seat = api.marshal_flags((struct wl_proxy *)registry, 0, seat_iface, 1, 0,
                             g.seat, "wl_seat", 1, NULL);
    manager = api.marshal_flags((struct wl_proxy *)registry, 0, &manager_iface, 1, 0,
                                g.manager, "zwp_virtual_keyboard_manager_v1", 1, NULL);
    if (!seat || !manager) goto out;
    vk = api.marshal_flags(manager, 0, &vk_iface, 1, 0, seat, NULL);
    if (!vk) goto out;
    static const char keymap[] =
        "xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" }; "
        "xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; "
        "xkb_symbols { include \"pc+us+inet(evdev)\" }; };\n";
    int fd = memfd_create("uuremote-replay", MFD_CLOEXEC);
    if (fd < 0) goto out;
    size_t length = sizeof(keymap) - 1;
    int written = write(fd, keymap, length) == (ssize_t)length;
    if (written) { lseek(fd, 0, SEEK_SET); api.marshal_flags(vk, 0, NULL, 1, 0, 1u, fd, (uint32_t)length); }
    close(fd);
    if (!written || api.roundtrip(display) < 0) goto out;
    /* Send modifier key events and the modifier mask, matching the order of a physical chord. */
    unsigned mod_keys[4];
    unsigned mod_count = 0;
    uint32_t key_mod = 0;
    if (mods & 4u) mod_keys[mod_count++] = 29;   /* KEY_LEFTCTRL */
    if (mods & 8u) mod_keys[mod_count++] = 56;   /* KEY_LEFTALT */
    if (mods & 1u) mod_keys[mod_count++] = 42;   /* KEY_LEFTSHIFT */
    if (mods & 64u) mod_keys[mod_count++] = 125; /* KEY_LEFTMETA */
    if (key == 29u || key == 97u) key_mod = 4u;
    else if (key == 56u || key == 100u) key_mod = 8u;
    else if (key == 42u || key == 54u) key_mod = 1u;
    else if (key == 125u || key == 126u) key_mod = 64u;
    api.marshal_flags(vk, 2, NULL, 1, 0, mods, 0u, 0u, 0u);
    for (unsigned i = 0; i < mod_count; i++)
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), mod_keys[i], 1u);
    if (key) {
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), key, 1u);
        if (key_mod) api.marshal_flags(vk, 2, NULL, 1, 0, mods | key_mod, 0u, 0u, 0u);
    }
    api.flush(display);
    usleep(20000);
    if (key) {
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), key, 0u);
        if (key_mod && mods) api.marshal_flags(vk, 2, NULL, 1, 0, mods, 0u, 0u, 0u);
    }
    for (unsigned i = mod_count; i > 0; i--)
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), mod_keys[i - 1], 0u);
    api.marshal_flags(vk, 2, NULL, 1, 0, 0u, 0u, 0u, 0u);
    api.flush(display);
    ok = api.roundtrip(display) >= 0;
out:
    if (display) api.disconnect_display(display);
    return ok;
}
