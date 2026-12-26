// Offline fixtures only: no account, QR, cloud, or desktop capture is used.
#include <gtk/gtk.h>
#include <gdk/gdkx.h>
#include <cairo-xlib.h>
#include <string.h>
#include <stdlib.h>
int uu_i18n_english(void) { return g_strcmp0(g_getenv("UU_LANG"), "zh") != 0; }
int uu_i18n_overridden(void) { return g_getenv("UU_LANG") != NULL; }
int uu_i18n_save(int english) { (void)english; return 1; }
#if defined(UI_HOST)
#include "../c_engine/assist_window.c"
#elif defined(UI_VIEWER)
#include "../c_engine/viewer_window.c"
#else
#include <unistd.h>
static int fixture_hostname(char *name, size_t len) { g_strlcpy(name, "Local workstation", len); return 0; }
#define gethostname fixture_hostname
#include "../c_engine/viewer_tools.c"
#endif

static GtkWidget *appearance_combo(GtkWidget *w) {
    if (GTK_IS_COMBO_BOX(w) && !g_strcmp0(atk_object_get_name(gtk_widget_get_accessible(w)), L("外观", "Appearance"))) return w;
    if (!GTK_IS_CONTAINER(w)) return NULL;
    GList *children = gtk_container_get_children(GTK_CONTAINER(w));
    GtkWidget *found = NULL;
    for (GList *c = children; c && !found; c = c->next) found = appearance_combo(c->data);
    g_list_free(children);
    return found;
}

#if !defined(UI_VIEWER)
static GtkWidget *settings_button(GtkWidget *w) {
    if (GTK_IS_BUTTON(w) && !g_strcmp0(atk_object_get_name(gtk_widget_get_accessible(w)), L("设置", "Settings"))) return w;
    if (!GTK_IS_CONTAINER(w)) return NULL;
    GList *children = gtk_container_get_children(GTK_CONTAINER(w));
    GtkWidget *found = NULL;
    for (GList *c = children; c && !found; c = c->next) found = settings_button(c->data);
    g_list_free(children);
    return found;
}

#endif

static gboolean snapshot(GtkWidget *w, const char *path) {
    static int attempts;
    int width = gtk_widget_get_allocated_width(w), height = gtk_widget_get_allocated_height(w);
    GdkWindow *native = gtk_widget_get_window(w);
    int x, y;
    gdk_window_get_origin(native, &x, &y);
    g_assert_cmpint(x + width, <=, gdk_screen_width());
    g_assert_cmpint(y + height, <=, gdk_screen_height());
    gdk_window_process_updates(native, TRUE);
    gdk_display_sync(gtk_widget_get_display(w));
    // GTK 3.24.33's get_from_window marks its cached surface dirty without flushing;
    // Cairo 1.16 can abort on attached MIME data. Read through a fresh X11 surface.
    cairo_surface_t *surface = cairo_xlib_surface_create(GDK_WINDOW_XDISPLAY(native),
        GDK_WINDOW_XID(native), GDK_VISUAL_XVISUAL(gdk_window_get_visual(native)), width, height);
    g_assert_cmpint(cairo_surface_status(surface), ==, CAIRO_STATUS_SUCCESS);
    GdkPixbuf *shot = gdk_pixbuf_get_from_surface(surface, 0, 0, width, height);
    cairo_surface_destroy(surface);
    g_assert_nonnull(shot);
    const guchar *pixels = gdk_pixbuf_read_pixels(shot);
    int low = 255, high = 0;
    for (int row = 0; row < height; row++) {
        for (int col = 0; col < width; col++) {
            int v = pixels[row * gdk_pixbuf_get_rowstride(shot) + col * gdk_pixbuf_get_n_channels(shot)];
            low = MIN(low, v); high = MAX(high, v);
        }
    }
    if (high - low <= 80) {
        // A loaded CI runner may not have painted yet; retry through the main loop, with a bound.
        g_object_unref(shot);
        g_assert_cmpint(++attempts, <, 10);
        return FALSE;
    }
    attempts = 0;
    g_assert_true(gdk_pixbuf_save(shot, path, "png", NULL, NULL));
    g_object_unref(shot);
    return TRUE;
}

static const char *output;
static int original_mode, expected_mode, stage;
#if defined(UI_VIEWER)
static void verify_badge(void) {
    for (int i = 0; i < 2; i++) {
        show_device(i); // Fixture 0 is online, fixture 1 is offline.
        GtkStyleContext *ctx = gtk_widget_get_style_context(badge);
        GdkRGBA actual, expected;
        g_assert_cmpint(gtk_style_context_has_class(ctx, "off"), ==, i == 1);
        g_assert_true(gtk_style_context_lookup_color(ctx, i ? "uu_muted" : "uu_success", &expected));
        gtk_style_context_get_color(ctx, GTK_STATE_FLAG_NORMAL, &actual);
        g_assert_cmpfloat_with_epsilon(actual.red, expected.red, 0.005);
        g_assert_cmpfloat_with_epsilon(actual.green, expected.green, 0.005);
        g_assert_cmpfloat_with_epsilon(actual.blue, expected.blue, 0.005);
    }
}
static void find_visible_close_button(GtkWidget *widget, gpointer data) {
    gboolean *found = data;
    if (GTK_IS_BUTTON(widget) && gtk_widget_get_mapped(widget)
            && gtk_style_context_has_class(gtk_widget_get_style_context(widget), "close"))
        *found = TRUE;
    else if (!*found && GTK_IS_CONTAINER(widget))
        gtk_container_forall(GTK_CONTAINER(widget), find_visible_close_button, found);
}
static GtkWidget *verify_titlebar(GtkWidget *w) {
    GtkWidget *bar = gtk_window_get_titlebar(GTK_WINDOW(w));
    g_assert_true(GTK_IS_HEADER_BAR(bar));
    g_assert_true(gtk_widget_get_mapped(bar));
    gboolean close_button_mapped = FALSE;
    gtk_container_forall(GTK_CONTAINER(bar), find_visible_close_button, &close_button_mapped);
    g_assert_true(close_button_mapped);
    return bar;
}
static void verify_settings_tab(void) {
    GtkWidget *root = gtk_bin_get_child(GTK_BIN(settings_window));
    GList *children = gtk_container_get_children(GTK_CONTAINER(root));
    GtkWidget *switcher = children->data;
    g_list_free(children);
    g_assert_true(GTK_IS_STACK_SWITCHER(switcher));
    g_assert_false(gtk_window_get_focus_visible(GTK_WINDOW(settings_window)));
    children = gtk_container_get_children(GTK_CONTAINER(switcher));
    GtkWidget *tab = children->data;
    g_list_free(children);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(tab)));
    g_assert_true(gtk_widget_get_can_focus(tab));
    GtkStyleContext *style = gtk_widget_get_style_context(tab);
    GdkRGBA border, expected;
    gtk_style_context_get_border_color(style, gtk_style_context_get_state(style), &border);
    g_assert_true(gtk_style_context_lookup_color(style, "uu_border", &expected));
    g_assert_cmpfloat_with_epsilon(border.red, expected.red, 0.005);
    g_assert_cmpfloat_with_epsilon(border.green, expected.green, 0.005);
    g_assert_cmpfloat_with_epsilon(border.blue, expected.blue, 0.005);
}
static GtkWidget *named_control(GtkWidget *w, GType type, const char *name) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) && !g_strcmp0(atk_object_get_name(gtk_widget_get_accessible(w)), name)) return w;
    if (!GTK_IS_CONTAINER(w)) return NULL;
    GList *children = gtk_container_get_children(GTK_CONTAINER(w));
    GtkWidget *found = NULL;
    for (GList *c = children; c && !found; c = c->next) found = named_control(c->data, type, name);
    g_list_free(children);
    return found;
}

static void verify_supported_security_controls(void) {
    GtkWidget *security = gtk_stack_get_child_by_name(GTK_STACK(settings_tabs), "security");
    GtkWidget *open = named_control(security, GTK_TYPE_BUTTON, L("打开主机窗口", "Open host window"));
    g_assert_nonnull(open);
    g_assert_null(named_control(security, GTK_TYPE_LABEL, L("客户端锁定", "Lock client")));
    g_assert_false(gtk_widget_get_sensitive(open));

    uu_viewer_ui_set_local_host(1);
    local_host_idle(NULL);
    g_assert_true(gtk_widget_get_sensitive(open));
    char command[200];
    gtk_button_clicked(GTK_BUTTON(open));
    g_assert_true(uu_viewer_ui_take_command(command, sizeof command));
    g_assert_cmpstr(command, ==, "host-open");
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    uu_viewer_ui_set_local_host(3);
    local_host_idle(NULL);
    g_assert_false(gtk_widget_get_sensitive(open));
    g_assert_false(gtk_widget_get_sensitive(host_switch));
    gtk_button_clicked(GTK_BUTTON(open));
    gtk_switch_set_active(GTK_SWITCH(host_switch), FALSE);
    g_assert_true(gtk_switch_get_active(GTK_SWITCH(host_switch)));
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));
}

static GtkWidget *button_with_label(GtkWidget *w, const char *label_text) {
    if (GTK_IS_BUTTON(w) && !g_strcmp0(gtk_button_get_label(GTK_BUTTON(w)), label_text)) return w;
    if (!GTK_IS_CONTAINER(w)) return NULL;
    GList *children = gtk_container_get_children(GTK_CONTAINER(w));
    GtkWidget *found = NULL;
    for (GList *c = children; c && !found; c = c->next) found = button_with_label(c->data, label_text);
    g_list_free(children);
    return found;
}

static void verify_shortcut_recorder_tab_switch(GtkWidget *keys) {
    const char *rec_idle = L("● 按键录入", "● Record key");
    char scmd[200];
    while (uu_shortcuts_ui_take_command(scmd, sizeof scmd)) {}

    gtk_stack_set_visible_child_name(GTK_STACK(settings_tabs), "keys");
    GtkWidget *rec_btn = button_with_label(keys, rec_idle);
    g_assert_nonnull(rec_btn);
    GtkStyleContext *rec_ctx = gtk_widget_get_style_context(rec_btn);
    g_assert_false(gtk_style_context_has_class(rec_ctx, "recording"));

    // Recording on the Keyboard tab captures the pressed shortcut and resets button state.
    gtk_button_clicked(GTK_BUTTON(rec_btn));
    g_assert_true(gtk_style_context_has_class(rec_ctx, "recording"));
    GdkEventKey key_ev;
    memset(&key_ev, 0, sizeof key_ev);
    key_ev.type = GDK_KEY_PRESS;
    key_ev.window = gtk_widget_get_window(settings_window);
    key_ev.keyval = GDK_KEY_Up;
    key_ev.hardware_keycode = 111; // Linux evdev KEY_UP (103) + 8
    g_assert_true(settings_key(settings_window, &key_ev, NULL));
    g_assert_false(gtk_style_context_has_class(rec_ctx, "recording"));
    g_assert_true(uu_shortcuts_ui_take_command(scmd, sizeof scmd));
    g_assert_true(g_str_has_prefix(scmd, "record\tlocal\t111\t0\t"));
    g_assert_false(uu_shortcuts_ui_take_command(scmd, sizeof scmd));

    // Switching away from the Keyboard tab cancels active recording so keys on other pages
    // are neither swallowed nor written into the hidden shortcut list.
    gtk_button_clicked(GTK_BUTTON(rec_btn));
    g_assert_true(gtk_style_context_has_class(rec_ctx, "recording"));
    gtk_stack_set_visible_child_name(GTK_STACK(settings_tabs), "general");
    g_assert_false(gtk_style_context_has_class(rec_ctx, "recording"));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(rec_btn)), ==, rec_idle);
    g_assert_false(settings_key(settings_window, &key_ev, NULL));
    g_assert_false(uu_shortcuts_ui_take_command(scmd, sizeof scmd));
}

static void verify_proxy_control(void) {
    GtkWidget *network = gtk_stack_get_child_by_name(GTK_STACK(settings_tabs), "network");
    GtkWidget *proxy = named_control(network, GTK_TYPE_COMBO_BOX, L("代理设置", "Proxy"));
    g_assert_nonnull(proxy);
    char command[200];

    uu_viewer_ui_set_proxy(0, 1, 0);
    proxy_idle(NULL);
    g_assert_true(gtk_widget_get_sensitive(proxy));
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(proxy)), ==, 0);
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    gtk_combo_box_set_active(GTK_COMBO_BOX(proxy), 1);
    g_assert_false(gtk_widget_get_sensitive(proxy));
    g_assert_true(uu_viewer_ui_take_command(command, sizeof command));
    g_assert_cmpstr(command, ==, "proxy\ton");
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    uu_viewer_ui_set_proxy(0, 1, 1);
    proxy_idle(NULL);
    g_assert_true(gtk_widget_get_sensitive(proxy));
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(proxy)), ==, 0);
    g_assert_nonnull(named_control(network, GTK_TYPE_LABEL, L("无法保存代理设置", "Could not save the proxy setting")));

    uu_viewer_ui_set_proxy(1, 0, 0);
    proxy_idle(NULL);
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(proxy)), ==, 1);
    g_assert_false(gtk_widget_get_sensitive(proxy));
    gtk_combo_box_set_active(GTK_COMBO_BOX(proxy), 0);
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(proxy)), ==, 1);
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));
}

static void verify_local_cards(void) {
    char command[200];

    show_page("all", L("全部设备", "All devices"));
    uu_viewer_ui_set_devices("");
    apply_devices(NULL);
    g_assert_true(gtk_widget_get_parent(all_nav) == device_list);
    g_assert_true(gtk_list_box_get_selected_row(GTK_LIST_BOX(device_list)) == GTK_LIST_BOX_ROW(all_nav));
    g_assert_true(gtk_widget_get_visible(all_local.box));
    g_assert_false(gtk_widget_is_ancestor(all_local.box, all_box));
    g_assert_false(gtk_widget_get_visible(all_local.info));
    g_assert_null(gtk_container_get_children(GTK_CONTAINER(all_box)));

    uu_viewer_ui_set_devices("local\tLocal workstation\t1\t1\t1\n"
        "remote\tRemote workstation\t1\t1\t0\n");
    apply_devices(NULL);
    GList *cards = gtk_container_get_children(GTK_CONTAINER(all_box));
    g_assert_cmpuint(g_list_length(cards), ==, 2); // Group heading and one remote device.
    g_list_free(cards);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(all_local.alias)), ==, "Local workstation");
    g_assert_true(gtk_widget_get_visible(all_local.info));

    uu_viewer_ui_set_local_host(1);
    local_host_idle(NULL);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(all_local.action)), ==,
        L("打开主机窗口", "Open host window"));
    while (uu_viewer_ui_take_command(command, sizeof command))
        g_assert_cmpstr(command, ==, "host-status");
    gtk_button_clicked(GTK_BUTTON(all_local.action));
    g_assert_true(uu_viewer_ui_take_command(command, sizeof command));
    g_assert_cmpstr(command, ==, "host-open");
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    logged_in = 0;
    show_page("assist", L("远程协助", "Remote assistance"));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "assist");
    g_assert_true(uu_viewer_ui_take_command(command, sizeof command));
    g_assert_cmpstr(command, ==, "host-status");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(assist_local.action)), ==,
        L("打开主机窗口", "Open host window"));
    g_assert_true(gtk_widget_get_visible(assist_local.help));

    uu_viewer_ui_set_local_host(0);
    local_host_idle(NULL);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(assist_local.action)), ==,
        L("前往设置", "Open settings"));
    g_assert_false(gtk_widget_get_visible(assist_local.help));
    gtk_widget_hide(settings_window);
    gtk_button_clicked(GTK_BUTTON(assist_local.action));
    g_assert_true(gtk_widget_get_visible(settings_window));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(settings_tabs)), ==, "security");
    verify_titlebar(settings_window);
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    uu_viewer_ui_set_local_host(2);
    local_host_idle(NULL);
    g_assert_false(gtk_widget_get_visible(assist_local.action));

    uu_viewer_ui_set_local_host(3);
    local_host_idle(NULL);
    g_assert_false(gtk_widget_get_visible(assist_local.action));
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));

    uu_viewer_ui_set_host(1);
    host_idle(NULL);
    g_assert_true(gtk_switch_get_active(GTK_SWITCH(host_switch)));
    g_assert_false(uu_viewer_ui_take_command(command, sizeof command));
    verify_supported_security_controls();
    verify_proxy_control();
    GtkWidget *keys = gtk_stack_get_child_by_name(GTK_STACK(settings_tabs), "keys");
    g_assert_nonnull(keys);
    char scmd[200];
    while (uu_shortcuts_ui_take_command(scmd, sizeof scmd)) {}
    uu_shortcuts_request_refresh();
    g_assert_true(uu_shortcuts_ui_take_command(scmd, sizeof scmd));
    g_assert_cmpstr(scmd, ==, "refresh");
    verify_shortcut_recorder_tab_switch(keys);
    GtkWidget *general = gtk_stack_get_child_by_name(GTK_STACK(settings_tabs), "general");
    GtkWidget *language = named_control(general, GTK_TYPE_COMBO_BOX, L("语言", "Language"));
    g_assert_nonnull(language);
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(language)), ==, uu_i18n_english());
    g_assert_false(gtk_widget_get_sensitive(language));
}

static GtkWidget *assist_id_entry(GtkWidget *w) {
    if (GTK_IS_ENTRY(w) && g_object_get_data(G_OBJECT(w), "assist-code")) return w;
    if (!GTK_IS_CONTAINER(w)) return NULL;
    GList *children = gtk_container_get_children(GTK_CONTAINER(w));
    GtkWidget *found = NULL;
    for (GList *c = children; c && !found; c = c->next) found = assist_id_entry(c->data);
    g_list_free(children);
    return found;
}

static void verify_compact_assist(void) {
    GtkWidget *page = gtk_stack_get_visible_child(GTK_STACK(stack));
    GtkWidget *entry = assist_id_entry(page);
    g_assert_nonnull(entry);
    GtkWidget *code = g_object_get_data(G_OBJECT(entry), "assist-code");
    int width;
    gtk_window_get_size(GTK_WINDOW(window), &width, NULL);
    g_assert_cmpint(width, <=, 800);
    g_assert_true(gtk_widget_get_mapped(assist_local.action));
    g_assert_cmpint(gtk_widget_get_allocated_height(assist_local.action), >=, 44);
    g_assert_true(gtk_widget_get_mapped(entry));
    g_assert_true(gtk_widget_get_mapped(code));
    g_assert_cmpint(gtk_widget_get_allocated_height(entry), >=, 44);
    g_assert_cmpint(gtk_widget_get_allocated_width(entry), ==, gtk_widget_get_allocated_width(code));
    g_signal_emit_by_name(entry, "activate");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(window)) == code);
    g_assert_false(gtk_entry_get_visibility(GTK_ENTRY(code)));
}

#endif
static gboolean verify(gpointer unused) {
    (void)unused;
    if (!stage) {
        g_assert_null(appearance_combo(window)); // Appearance belongs in Settings.
        if (!snapshot(window, output)) return G_SOURCE_CONTINUE;
#if defined(UI_VIEWER)
        GtkWidget *bar = verify_titlebar(window);
        GtkWidget *caption = gtk_header_bar_get_custom_title(GTK_HEADER_BAR(bar));
        g_assert_true(GTK_IS_LABEL(caption));
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(caption)), ==, "");
        g_assert_cmpstr(gtk_window_get_title(GTK_WINDOW(window)), ==,
            L("UU 远程 Linux 控制端（非官方）", "UU Remote Linux viewer (unofficial)"));
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(title_label)), ==, L("全部设备", "All devices"));
        open_settings_at("security");
        g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(settings_tabs)), ==, "security");
        verify_titlebar(settings_window);
        gtk_stack_set_visible_child_name(GTK_STACK(settings_tabs), "general");
#else
        GtkWidget *button = settings_button(window);
        g_assert_nonnull(button);
        gtk_button_clicked(GTK_BUTTON(button));
#endif
        stage++;
        return G_SOURCE_CONTINUE;
    }
#if defined(UI_VIEWER)
    if (stage == 3) {
        char *path = g_strconcat(output, ".device.png", NULL);
        gboolean painted = snapshot(window, path);
        g_free(path);
        if (!painted) return G_SOURCE_CONTINUE;
        g_assert_false(gtk_widget_get_visible(preview_bg));
        load_thumb(output); // The synthetic device-list screenshot is a valid cached image.
        g_assert_true(gtk_widget_get_visible(preview_bg));
        load_thumb("");
        g_assert_false(gtk_widget_get_visible(preview_bg));
        logged_in = 0;
        show_page("assist", L("远程协助", "Remote assistance"));
        uu_viewer_ui_set_devices("");
        apply_devices(NULL);
        apply_login(NULL);
        GtkListBox *assist_nav = GTK_LIST_BOX(assist_list);
        gtk_list_box_select_row(assist_nav, gtk_list_box_get_row_at_index(assist_nav, 0));
        stage++;
        return G_SOURCE_CONTINUE;
    }
    if (stage == 4) {
        char *path = g_strconcat(output, ".assist.png", NULL);
        gboolean painted = snapshot(window, path);
        g_free(path);
        if (!painted) return G_SOURCE_CONTINUE;
        gtk_window_resize(GTK_WINDOW(window), 800, 560);
        stage++;
        return G_SOURCE_CONTINUE;
    }
    if (stage == 5) {
        verify_compact_assist();
        char *path = g_strconcat(output, ".compact.png", NULL);
        gboolean painted = snapshot(window, path);
        g_free(path);
        if (!painted) return G_SOURCE_CONTINUE;
        gtk_main_quit();
        return G_SOURCE_REMOVE;
    }
#endif
    GList *windows = gtk_window_list_toplevels();
    GtkWidget *combo = NULL, *settings = NULL;
    for (GList *w = windows; w && !combo; w = w->next) {
        combo = appearance_combo(w->data);
        if (combo) settings = w->data;
    }
    g_list_free(windows);
    g_assert_nonnull(combo);
    g_assert_cmpint(gtk_combo_box_get_active(GTK_COMBO_BOX(combo)), ==, expected_mode);
    if (stage == 1) {
#if defined(UI_VIEWER)
        verify_settings_tab();
#endif
        char *path = g_strconcat(output, ".settings.png", NULL);
        gboolean painted = snapshot(settings, path); g_free(path);
        if (!painted) return G_SOURCE_CONTINUE;
#if defined(UI_VIEWER)
        verify_badge();
#endif
        expected_mode = original_mode == 2 ? 1 : 2;
        gtk_combo_box_set_active(GTK_COMBO_BOX(combo), expected_mode);
        stage++;
        return G_SOURCE_CONTINUE;
    }
    gboolean dark = FALSE;
    g_object_get(gtk_settings_get_default(), "gtk-application-prefer-dark-theme", &dark, NULL);
    g_assert_cmpint(dark, ==, expected_mode == 2);
#if defined(UI_VIEWER)
    verify_badge();
    verify_local_cards();
#endif
    char *path = g_build_filename(g_get_user_config_dir(), "uuremote", "theme", NULL), *saved = NULL;
    g_assert_true(g_file_get_contents(path, &saved, NULL, NULL));
    g_assert_cmpstr(saved, ==, expected_mode == 2 ? "dark" : "light");
    g_free(path); g_free(saved);
    // System must release the application override and restore the test desktop's light default.
    gtk_combo_box_set_active(GTK_COMBO_BOX(combo), 0);
    g_object_get(gtk_settings_get_default(), "gtk-application-prefer-dark-theme", &dark, NULL);
    g_assert_false(dark);
#if defined(UI_VIEWER)
    gtk_combo_box_set_active(GTK_COMBO_BOX(combo), original_mode);
    gtk_widget_hide(settings_window);
    uu_viewer_ui_set_devices("remote\tRemote workstation\t1\t1\t0\n");
    apply_devices(NULL);
    logged_in = 1;
    apply_login(NULL);
    show_device(0);
    uu_viewer_ui_set_local_host(LOCAL_HOST_RUNNING);
    local_host_idle(NULL);
    stage++;
    return G_SOURCE_CONTINUE;
#else
    gtk_main_quit();
    return G_SOURCE_REMOVE;
#endif
}

int main(int argc, char **argv) {
    g_assert_cmpint(argc, >=, 3);
    output = argv[1]; expected_mode = original_mode = atoi(argv[2]);
    gtk_init(NULL, NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    g_timeout_add(400, verify, NULL);
#if defined(UI_HOST)
    show_account = 1;
    build_window();
    gtk_main();
#elif defined(UI_VIEWER)
    uu_viewer_ui_set_devices("demo-workstation\tWorkstation\t1\t1\t0\n"
        "demo-laptop\tLaptop\t4\t0\t0\n"
        "local\tLocal workstation\t1\t1\t1\n");
    uu_viewer_ui_set_local_host(1);
    logged_in = 1;
    g_idle_add(apply_devices, NULL);
    g_idle_add(apply_login, NULL);
    run(NULL);
#else
    g_strlcpy(remote_name, "Workstation", sizeof remote_name);
    if (argc > 3 && !strcmp(argv[3], "terminal")) build_terminal();
    else if (argc > 3 && !strcmp(argv[3], "portmap")) build_portmap();
    else build_files();
    gtk_widget_show_all(window);
    gtk_main();
#endif
    return 0;
}
