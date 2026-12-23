/* Replay a local compositor shortcut through zwp_virtual_keyboard_v1. The viewer runs on native
   Wayland and keeps a shortcuts inhibitor active while routing keys; to let a configured local
   shortcut execute on the local desktop, it temporarily drops the inhibitor and injects the
   chord as a fresh virtual keyboard. libwayland-client is resolved at runtime so builds without
   Wayland headers and X11-only sessions keep working. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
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
    void (*destroy_proxy)(struct wl_proxy *);
    int (*add_listener)(struct wl_proxy *, void (**)(void), void *);
};
static struct vk_api api;
static int api_ready;
static pthread_mutex_t api_lock = PTHREAD_MUTEX_INITIALIZER;
static const struct wl_interface *registry_iface, *seat_iface;
static struct wl_interface vk_iface;
static struct wl_interface manager_iface;
static const struct wl_interface *manager_types[2];

static int load_api(void) {
    pthread_mutex_lock(&api_lock);
    if (api_ready) {
        int ok = api.lib != NULL;
        pthread_mutex_unlock(&api_lock);
        return ok;
    }
    api.lib = dlopen("libwayland-client.so.0", RTLD_LAZY | RTLD_LOCAL);
    if (!api.lib) {
        api_ready = 1;
        pthread_mutex_unlock(&api_lock);
        return 0;
    }
#define LOAD(field, symbol) do { *(void **)(&api.field) = dlsym(api.lib, symbol); if (!api.field) goto fail; } while (0)
    LOAD(connect_display, "wl_display_connect");
    LOAD(disconnect_display, "wl_display_disconnect");
    LOAD(roundtrip, "wl_display_roundtrip");
    LOAD(flush, "wl_display_flush");
    LOAD(marshal_flags, "wl_proxy_marshal_flags");
    LOAD(destroy_proxy, "wl_proxy_destroy");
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
    pthread_mutex_unlock(&api_lock);
    return 1;
fail:
    dlclose(api.lib);
    api.lib = NULL;
    api_ready = 1;
    pthread_mutex_unlock(&api_lock);
    return 0;
}

struct globals {
    uint32_t seat, manager;
};
static void on_global(void *data, struct wl_registry *registry, uint32_t name,
                      const char *interface, uint32_t version) {
    (void)registry; (void)version;
    if (!data || !interface) return;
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

struct xkb_sym_api {
    void *lib;
    uint32_t (*from_name)(const char *, int);
    uint32_t (*to_lower)(uint32_t);
    uint32_t (*to_upper)(uint32_t);
    uint32_t (*to_utf32)(uint32_t);
    uint32_t (*utf32_to_keysym)(uint32_t);
};
static struct xkb_sym_api xkb_api;
static int xkb_api_ready;

static int load_xkb_api(void) {
    pthread_mutex_lock(&api_lock);
    if (xkb_api_ready) {
        int ok = xkb_api.lib != NULL;
        pthread_mutex_unlock(&api_lock);
        return ok;
    }
    xkb_api.lib = dlopen("libxkbcommon.so.0", RTLD_LAZY | RTLD_LOCAL);
    if (!xkb_api.lib) {
        xkb_api_ready = 1;
        pthread_mutex_unlock(&api_lock);
        return 0;
    }
#define LOAD_XKB(field, symbol) do { *(void **)(&xkb_api.field) = dlsym(xkb_api.lib, symbol); if (!xkb_api.field) goto fail; } while (0)
    LOAD_XKB(from_name, "xkb_keysym_from_name");
    LOAD_XKB(to_lower, "xkb_keysym_to_lower");
    LOAD_XKB(to_upper, "xkb_keysym_to_upper");
    LOAD_XKB(to_utf32, "xkb_keysym_to_utf32");
    LOAD_XKB(utf32_to_keysym, "xkb_utf32_to_keysym");
#undef LOAD_XKB
    xkb_api_ready = 1;
    pthread_mutex_unlock(&api_lock);
    return 1;
fail:
    dlclose(xkb_api.lib);
    xkb_api.lib = NULL;
    xkb_api_ready = 1;
    pthread_mutex_unlock(&api_lock);
    return 0;
}

int uu_viewer_xkb_symbol_from_name(const char *name, uint32_t *out_utf32) {
    if (!name || !out_utf32 || !load_xkb_api()) return 0;
    uint32_t ks = xkb_api.from_name(name, 1 /* XKB_KEYSYM_CASE_INSENSITIVE */);
    if (!ks || (ks >= 0xfe00u && ks <= 0xffffu)) return 0;
    uint32_t lo = xkb_api.to_lower(ks);
    uint32_t u32 = xkb_api.to_utf32(lo);
    if (u32 < 0x20u) return 0;
    *out_utf32 = u32;
    return 1;
}

void uu_viewer_xkb_keysyms_for_utf32(uint32_t utf32, uint32_t *out_lo, uint32_t *out_hi) {
    if (!out_lo || !out_hi) return;
    if (load_xkb_api()) {
        uint32_t ks = xkb_api.utf32_to_keysym(utf32);
        if (ks) {
            *out_lo = xkb_api.to_lower(ks);
            *out_hi = xkb_api.to_upper(ks);
            return;
        }
    }
    if (utf32 >= 0x20u && utf32 <= 0xffu) {
        uint32_t lo = (utf32 >= 'A' && utf32 <= 'Z') ? (utf32 + 32u) : utf32;
        uint32_t hi = (lo >= 'a' && lo <= 'z') ? (lo - 32u) : lo;
        *out_lo = lo;
        *out_hi = hi;
    } else if (utf32 > 0xffu && utf32 <= 0x10ffffu) {
        *out_lo = 0x01000000u | utf32;
        *out_hi = *out_lo;
    } else {
        *out_lo = 0;
        *out_hi = 0;
    }
}

static uint32_t modifier_mask_for_evdev(uint32_t key) {
    if (key == 29u || key == 97u) return 4u;
    if (key == 56u || key == 100u) return 8u;
    if (key == 42u || key == 54u) return 1u;
    if (key == 125u || key == 126u) return 64u;
    return 0u;
}

static unsigned collect_mod_keys(uint32_t mods, uint32_t key, uint32_t avoid_left, unsigned mod_keys[4]) {
    unsigned mod_count = 0;
    if (mods & 4u) mod_keys[mod_count++] = (key == 29u || ((avoid_left & 4u) && key != 97u)) ? 97u : 29u;
    if (mods & 8u) mod_keys[mod_count++] = (key == 56u || ((avoid_left & 8u) && key != 100u)) ? 100u : 56u;
    if (mods & 1u) mod_keys[mod_count++] = (key == 42u || ((avoid_left & 1u) && key != 54u)) ? 54u : 42u;
    if (mods & 64u) mod_keys[mod_count++] = (key == 125u || ((avoid_left & 64u) && key != 126u)) ? 126u : 125u;
    return mod_count;
}

static int open_virtual_keyboard(uint32_t key, uint32_t key_mod, uint32_t keysym_lo, uint32_t keysym_hi,
                                 struct wl_display **out_display, struct wl_proxy **out_vk) {
    if (!load_api()) return 0;
    struct wl_display *display = api.connect_display(NULL);
    if (!display) return 0;
    struct wl_registry *registry = NULL;
    struct wl_proxy *seat = NULL, *manager = NULL, *vk = NULL;
    registry = api.marshal_flags((struct wl_proxy *)display, 1, registry_iface, 1, 0, NULL);
    if (!registry) goto fail;
    static const struct wl_registry_listener listener = {on_global, on_remove};
    struct globals g = {0, 0};
    if (api.add_listener((struct wl_proxy *)registry, (void (**)(void))&listener, &g) < 0) goto fail;
    if (api.roundtrip(display) < 0 || !g.seat || !g.manager) goto fail;
    seat = api.marshal_flags((struct wl_proxy *)registry, 0, seat_iface, 1, 0,
                             g.seat, "wl_seat", 1, NULL);
    manager = api.marshal_flags((struct wl_proxy *)registry, 0, &manager_iface, 1, 0,
                                g.manager, "zwp_virtual_keyboard_manager_v1", 1, NULL);
    /* Destroy the registry before returning so later round trips never dispatch into `g`. */
    api.destroy_proxy((struct wl_proxy *)registry);
    registry = NULL;
    if (!seat || !manager) goto fail;
    vk = api.marshal_flags(manager, 0, &vk_iface, 1, 0, seat, NULL);
    api.destroy_proxy(manager);
    manager = NULL;
    api.destroy_proxy(seat);
    seat = NULL;
    if (!vk) goto fail;
    char keymap[384];
    int n;
    if (keysym_lo && key && !key_mod && key < 248u) {
        if (keysym_hi && keysym_hi != keysym_lo) {
            n = snprintf(keymap, sizeof(keymap),
                "xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" <REPK> = %u; }; "
                "xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; "
                "xkb_symbols { include \"pc+us+inet(evdev)\" replace key <REPK> { [ 0x%x, 0x%x ] }; }; };\n",
                key + 8u, keysym_lo, keysym_hi);
        } else {
            n = snprintf(keymap, sizeof(keymap),
                "xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" <REPK> = %u; }; "
                "xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; "
                "xkb_symbols { include \"pc+us+inet(evdev)\" replace key <REPK> { [ 0x%x ] }; }; };\n",
                key + 8u, keysym_lo);
        }
    } else {
        n = snprintf(keymap, sizeof(keymap),
            "xkb_keymap { xkb_keycodes { include \"evdev+aliases(qwerty)\" }; "
            "xkb_types { include \"complete\" }; xkb_compat { include \"complete\" }; "
            "xkb_symbols { include \"pc+us+inet(evdev)\" }; };\n");
    }
    if (n <= 0 || (size_t)n >= sizeof(keymap)) goto fail;
    int fd = memfd_create("uuremote-replay", MFD_CLOEXEC);
    if (fd < 0) goto fail;
    size_t length = (size_t)n;
    int written = write(fd, keymap, length) == (ssize_t)length;
    if (written) { lseek(fd, 0, SEEK_SET); api.marshal_flags(vk, 0, NULL, 1, 0, 1u, fd, (uint32_t)length); }
    close(fd);
    if (!written || api.roundtrip(display) < 0) goto fail;
    *out_display = display;
    *out_vk = vk;
    return 1;
fail:
    if (vk) api.marshal_flags(vk, 3, NULL, 1, 1u /* WL_MARSHAL_FLAG_DESTROY */);
    if (manager) api.destroy_proxy(manager);
    if (seat) api.destroy_proxy(seat);
    if (registry) api.destroy_proxy((struct wl_proxy *)registry);
    api.disconnect_display(display);
    return 0;
}

static void send_chord_down(struct wl_proxy *vk, uint32_t mods, uint32_t key, uint32_t key_mod,
                            const unsigned *mod_keys, unsigned mod_count) {
    api.marshal_flags(vk, 2, NULL, 1, 0, mods, 0u, 0u, 0u);
    for (unsigned i = 0; i < mod_count; i++)
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), mod_keys[i], 1u);
    if (key) {
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), key, 1u);
        if (key_mod) api.marshal_flags(vk, 2, NULL, 1, 0, mods | key_mod, 0u, 0u, 0u);
    }
}

static void send_chord_up(struct wl_proxy *vk, uint32_t mods, uint32_t key, uint32_t key_mod,
                          const unsigned *mod_keys, unsigned mod_count) {
    if (key) {
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), key, 0u);
        if (key_mod && mods) api.marshal_flags(vk, 2, NULL, 1, 0, mods, 0u, 0u, 0u);
    }
    for (unsigned i = mod_count; i > 0; i--)
        api.marshal_flags(vk, 1, NULL, 1, 0, now_ms(), mod_keys[i - 1], 0u);
    api.marshal_flags(vk, 2, NULL, 1, 0, 0u, 0u, 0u, 0u);
}

/* mods is the XKB modifier mask: Shift=1, Ctrl=4, Alt=8, Super=64. key is a Linux evdev keycode.
   When keysym_lo is non-zero, override key+8 in the virtual keymap so active non-US layouts replay
   the exact logical symbol (including characters absent from US QWERTY). */
int uu_viewer_keyboard_replay(uint32_t mods, uint32_t key, uint32_t avoid_left, uint32_t keysym_lo, uint32_t keysym_hi) {
    if (!key && !mods) return 0;
    uint32_t key_mod = modifier_mask_for_evdev(key);
    struct wl_display *display = NULL;
    struct wl_proxy *vk = NULL;
    if (!open_virtual_keyboard(key, key_mod, keysym_lo, keysym_hi, &display, &vk)) return 0;
    unsigned mod_keys[4];
    unsigned mod_count = collect_mod_keys(mods, key, avoid_left, mod_keys);
    send_chord_down(vk, mods, key, key_mod, mod_keys, mod_count);
    api.flush(display);
    usleep(20000);
    send_chord_up(vk, mods, key, key_mod, mod_keys, mod_count);
    api.marshal_flags(vk, 3, NULL, 1, 1u /* WL_MARSHAL_FLAG_DESTROY */);
    api.flush(display);
    int ok = api.roundtrip(display) >= 0;
    api.disconnect_display(display);
    return ok;
}

struct held_vk {
    struct wl_display *display;
    struct wl_proxy *vk;
    uint32_t mods;
    uint32_t key;
    uint32_t key_mod;
    unsigned mod_keys[4];
    unsigned mod_count;
};
#define MAX_HELD_VK 4
static struct held_vk held_slots[MAX_HELD_VK];
static pthread_mutex_t held_lock = PTHREAD_MUTEX_INITIALIZER;

static int release_held_slot(struct held_vk *s) {
    if (!s->display) return 0;
    int ok = 0;
    if (s->vk) {
        send_chord_up(s->vk, s->mods, s->key, s->key_mod, s->mod_keys, s->mod_count);
        api.marshal_flags(s->vk, 3, NULL, 1, 1u /* WL_MARSHAL_FLAG_DESTROY */);
        api.flush(s->display);
        ok = api.roundtrip(s->display) >= 0;
    }
    api.disconnect_display(s->display);
    memset(s, 0, sizeof(*s));
    return ok;
}

int uu_viewer_keyboard_hold(uint32_t mods, uint32_t key, uint32_t avoid_left, uint32_t keysym_lo, uint32_t keysym_hi) {
    if (!key && !mods) return 0;
    struct held_vk stale = {0};
    pthread_mutex_lock(&held_lock);
    for (unsigned i = 0; i < MAX_HELD_VK; i++) {
        if (held_slots[i].display && held_slots[i].key == key) {
            stale = held_slots[i];
            memset(&held_slots[i], 0, sizeof(held_slots[i]));
            break;
        }
    }
    pthread_mutex_unlock(&held_lock);
    if (stale.display) (void)release_held_slot(&stale);

    uint32_t key_mod = modifier_mask_for_evdev(key);
    struct wl_display *display = NULL;
    struct wl_proxy *vk = NULL;
    if (!open_virtual_keyboard(key, key_mod, keysym_lo, keysym_hi, &display, &vk)) return 0;
    unsigned mod_keys[4];
    unsigned mod_count = collect_mod_keys(mods, key, avoid_left, mod_keys);
    send_chord_down(vk, mods, key, key_mod, mod_keys, mod_count);
    api.flush(display);
    if (api.roundtrip(display) < 0) {
        api.marshal_flags(vk, 3, NULL, 1, 1u /* WL_MARSHAL_FLAG_DESTROY */);
        api.disconnect_display(display);
        return 0;
    }
    struct held_vk evicted = {0};
    pthread_mutex_lock(&held_lock);
    unsigned slot = MAX_HELD_VK;
    for (unsigned i = 0; i < MAX_HELD_VK; i++) {
        if (!held_slots[i].display) { slot = i; break; }
    }
    if (slot == MAX_HELD_VK) {
        evicted = held_slots[0];
        slot = 0;
    }
    held_slots[slot].display = display;
    held_slots[slot].vk = vk;
    held_slots[slot].mods = mods;
    held_slots[slot].key = key;
    held_slots[slot].key_mod = key_mod;
    memcpy(held_slots[slot].mod_keys, mod_keys, sizeof(mod_keys));
    held_slots[slot].mod_count = mod_count;
    pthread_mutex_unlock(&held_lock);
    if (evicted.display) (void)release_held_slot(&evicted);
    return 1;
}

int uu_viewer_keyboard_release(uint32_t key) {
    if (!key) return 0;
    struct held_vk target = {0};
    pthread_mutex_lock(&held_lock);
    for (unsigned i = 0; i < MAX_HELD_VK; i++) {
        if (held_slots[i].display && held_slots[i].key == key) {
            target = held_slots[i];
            memset(&held_slots[i], 0, sizeof(held_slots[i]));
            break;
        }
    }
    pthread_mutex_unlock(&held_lock);
    return release_held_slot(&target);
}

void uu_viewer_keyboard_release_all(void) {
    struct held_vk targets[MAX_HELD_VK];
    pthread_mutex_lock(&held_lock);
    memcpy(targets, held_slots, sizeof(targets));
    memset(held_slots, 0, sizeof(held_slots));
    pthread_mutex_unlock(&held_lock);
    for (unsigned i = 0; i < MAX_HELD_VK; i++) {
        if (targets[i].display) (void)release_held_slot(&targets[i]);
    }
}
