// GTK3 launcher window for the experimental native viewer (`uuremote-viewer ui`). Layout follows the
// official client's screens (see analysis notes: sidebar, device page, all devices, assistance,
// favorites, settings, QR sign-in, sign-out confirmation) without any NetEase assets. GTK runs on
// its own thread; Rust pushes state through g_idle_add and polls user commands. Account data is
// shown only in this local window and never logged.
#include <gtk/gtk.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <sys/stat.h>
#include "i18n.h"
#include "ui_theme.h"
#include "viewer_shortcuts.h"

static const char *CSS =
    ".sidebar { background-color: @theme_bg_color; border-right: 1px solid @uu_border; }\n"
    ".sidebar list, .sidebar row { background-color: transparent; }\n"
    ".sidebar row { border-radius: 8px; margin: 3px 12px; padding: 11px 12px; min-height: 22px; }\n"
    ".sidebar row:hover { background-color: @uu_tint; }\n"
    ".sidebar row:selected { background-color: @uu_tint; color: @uu_fg; font-weight: 600; }\n"
    ".devname { font-size: 15px; color: @uu_fg; }\n"
    ".offline { color: @uu_muted; }\n"
    ".dot { font-size: 10px; }\n"
    ".dot.off { color: transparent; }\n"
    ".icon { background-color: @uu_accent; color: @uu_accent_fg; border-radius: 6px; font-size: 11px; font-weight: 700; padding: 3px 6px; }\n"
    ".icon.off { background-color: @uu_border; color: @uu_muted; }\n"
    ".header { border-bottom: 1px solid @uu_border; padding: 12px 24px; }\n"
    ".header .title { font-size: 24px; }\n"
    ".badge { background-color: @uu_tint; color: @uu_success; border-radius: 8px; padding: 4px 10px; font-size: 13px; }\n"
    ".badge.off { background-color: @theme_bg_color; color: @uu_muted; }\n"
    ".hbtn { font-size: 17px; padding: 6px 10px; }\n"
    ".launcher button.hbtn { min-width: 38px; min-height: 38px; padding: 0; }\n"
    ".launcher .action, .launcher .assist-form entry { font-size: 16px; min-height: 44px; padding: 0 16px; }\n"
    ".launcher .action { min-width: 112px; }\n"
    ".launcher .device-icon { background-color: @uu_tint; border-radius: 12px; color: @uu_fg; padding: 12px; }\n"
    ".launcher .local-card, .launcher .assist-form { padding: 20px 22px; }\n"
    ".launcher .local-card .h2 { font-size: 20px; }\n"
    ".launcher .local-card .online { color: @uu_success; }\n"
    ".preview { background-image: none; background-color: @uu_tint; border-radius: 12px; }\n"
    ".launcher .connection { padding: 14px; }\n"
    ".launcher button.tool { font-size: 15px; min-height: 48px; padding: 8px 4px; }\n"
    ".settings-tabs button:checked { background-color: @uu_tint; border-color: @uu_border; }\n"
    ".card, .banner { padding: 18px 20px; }\n";

typedef struct { char id[64]; char name[128]; int platform, online, current; char thumb[512]; } Device;
static Device devices[64];
static int device_count;
static char queue[16][200];
static int q_head, q_len;
static pthread_mutex_t q_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t d_lock = PTHREAD_MUTEX_INITIALIZER;
static atomic_int closed;
static pthread_t ui_thread;
static int ui_started, init_state;
static pthread_mutex_t init_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t init_cond = PTHREAD_COND_INITIALIZER;

static GtkWidget *assist_list, *all_nav;
static GtkWidget *window, *stack, *title_label, *badge, *more_button, *device_list, *my_section, *all_box,
    *qr_image, *status_label, *toast, *banner, *fav_stack, *settings_window, *settings_tabs;
static int logged_in, selected = -1, banner_closed;
static char qr_path[512], status_text[256], user_text[128];

static int push(const char *cmd) {
    pthread_mutex_lock(&q_lock);
    int accepted = q_len < 16;
    if (accepted) { snprintf(queue[(q_head + q_len) % 16], sizeof queue[0], "%s", cmd); q_len++; }
    pthread_mutex_unlock(&q_lock);
    return accepted;
}
static void add_class(GtkWidget *w, const char *cls) { gtk_style_context_add_class(gtk_widget_get_style_context(w), cls); }
static GtkWidget *label(const char *text, const char *cls) {
    GtkWidget *l = gtk_label_new(text);
    if (cls) add_class(l, cls);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_label_set_line_wrap(GTK_LABEL(l), TRUE);
    return l;
}
static GtkWidget *button(const char *text, const char *cls) { GtkWidget *b = gtk_button_new_with_label(text); if (cls) add_class(b, cls); return b; }
static GtkWidget *icon(const char *name, int size) {
    GtkWidget *image = gtk_image_new_from_icon_name(name, GTK_ICON_SIZE_BUTTON);
    gtk_image_set_pixel_size(GTK_IMAGE(image), size); return image;
}
static GtkWidget *icon_button(const char *text, const char *name, const char *cls) {
    GtkWidget *b = button(text, cls); gtk_button_set_image(GTK_BUTTON(b), icon(name, 17));
    gtk_button_set_always_show_image(GTK_BUTTON(b), TRUE); return b;
}
static GtkWidget *hbox(int spacing) { return gtk_box_new(GTK_ORIENTATION_HORIZONTAL, spacing); }
static GtkWidget *vbox(int spacing) { return gtk_box_new(GTK_ORIENTATION_VERTICAL, spacing); }
static GtkWidget *page_box(int spacing) {
    GtkWidget *page = vbox(spacing);
    gtk_container_set_border_width(GTK_CONTAINER(page), 24);
    return page;
}
static GtkWidget *page_scroll(GtkWidget *page) {
    GtkWidget *scroll = gtk_scrolled_window_new(NULL, NULL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    // Do not propagate the page's full height as the window's minimum height: in a small
    // tiling tile the compositor would otherwise squeeze the window and click/hover targets
    // would drift vertically away from what is drawn.
    gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(scroll), 0);
    gtk_container_add(GTK_CONTAINER(scroll), page);
    return scroll;
}
static GtkWidget *platform_icon(int platform, int online) {
    GtkWidget *i = gtk_label_new(platform == 4 ? "Mac" : platform == 1 ? "Win" : "PC");
    add_class(i, "icon"); if (!online) add_class(i, "off");
    return i;
}
static gboolean hide_toast(gpointer d) { (void)d; gtk_widget_hide(toast); return G_SOURCE_REMOVE; }
static void show_toast(const char *text) { gtk_label_set_text(GTK_LABEL(toast), text); gtk_widget_show(toast); g_timeout_add(3500, hide_toast, NULL); }
static void unsupported(GtkButton *b, gpointer what) { (void)b; char t[128]; snprintf(t, sizeof t, L("%s：暂未支持", "%s: not supported yet"), (const char *)what); show_toast(t); }

static void connect_kind(const char *kind) {
    if (selected < 0) return;
    char cmd[200];
    pthread_mutex_lock(&d_lock);
    snprintf(cmd, sizeof cmd, "connect\t%s\t%s", devices[selected].id, kind);
    pthread_mutex_unlock(&d_lock);
    push(cmd);
    if (!strcmp(kind, "desktop") || !strcmp(kind, "watch")) show_toast(L("正在连接…", "Connecting…"));
}
static void on_tool(GtkButton *b, gpointer kind);
static void more_item(GtkButton *b, gpointer kind) {
    GtkWidget *dialog = gtk_widget_get_toplevel(GTK_WIDGET(b));
    const char *k = kind;
    if (!strcmp(k, "reboot") || !strcmp(k, "shutdown")) {
        GtkWidget *d = gtk_message_dialog_new(GTK_WINDOW(dialog), GTK_DIALOG_MODAL, GTK_MESSAGE_WARNING, GTK_BUTTONS_NONE,
            !strcmp(k, "reboot") ? L("确定要重启被控电脑吗？", "Restart the remote computer?") : L("确定要关闭被控电脑吗？", "Shut down the remote computer?"));
        gtk_message_dialog_format_secondary_text(GTK_MESSAGE_DIALOG(d), L("远程会话会断开。", "The remote session will be disconnected."));
        gtk_dialog_add_buttons(GTK_DIALOG(d), L("取消", "Cancel"), GTK_RESPONSE_CANCEL, L("确认", "Confirm"), GTK_RESPONSE_OK, NULL);
        int ok = gtk_dialog_run(GTK_DIALOG(d)) == GTK_RESPONSE_OK; gtk_widget_destroy(d);
        if (ok) { connect_kind(k); show_toast(L("正在发送电源指令…", "Sending power command…")); }
        return;
    }
    if (!strcmp(k, "unbind")) {
        GtkWidget *d = gtk_message_dialog_new(GTK_WINDOW(dialog), GTK_DIALOG_MODAL, GTK_MESSAGE_WARNING, GTK_BUTTONS_NONE,
            L("确定要从账号中删除该设备吗？", "Remove this device from your account?"));
        gtk_message_dialog_format_secondary_text(GTK_MESSAGE_DIALOG(d), L("删除后需要在该设备上重新登录才能再次远控。", "After removal you must sign in on that device again before you can control it."));
        gtk_dialog_add_buttons(GTK_DIALOG(d), L("取消", "Cancel"), GTK_RESPONSE_CANCEL, L("删除", "Remove"), GTK_RESPONSE_OK, NULL);
        int ok = gtk_dialog_run(GTK_DIALOG(d)) == GTK_RESPONSE_OK; gtk_widget_destroy(d);
        if (ok) { gtk_widget_destroy(dialog); connect_kind(k); show_toast(L("正在删除设备…", "Removing device…")); }
        return;
    }
    gtk_widget_destroy(dialog);
    on_tool(NULL, kind);
}
static void open_more(void) {
    GtkWidget *dialog = gtk_dialog_new_with_buttons(L("更多工具", "More tools"), GTK_WINDOW(window), GTK_DIALOG_MODAL, NULL, NULL);
    gtk_window_set_default_size(GTK_WINDOW(dialog), 520, -1);
    GtkWidget *area = gtk_dialog_get_content_area(GTK_DIALOG(dialog)), *box = vbox(10);
    gtk_container_set_border_width(GTK_CONTAINER(box), 22);
    gtk_box_pack_start(GTK_BOX(box), label(L("更多工具", "More tools"), "h2"), FALSE, FALSE, 6);
    const char *names[] = {L("文件传输", "File transfer"), L("观看模式", "Watch mode"), L("终端", "Terminal"), L("端口映射", "Port mapping"), L("远程开机", "Wake on LAN"), L("重启", "Restart"), L("关机", "Shut down"), L("删除设备", "Remove device")};
    const char *icons[] = {"folder-symbolic", "media-playback-start-symbolic", "utilities-terminal-symbolic", "network-wired-symbolic", "computer-symbolic", "view-refresh-symbolic", "system-shutdown-symbolic", "user-trash-symbolic"};
    const char *kinds[] = {"file", "watch", "terminal", "portmap", "wol", "reboot", "shutdown", "unbind"};
    for (int i = 0; i < 8; i++) {
        GtkWidget *b = gtk_button_new(), *line = hbox(10); add_class(b, "cardbtn");
        gtk_box_pack_start(GTK_BOX(line), icon(icons[i], 20), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(line), label(names[i], "devname"), TRUE, TRUE, 0);
        gtk_box_pack_end(GTK_BOX(line), label("›", "hint"), FALSE, FALSE, 0);
        gtk_container_add(GTK_CONTAINER(b), line);
        if (i == 4) gtk_widget_set_sensitive(b, FALSE); // 远程开机 is greyed for devices without Wake-on-LAN
        else g_signal_connect(b, "clicked", G_CALLBACK(more_item), (gpointer)kinds[i]);
        gtk_box_pack_start(GTK_BOX(box), b, FALSE, FALSE, 0);
    }
    GtkWidget *foot = hbox(10), *order = button(L("调整顺序", "Reorder"), "secondary"), *close = button(L("关闭", "Close"), "secondary");
    g_signal_connect(order, "clicked", G_CALLBACK(unsupported), L("调整顺序", "Reorder"));
    g_signal_connect_swapped(close, "clicked", G_CALLBACK(gtk_widget_destroy), dialog);
    gtk_box_pack_start(GTK_BOX(foot), order, FALSE, FALSE, 0); gtk_box_pack_end(GTK_BOX(foot), close, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL), FALSE, FALSE, 8);
    gtk_box_pack_start(GTK_BOX(box), foot, FALSE, FALSE, 0);
    gtk_container_add(GTK_CONTAINER(area), box);
    gtk_widget_show_all(dialog);
}
static void on_tool(GtkButton *b, gpointer kind) {
    (void)b;
    if (!strcmp(kind, "more")) open_more();
    else if (!strcmp(kind, "wol") || !strcmp(kind, "reboot") || !strcmp(kind, "shutdown"))
        unsupported(NULL, (gpointer)(!strcmp(kind, "wol") ? L("远程开机", "Wake on LAN") : !strcmp(kind, "reboot") ? L("重启", "Restart") : L("关机", "Shut down")));
    else connect_kind(kind);
}
static void on_login(GtkButton *b, gpointer d) { (void)b; (void)d; push("login"); gtk_stack_set_visible_child_name(GTK_STACK(stack), "login"); gtk_label_set_text(GTK_LABEL(title_label), L("登录", "Sign in")); }

static void set_header(const char *title, int device_page) {
    gtk_label_set_text(GTK_LABEL(title_label), title);
    gtk_widget_set_visible(badge, device_page); gtk_widget_set_visible(more_button, device_page);
}
static void show_page(const char *name, const char *title) {
    int need_login = strcmp(name, "assist") && strcmp(name, "login");
    if (!logged_in && need_login) { set_header(L("全部设备", "All devices"), 0); gtk_stack_set_visible_child_name(GTK_STACK(stack), "welcome"); return; }
    set_header(title, 0);
    gtk_stack_set_visible_child_name(GTK_STACK(stack), name);
    if (!strcmp(name, "all")) {
        gtk_list_box_unselect_all(GTK_LIST_BOX(assist_list));
        gtk_list_box_select_row(GTK_LIST_BOX(device_list), GTK_LIST_BOX_ROW(all_nav));
        push("host-status");
    } else if (!strcmp(name, "assist")) {
        push("host-status");
    }
}
// ---- device preview: the last remote picture saved by the desktop window (src/viewer/thumbs.rs) ----
static GtkWidget *preview_bg;
static GdkPixbuf *thumb_pixbuf;
static char thumb_loaded[512];
static gint64 thumb_mtime;
static void load_thumb(const char *path) {
    struct stat st; gint64 mtime = path[0] && stat(path, &st) == 0 ? (gint64)st.st_mtime : 0;
    if (!strcmp(path, thumb_loaded) && mtime == thumb_mtime) return;
    if (thumb_pixbuf) { g_object_unref(thumb_pixbuf); thumb_pixbuf = NULL; }
    snprintf(thumb_loaded, sizeof thumb_loaded, "%s", path); thumb_mtime = mtime;
    if (mtime) thumb_pixbuf = gdk_pixbuf_new_from_file(path, NULL);
    if (preview_bg) {
        gtk_widget_set_visible(preview_bg, thumb_pixbuf != NULL);
        gtk_widget_queue_draw(preview_bg);
    }
}
static gboolean draw_preview(GtkWidget *w, cairo_t *cr, gpointer d) {
    (void)d; if (!thumb_pixbuf) return FALSE;
    double W = gtk_widget_get_allocated_width(w), H = gtk_widget_get_allocated_height(w), r = 12;
    double pw = gdk_pixbuf_get_width(thumb_pixbuf), ph = gdk_pixbuf_get_height(thumb_pixbuf);
    double scale = W / pw > H / ph ? W / pw : H / ph; // cover, centered
    cairo_save(cr);
    cairo_new_path(cr); cairo_arc(cr, r, r, r, G_PI, 1.5 * G_PI); cairo_arc(cr, W - r, r, r, 1.5 * G_PI, 2 * G_PI);
    cairo_arc(cr, W - r, H - r, r, 0, 0.5 * G_PI);
    cairo_arc(cr, r, H - r, r, 0.5 * G_PI, G_PI); cairo_close_path(cr); cairo_clip(cr);
    cairo_translate(cr, (W - pw * scale) / 2, (H - ph * scale) / 2); cairo_scale(cr, scale, scale);
    gdk_cairo_set_source_pixbuf(cr, thumb_pixbuf, 0, 0);
    cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_GOOD); cairo_paint(cr);
    cairo_restore(cr);
    return FALSE;
}
static void show_device(int index) {
    pthread_mutex_lock(&d_lock);
    if (index < 0 || index >= device_count) { pthread_mutex_unlock(&d_lock); return; }
    selected = index;
    char name[128]; snprintf(name, sizeof name, "%s", devices[index].name);
    int online = devices[index].online;
    char thumb[512]; snprintf(thumb, sizeof thumb, "%s", devices[index].thumb);
    pthread_mutex_unlock(&d_lock);
    load_thumb(thumb);
    set_header(name, 1);
    gtk_label_set_text(GTK_LABEL(badge), online ? L("● 在线", "● Online") : L("离线", "Offline"));
    GtkStyleContext *ctx = gtk_widget_get_style_context(badge);
    if (online) gtk_style_context_remove_class(ctx, "off"); else gtk_style_context_add_class(ctx, "off");
    gtk_stack_set_visible_child_name(GTK_STACK(stack), "device");
}
static void on_row(GtkListBox *box, GtkListBoxRow *row, gpointer d) {
    (void)d;
    if (!row) return;
    // The two sidebar lists act as one selection.
    gtk_list_box_unselect_all(GTK_LIST_BOX(box == GTK_LIST_BOX(device_list) ? assist_list : device_list));
    const char *kind = g_object_get_data(G_OBJECT(row), "kind");
    if (!kind) { show_device(GPOINTER_TO_INT(g_object_get_data(G_OBJECT(row), "index"))); return; }
    if (!strcmp(kind, "all")) show_page("all", L("全部设备", "All devices"));
    else if (!strcmp(kind, "assist")) show_page("assist", L("远程协助", "Remote assistance"));
    else if (!strcmp(kind, "favorite")) show_page("favorite", L("收藏设备", "Favorites"));
}
static void on_card(GtkButton *b, gpointer index) { (void)b; show_device(GPOINTER_TO_INT(index)); }

static GtkWidget *nav_row(const char *icon, const char *text, const char *kind) {
    GtkWidget *row = gtk_list_box_row_new(), *line = hbox(10);
    GtkWidget *image = gtk_image_new_from_icon_name(icon, GTK_ICON_SIZE_BUTTON);
    gtk_box_pack_start(GTK_BOX(line), image, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(line), label(text, "devname"), TRUE, TRUE, 0);
    gtk_container_add(GTK_CONTAINER(row), line);
    g_object_set_data_full(G_OBJECT(row), "kind", g_strdup(kind), g_free);
    return row;
}
static void clear_except(GtkWidget *container, const GtkWidget *keep) {
    GList *children = gtk_container_get_children(GTK_CONTAINER(container));
    for (GList *c = children; c; c = c->next)
        if (c->data != keep) gtk_widget_destroy(c->data);
    g_list_free(children);
}

// ---- device info dialog (设备信息) ----
static void show_device_info(const char *name) {
    GtkWidget *dialog = gtk_dialog_new_with_buttons(L("设备信息", "Device info"), GTK_WINDOW(window), GTK_DIALOG_MODAL, L("完成", "Done"), GTK_RESPONSE_OK, NULL);
    GtkWidget *area = gtk_dialog_get_content_area(GTK_DIALOG(dialog)), *box = vbox(12);
    gtk_container_set_border_width(GTK_CONTAINER(box), 20);
    GtkWidget *c1 = vbox(8); add_class(c1, "card");
    GtkWidget *r = hbox(8); gtk_box_pack_start(GTK_BOX(r), label(L("名称", "Name"), "devname"), TRUE, TRUE, 0); gtk_box_pack_end(GTK_BOX(r), label(name, "hint"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(c1), r, FALSE, FALSE, 0);
    GtkWidget *rename = button(L("重命名", "Rename"), "secondary"); gtk_widget_set_halign(rename, GTK_ALIGN_END);
    g_signal_connect(rename, "clicked", G_CALLBACK(unsupported), L("重命名", "Rename"));
    gtk_box_pack_start(GTK_BOX(c1), rename, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), c1, FALSE, FALSE, 0);
    GtkWidget *c2 = vbox(10); add_class(c2, "card");
    const char *rows[] = {L("处理器", "Processor"), L("网卡", "Network adapter"), L("总内存", "Total memory"), L("系统版本", "OS version"), L("显卡", "Graphics")};
    for (int k = 0; k < 5; k++) {
        GtkWidget *line = hbox(8);
        gtk_box_pack_start(GTK_BOX(line), label(rows[k], "devname"), TRUE, TRUE, 0);
        gtk_box_pack_end(GTK_BOX(line), label("—", "hint"), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(c2), line, FALSE, FALSE, 0);
    }
    gtk_box_pack_start(GTK_BOX(box), c2, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), label(L("硬件信息暂未获取。", "Hardware info not available yet."), "hint"), FALSE, FALSE, 0);
    gtk_container_add(GTK_CONTAINER(area), box);
    gtk_widget_show_all(dialog); gtk_dialog_run(GTK_DIALOG(dialog)); gtk_widget_destroy(dialog);
}
static void on_info(GtkButton *b, gpointer index) {
    (void)b;
    int i = GPOINTER_TO_INT(index);
    char name[128] = "";
    pthread_mutex_lock(&d_lock);
    if (i >= 0 && i < device_count) snprintf(name, sizeof name, "%s", devices[i].name);
    pthread_mutex_unlock(&d_lock);
    show_device_info(name);
}
static void on_more(GtkButton *b, gpointer d) { (void)b; (void)d; on_info(NULL, GINT_TO_POINTER(selected)); }

// Local cards live outside the cloud device list and share the Rust host status.
enum { LOCAL_HOST_CHECKING = -1, LOCAL_HOST_STOPPED, LOCAL_HOST_RUNNING,
       LOCAL_HOST_UNAVAILABLE, LOCAL_HOST_UNMANAGED };
typedef struct { GtkWidget *box, *alias, *status, *action, *info, *help; } LocalCard;
static LocalCard all_local, assist_local;
static atomic_int next_local_host = LOCAL_HOST_CHECKING;
static int local_host_state = LOCAL_HOST_CHECKING;
static void open_settings_at(const char *page);
static void update_security_host(void);

static void on_open_host(GtkButton *b, gpointer d) {
    (void)b; (void)d;
    if (local_host_state == LOCAL_HOST_RUNNING && !push("host-open"))
        show_toast(L("请求过多，请稍后重试", "Too many requests, try again later"));
}
static void on_local_action(GtkButton *b, gpointer d) {
    if (local_host_state == LOCAL_HOST_STOPPED) open_settings_at("security");
    else on_open_host(b, d);
}
static void on_local_info(GtkButton *b, gpointer d) {
    (void)b;
    const LocalCard *card = d;
    show_device_info(gtk_label_get_text(GTK_LABEL(card->alias)));
}
static void update_local_name(const LocalCard *card, const char *name) {
    gtk_label_set_text(GTK_LABEL(card->alias), name);
    gtk_widget_set_visible(card->alias, name[0] != '\0');
    gtk_widget_set_visible(card->info, name[0] != '\0');
}
static void update_local_host(const LocalCard *card) {
    const char *status, *action = NULL;
    switch (local_host_state) {
    case LOCAL_HOST_RUNNING:
        status = L("被控端运行中", "Host running");
        action = L("打开主机窗口", "Open host window");
        break;
    case LOCAL_HOST_STOPPED:
        status = L("被控端未启动", "Host stopped");
        action = L("前往设置", "Open settings");
        break;
    case LOCAL_HOST_UNAVAILABLE:
        status = L("服务运行中，无法访问主机窗口", "Service running, host window unavailable");
        break;
    case LOCAL_HOST_UNMANAGED:
        status = L("主机管理已禁用", "Host management disabled");
        break;
    default:
        status = L("正在检查被控端状态…", "Checking host status…");
        break;
    }
    gtk_label_set_text(GTK_LABEL(card->status), status);
    GtkStyleContext *style = gtk_widget_get_style_context(card->status);
    GtkStyleContext *action_style = gtk_widget_get_style_context(card->action);
    if (local_host_state == LOCAL_HOST_RUNNING) {
        gtk_style_context_add_class(style, "online");
        gtk_style_context_add_class(action_style, "primary");
    } else {
        gtk_style_context_remove_class(style, "online");
        gtk_style_context_remove_class(action_style, "primary");
    }
    if (action) gtk_button_set_label(GTK_BUTTON(card->action), action);
    gtk_widget_set_visible(card->action, action != NULL);
    if (card->help) gtk_widget_set_visible(card->help, local_host_state == LOCAL_HOST_RUNNING);
}
static gboolean local_host_idle(gpointer d) {
    (void)d;
    local_host_state = atomic_load(&next_local_host);
    update_local_host(&all_local);
    update_local_host(&assist_local);
    update_security_host();
    return G_SOURCE_REMOVE;
}
void uu_viewer_ui_set_local_host(int state) {
    atomic_store(&next_local_host, state);
    g_idle_add(local_host_idle, NULL);
}
static GtkWidget *local_card(LocalCard *card, const char *help) {
    card->box = hbox(16);
    add_class(card->box, "card");
    add_class(card->box, "local-card");
    GtkWidget *image = icon("computer-symbolic", 26), *text = vbox(4);
    add_class(image, "device-icon");
    gtk_widget_set_valign(image, GTK_ALIGN_CENTER);
    gtk_widget_set_valign(text, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(card->box), image, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(text), label(L("本机", "This device"), "h2"), FALSE, FALSE, 0);
    card->alias = label("", "devname");
    gtk_label_set_line_wrap(GTK_LABEL(card->alias), FALSE);
    gtk_label_set_ellipsize(GTK_LABEL(card->alias), PANGO_ELLIPSIZE_END);
    gtk_widget_set_no_show_all(card->alias, TRUE);
    gtk_box_pack_start(GTK_BOX(text), card->alias, FALSE, FALSE, 0);
    card->status = label("", "hint");
    gtk_box_pack_start(GTK_BOX(text), card->status, FALSE, FALSE, 0);
    if (help) {
        card->help = label(help, "hint");
        gtk_widget_set_no_show_all(card->help, TRUE);
        gtk_box_pack_start(GTK_BOX(text), card->help, FALSE, FALSE, 0);
    }
    gtk_box_pack_start(GTK_BOX(card->box), text, TRUE, TRUE, 0);

    card->action = button("", "action");
    card->info = button("ⓘ", "hbtn");
    gtk_widget_set_tooltip_text(card->info, L("设备信息", "Device information"));
    atk_object_set_name(gtk_widget_get_accessible(card->info), L("设备信息", "Device information"));
    gtk_widget_set_no_show_all(card->info, TRUE);
    gtk_widget_set_no_show_all(card->action, TRUE);
    gtk_widget_set_valign(card->info, GTK_ALIGN_CENTER);
    gtk_widget_set_valign(card->action, GTK_ALIGN_CENTER);
    g_signal_connect(card->info, "clicked", G_CALLBACK(on_local_info), card);
    g_signal_connect(card->action, "clicked", G_CALLBACK(on_local_action), NULL);
    GtkWidget *actions = hbox(6);
    gtk_box_pack_start(GTK_BOX(actions), card->info, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(actions), card->action, FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(card->box), actions, FALSE, FALSE, 0);
    update_local_host(card);
    return card->box;
}

static gboolean apply_devices(gpointer d) {
    (void)d;
    clear_except(device_list, all_nav);
    clear_except(all_box, NULL);
    pthread_mutex_lock(&d_lock);
    if (selected >= 0 && selected < device_count) load_thumb(devices[selected].thumb);
    if (!banner_closed) gtk_widget_show_all(banner);
    char local_name[sizeof devices[0].name] = "";
    int remote_count = 0;
    for (int i = 0; i < device_count; i++) {
        if (devices[i].current) snprintf(local_name, sizeof local_name, "%s", devices[i].name);
        else remote_count++;
    }
    if (remote_count > 0) {
        char group[64];
        snprintf(group, sizeof group, L("其他电脑（%d）", "Other computers (%d)"), remote_count);
        gtk_box_pack_start(GTK_BOX(all_box), label(group, "group"), FALSE, FALSE, 4);
    }
    for (int i = 0; i < device_count; i++) {
        if (devices[i].current) continue;
        GtkWidget *row = gtk_list_box_row_new(), *line = hbox(8);
        GtkWidget *dot = gtk_label_new("●"); add_class(dot, "dot"); if (!devices[i].online) add_class(dot, "off");
        GtkWidget *name = label(devices[i].name, "devname"); if (!devices[i].online) add_class(name, "offline");
        gtk_label_set_line_wrap(GTK_LABEL(name), FALSE); gtk_label_set_ellipsize(GTK_LABEL(name), PANGO_ELLIPSIZE_END);
        gtk_widget_set_tooltip_text(row, devices[i].name);
        gtk_box_pack_start(GTK_BOX(line), dot, FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(line), platform_icon(devices[i].platform, devices[i].online), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(line), name, TRUE, TRUE, 0);
        gtk_container_add(GTK_CONTAINER(row), line);
        g_object_set_data(G_OBJECT(row), "index", GINT_TO_POINTER(i));
        gtk_list_box_insert(GTK_LIST_BOX(device_list), row, -1);
        GtkWidget *card = hbox(12); add_class(card, "card");
        GtkWidget *platform = platform_icon(devices[i].platform, devices[i].online);
        gtk_widget_set_valign(platform, GTK_ALIGN_CENTER);
        gtk_box_pack_start(GTK_BOX(card), platform, FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(card), label(devices[i].name, "devname"), TRUE, TRUE, 0);
        GtkWidget *open = button(L("查看设备", "View device"), "action"), *info = button("ⓘ", "hbtn");
        gtk_widget_set_valign(info, GTK_ALIGN_CENTER);
        gtk_widget_set_tooltip_text(info, L("设备信息", "Device information"));
        atk_object_set_name(gtk_widget_get_accessible(info), L("设备信息", "Device information"));
        g_signal_connect(info, "clicked", G_CALLBACK(on_info), GINT_TO_POINTER(i));
        g_signal_connect(open, "clicked", G_CALLBACK(on_card), GINT_TO_POINTER(i));
        gtk_box_pack_end(GTK_BOX(card), open, FALSE, FALSE, 0);
        gtk_box_pack_end(GTK_BOX(card), info, FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(all_box), card, FALSE, FALSE, 0);
    }
    pthread_mutex_unlock(&d_lock);
    update_local_name(&all_local, local_name);
    update_local_name(&assist_local, local_name);
    gtk_widget_show_all(device_list);
    if (remote_count) gtk_widget_show_all(all_box);
    else gtk_widget_hide(all_box);
    return G_SOURCE_REMOVE;
}
static GtkWidget *account_who, *account_out;
/* The settings window is built once and kept; refresh its account card on every login change. */
static void refresh_account(void) {
    if (!account_who) return;
    gtk_label_set_text(GTK_LABEL(account_who), logged_in ? (user_text[0] ? user_text : L("已登录", "Signed in")) : L("未登录", "Not signed in"));
    gtk_widget_set_sensitive(account_out, logged_in);
}
static gboolean apply_login(gpointer d) {
    (void)d;
    refresh_account();
    gtk_label_set_text(GTK_LABEL(status_label), status_text);
    if (qr_path[0]) {
        GdkPixbuf *pix = gdk_pixbuf_new_from_file_at_size(qr_path, 240, 240, NULL);
        if (pix) { gtk_image_set_from_pixbuf(GTK_IMAGE(qr_image), pix); g_object_unref(pix); }
    } else gtk_image_clear(GTK_IMAGE(qr_image));
    gtk_widget_set_visible(my_section, logged_in);
    const char *page = gtk_stack_get_visible_child_name(GTK_STACK(stack));
    if (logged_in && (!strcmp(page, "login") || !strcmp(page, "welcome"))) show_page("all", L("全部设备", "All devices"));
    if (!logged_in && strcmp(page, "login") && strcmp(page, "assist")) show_page("welcome", L("全部设备", "All devices"));
    if (!logged_in && qr_path[0]) { gtk_stack_set_visible_child_name(GTK_STACK(stack), "login"); set_header(L("登录", "Sign in"), 0); }
    return G_SOURCE_REMOVE;
}

// ---- pages ----
static GtkWidget *build_welcome(void) {
    GtkWidget *page = page_box(12);
    gtk_widget_set_valign(page, GTK_ALIGN_CENTER); gtk_widget_set_halign(page, GTK_ALIGN_CENTER);
    GtkWidget *image = icon("computer-symbolic", 36); add_class(image, "device-icon"); gtk_widget_set_halign(image, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(page), image, FALSE, FALSE, 0);
    GtkWidget *t = label(L("登录以访问你的设备", "Sign in to access your devices"), "h2");
    gtk_widget_set_halign(t, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(page), t, FALSE, FALSE, 0);
    GtkWidget *b = button(L("立即登录", "Sign in now"), "primary");
    add_class(b, "action"); gtk_widget_set_halign(b, GTK_ALIGN_CENTER);
    gtk_widget_set_margin_top(b, 6);
    g_signal_connect(b, "clicked", G_CALLBACK(on_login), NULL);
    gtk_box_pack_start(GTK_BOX(page), b, FALSE, FALSE, 0);
    return page;
}
static GtkWidget *build_login(void) {
    GtkWidget *page = vbox(16); gtk_widget_set_valign(page, GTK_ALIGN_CENTER); gtk_widget_set_halign(page, GTK_ALIGN_CENTER);
    GtkWidget *brand = label(L("UU 远程 Linux 控制端（非官方）", "UU Remote Linux viewer (unofficial)"), "h2"); gtk_widget_set_halign(brand, GTK_ALIGN_CENTER);
    GtkWidget *t = label(L("扫码登录", "Scan to sign in"), "group"); gtk_widget_set_halign(t, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(page), brand, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(page), t, FALSE, FALSE, 0);
    GtkWidget *box = vbox(0); add_class(box, "qrbox"); gtk_widget_set_halign(box, GTK_ALIGN_CENTER);
    qr_image = gtk_image_new(); gtk_widget_set_size_request(qr_image, 240, 240);
    gtk_container_add(GTK_CONTAINER(box), qr_image);
    gtk_box_pack_start(GTK_BOX(page), box, FALSE, FALSE, 0);
    GtkWidget *h = label(L("请使用网易 UU 远程 App 扫一扫\n可快速登录", "Scan with the NetEase UU Remote app\nto sign in quickly"), "hint"); gtk_label_set_justify(GTK_LABEL(h), GTK_JUSTIFY_CENTER); gtk_widget_set_halign(h, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(page), h, FALSE, FALSE, 0);
    status_label = label("", "status"); gtk_widget_set_halign(status_label, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(page), status_label, FALSE, FALSE, 0);
    GtkWidget *again = button(L("刷新二维码", "Refresh QR code"), "secondary"); gtk_widget_set_halign(again, GTK_ALIGN_CENTER);
    add_class(again, "action");
    g_signal_connect(again, "clicked", G_CALLBACK(on_login), NULL);
    gtk_box_pack_start(GTK_BOX(page), again, FALSE, FALSE, 0);
    return page;
}
static GtkWidget *build_device(void) {
    GtkWidget *page = page_box(16), *connection = vbox(10);
    add_class(connection, "card"); add_class(connection, "connection");
    preview_bg = gtk_event_box_new(); add_class(preview_bg, "preview"); gtk_widget_set_size_request(preview_bg, -1, 250);
    gtk_widget_set_no_show_all(preview_bg, TRUE);
    g_signal_connect_after(preview_bg, "draw", G_CALLBACK(draw_preview), NULL);
    gtk_box_pack_start(GTK_BOX(connection), preview_bg, FALSE, FALSE, 0);
    GtkWidget *enter = icon_button(L("进入桌面", "Open desktop"), "go-next-symbolic", "enter");
    add_class(enter, "action");
    gtk_button_set_image_position(GTK_BUTTON(enter), GTK_POS_RIGHT);
    gtk_widget_set_halign(enter, GTK_ALIGN_CENTER);
    g_signal_connect(enter, "clicked", G_CALLBACK(on_tool), "desktop");
    gtk_box_pack_start(GTK_BOX(connection), enter, FALSE, FALSE, 0);
    GtkWidget *tools = hbox(4);
    const char *names[] = {L("文件传输", "File transfer"), L("观看模式", "Watch mode"), L("终端", "Terminal"), L("端口映射", "Port mapping"), L("更多", "More")}, *kinds[] = {"file", "watch", "terminal", "portmap", "more"};
    const char *tool_icons[] = {"folder-symbolic", "media-playback-start-symbolic", "utilities-terminal-symbolic", "network-wired-symbolic", "view-more-symbolic"};
    for (int i = 0; i < 5; i++) {
        GtkWidget *b = icon_button(names[i], tool_icons[i], "tool");
        gtk_button_set_image_position(GTK_BUTTON(b), GTK_POS_TOP);
        g_signal_connect(b, "clicked", G_CALLBACK(on_tool), (gpointer)kinds[i]);
        gtk_box_pack_start(GTK_BOX(tools), b, TRUE, TRUE, 0);
    }
    gtk_box_pack_start(GTK_BOX(connection), tools, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(page), connection, FALSE, FALSE, 0);
    GtkWidget *quick = hbox(12); add_class(quick, "card");
    gtk_box_pack_start(GTK_BOX(quick), label(L("快速启动", "Quick launch"), "group"), TRUE, TRUE, 0);
    GtkWidget *add = icon_button(L("添加", "Add"), "list-add-symbolic", "action");
    g_signal_connect(add, "clicked", G_CALLBACK(unsupported), L("快速启动", "Quick launch"));
    gtk_box_pack_end(GTK_BOX(quick), add, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(page), quick, FALSE, FALSE, 0);
    return page_scroll(page);
}
static void close_banner(GtkButton *b, gpointer d) { (void)b; (void)d; banner_closed = 1; gtk_widget_hide(banner); }
static GtkWidget *build_all(void) {
    GtkWidget *page = page_box(16);
    gtk_box_pack_start(GTK_BOX(page), local_card(&all_local, NULL), FALSE, FALSE, 0);
    all_box = vbox(8);
    gtk_box_pack_start(GTK_BOX(page), all_box, FALSE, FALSE, 0);
    banner = hbox(10); add_class(banner, "banner");
    GtkWidget *text = vbox(4);
    gtk_box_pack_start(GTK_BOX(text), label(L("ⓘ  添加你的其他设备", "ⓘ  Add your other devices"), "group"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(text), label(L("在其他电脑上安装 UU 远程官方客户端或本项目主机端，登录同一账号后即可在这里远程访问。", "Install the official UU Remote client or this project's host on another computer and sign in with the same account to access it here."), "hint"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(banner), text, TRUE, TRUE, 0);
    GtkWidget *x = button("×", "hbtn"); gtk_widget_set_valign(x, GTK_ALIGN_START);
    g_signal_connect(x, "clicked", G_CALLBACK(close_banner), NULL);
    gtk_box_pack_end(GTK_BOX(banner), x, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(page), banner, FALSE, FALSE, 0);
    return page_scroll(page);
}
static void on_assist_connect(GtkButton *b, gpointer entry) {
    (void)b;
    const char *id = gtk_entry_get_text(GTK_ENTRY(entry));
    if (!id[0]) { show_toast(L("请输入伙伴的设备 ID", "Enter your partner's device ID")); return; }
    GtkWidget *code_entry = g_object_get_data(G_OBJECT(entry), "assist-code");
    const char *code = gtk_entry_get_text(GTK_ENTRY(code_entry));
    if (!code[0]) { show_toast(L("请输入伙伴的设备验证码", "Enter your partner's verification code")); return; }
    if (strpbrk(id, "\t\r\n") || strpbrk(code, "\t\r\n")) { show_toast(L("设备 ID 和验证码不能包含换行或制表符", "Device ID and code cannot contain line breaks or tabs")); return; }
    char cmd[200];
    int n = snprintf(cmd, sizeof cmd, "assist\t%s\t%s", id, code);
    if (n < 0 || (size_t)n >= sizeof cmd) { show_toast(L("设备 ID 或验证码过长", "Device ID or code is too long")); return; }
    int accepted = push(cmd);
    memset(cmd, 0, sizeof cmd);
    if (!accepted) { show_toast(L("连接请求过多，请稍后重试", "Too many connection requests, try again later")); return; }
    gtk_entry_set_text(GTK_ENTRY(code_entry), "");
    show_toast(L("正在连接…", "Connecting…"));
}
static GtkWidget *build_assist(void) {
    GtkWidget *page = page_box(16);
    const char *host_help = L("设备 ID 与验证码可在主机窗口查看。",
                              "View your device ID and verification code in the host window.");
    gtk_box_pack_start(GTK_BOX(page), local_card(&assist_local, host_help), FALSE, FALSE, 0);
    GtkWidget *peer = vbox(14); add_class(peer, "card"); add_class(peer, "assist-form");
    gtk_box_pack_start(GTK_BOX(peer), label(L("远控伙伴设备", "Control a partner's device"), "h2"), FALSE, FALSE, 0);
    GtkWidget *fields = gtk_grid_new(), *entry = gtk_entry_new(), *code = gtk_entry_new();
    gtk_grid_set_column_homogeneous(GTK_GRID(fields), TRUE);
    gtk_grid_set_column_spacing(GTK_GRID(fields), 14);
    gtk_grid_set_row_spacing(GTK_GRID(fields), 6);
    GtkWidget *id_label = label(L("伙伴的设备 ID", "Partner's device ID"), "devname");
    GtkWidget *code_label = label(L("设备验证码", "Verification code"), "devname");
    gtk_label_set_mnemonic_widget(GTK_LABEL(id_label), entry);
    gtk_label_set_mnemonic_widget(GTK_LABEL(code_label), code);
    gtk_grid_attach(GTK_GRID(fields), id_label, 0, 0, 1, 1);
    gtk_grid_attach(GTK_GRID(fields), code_label, 1, 0, 1, 1);
    gtk_grid_attach(GTK_GRID(fields), entry, 0, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(fields), code, 1, 1, 1, 1);
    gtk_entry_set_width_chars(GTK_ENTRY(entry), 8);
    gtk_entry_set_width_chars(GTK_ENTRY(code), 8);
    gtk_entry_set_placeholder_text(GTK_ENTRY(entry), L("请输入设备 ID", "Enter device ID"));
    gtk_entry_set_placeholder_text(GTK_ENTRY(code), L("请输入设备验证码", "Enter verification code"));
    gtk_entry_set_visibility(GTK_ENTRY(code), FALSE);
    gtk_entry_set_input_purpose(GTK_ENTRY(code), GTK_INPUT_PURPOSE_PASSWORD);
    gtk_entry_set_max_length(GTK_ENTRY(entry), 64); gtk_entry_set_max_length(GTK_ENTRY(code), 64);
    g_object_set_data(G_OBJECT(entry), "assist-code", code);
    g_signal_connect_swapped(entry, "activate", G_CALLBACK(gtk_widget_grab_focus), code);
    g_signal_connect(code, "activate", G_CALLBACK(on_assist_connect), entry);
    GtkWidget *go = button(L("连接", "Connect"), "primary"); g_signal_connect(go, "clicked", G_CALLBACK(on_assist_connect), entry);
    add_class(go, "action");
    gtk_widget_set_halign(go, GTK_ALIGN_END);
    gtk_box_pack_start(GTK_BOX(peer), fields, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(peer), go, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(page), peer, FALSE, FALSE, 0);
    return page_scroll(page);
}
static void on_add_favorite(GtkButton *b, gpointer d) {
    (void)b; (void)d;
    GtkWidget *dialog = gtk_dialog_new_with_buttons(L("添加收藏设备", "Add favorite device"), GTK_WINDOW(window), GTK_DIALOG_MODAL, L("取消", "Cancel"), GTK_RESPONSE_CANCEL, L("添加", "Add"), GTK_RESPONSE_OK, NULL);
    GtkWidget *area = gtk_dialog_get_content_area(GTK_DIALOG(dialog)), *card = vbox(12); add_class(card, "card");
    gtk_container_set_border_width(GTK_CONTAINER(area), 16);
    const char *names[] = {L("伙伴的设备 ID", "Partner's device ID"), L("设备验证码（可选）", "Verification code (optional)"), L("备注名称（可选）", "Nickname (optional)")}, *hints[] = {L("请输入设备 ID", "Enter device ID"), L("请输入设备验证码", "Enter verification code"), L("请输入名称", "Enter a name")};
    GtkWidget *first = NULL;
    for (int i = 0; i < 3; i++) {
        GtkWidget *line = hbox(20), *e = gtk_entry_new(); gtk_entry_set_placeholder_text(GTK_ENTRY(e), hints[i]); gtk_widget_set_size_request(e, 280, -1);
        if (!first) first = e;
        gtk_box_pack_start(GTK_BOX(line), label(names[i], "devname"), TRUE, TRUE, 0); gtk_box_pack_end(GTK_BOX(line), e, FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(card), line, FALSE, FALSE, 0);
    }
    gtk_container_add(GTK_CONTAINER(area), card);
    gtk_widget_show_all(dialog);
    int response = gtk_dialog_run(GTK_DIALOG(dialog));
    int has_id = first && gtk_entry_get_text(GTK_ENTRY(first))[0];
    gtk_widget_destroy(dialog);
    if (response == GTK_RESPONSE_OK) show_toast(has_id ? L("收藏设备：暂未支持", "Favorite devices: not supported yet") : L("请输入伙伴的设备 ID", "Enter your partner's device ID"));
}
static GtkWidget *build_favorite(void) {
    GtkWidget *page = page_box(16);
    GtkWidget *add = button(L("添加收藏设备", "Add favorite device"), "secondary"); gtk_widget_set_halign(add, GTK_ALIGN_END);
    add_class(add, "action");
    g_signal_connect(add, "clicked", G_CALLBACK(on_add_favorite), NULL);
    gtk_box_pack_start(GTK_BOX(page), add, FALSE, FALSE, 0);
    fav_stack = gtk_stack_new();
    GtkWidget *empty = vbox(10); gtk_widget_set_valign(empty, GTK_ALIGN_CENTER);
    GtkWidget *box = label("📦", "big"); gtk_widget_set_halign(box, GTK_ALIGN_CENTER);
    GtkWidget *t = label(L("暂无收藏", "No favorites yet"), "devname"); gtk_widget_set_halign(t, GTK_ALIGN_CENTER);
    gtk_box_pack_start(GTK_BOX(empty), box, FALSE, FALSE, 0); gtk_box_pack_start(GTK_BOX(empty), t, FALSE, FALSE, 0);
    gtk_stack_add_named(GTK_STACK(fav_stack), empty, "empty");
    gtk_box_pack_start(GTK_BOX(page), fav_stack, TRUE, TRUE, 0);
    return page;
}

// ---- settings window (常规 / 安全 / 键盘 / 网络) ----
static GtkWidget *setting_row(const char *title, const char *detail, GtkWidget *control) {
    GtkWidget *row = hbox(12), *text = vbox(2);
    gtk_box_pack_start(GTK_BOX(text), label(title, "devname"), FALSE, FALSE, 0);
    if (detail) gtk_box_pack_start(GTK_BOX(text), label(detail, "hint"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(row), text, TRUE, TRUE, 0);
    if (control) { gtk_widget_set_valign(control, GTK_ALIGN_CENTER); gtk_box_pack_end(GTK_BOX(row), control, FALSE, FALSE, 0); }
    return row;
}
static GtkWidget *combo(const char *const *items, int n) {
    GtkWidget *c = gtk_combo_box_text_new();
    for (int i = 0; i < n; i++) gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(c), items[i]);
    gtk_combo_box_set_active(GTK_COMBO_BOX(c), 0);
    return c;
}
static GtkWidget *settings_card(GtkWidget **rows, int n) {
    GtkWidget *card = vbox(10); add_class(card, "card");
    for (int i = 0; i < n; i++) { if (i) gtk_box_pack_start(GTK_BOX(card), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL), FALSE, FALSE, 0); gtk_box_pack_start(GTK_BOX(card), rows[i], FALSE, FALSE, 0); }
    return card;
}
static GtkWidget *settings_page(void) { GtkWidget *p = vbox(14); gtk_container_set_border_width(GTK_CONTAINER(p), 22); return p; }
static gboolean settings_hidden(GtkWidget *w, GdkEvent *e, gpointer d) { (void)e; (void)d; gtk_widget_hide(w); return TRUE; }
static gboolean settings_key(GtkWidget *w, GdkEventKey *e, gpointer d) {
    (void)d;
    if (uu_shortcuts_handle_key_press(e)) return TRUE;
    GdkModifierType mods = e->state & gtk_accelerator_get_default_mod_mask();
    if (e->keyval == GDK_KEY_Escape && mods == 0) { gtk_widget_hide(w); return TRUE; }
    return FALSE;
}
// Compositors such as Hyprland draw no title bar, so windows carry their own (with a close button).
static GtkHeaderBar *own_titlebar(GtkWidget *w, const char *title) {
    GtkWidget *bar = gtk_header_bar_new();
    gtk_header_bar_set_title(GTK_HEADER_BAR(bar), title);
    gtk_header_bar_set_show_close_button(GTK_HEADER_BAR(bar), TRUE);
    gtk_window_set_titlebar(GTK_WINDOW(w), bar);
    return GTK_HEADER_BAR(bar);
}
static atomic_int host_active;
static GtkWidget *host_switch, *security_host_action;
static gulong host_switch_handler;

static void update_security_host(void) {
    if (!security_host_action) return;
    gtk_widget_set_sensitive(security_host_action, local_host_state == LOCAL_HOST_RUNNING);
    gtk_widget_set_sensitive(host_switch, local_host_state != LOCAL_HOST_UNMANAGED && local_host_state != LOCAL_HOST_CHECKING);
}
static gboolean host_idle(gpointer d) {
    (void)d;
    if (host_switch) {
        g_signal_handler_block(host_switch, host_switch_handler);
        gtk_switch_set_active(GTK_SWITCH(host_switch), atomic_load(&host_active));
        g_signal_handler_unblock(host_switch, host_switch_handler);
    }
    return G_SOURCE_REMOVE;
}
void uu_viewer_ui_set_host(int active) { atomic_store(&host_active, active != 0); g_idle_add(host_idle, NULL); }
static void on_host(GObject *o, GParamSpec *p, gpointer d) {
    (void)p; (void)d; int on = gtk_switch_get_active(GTK_SWITCH(o));
    if (on == atomic_load(&host_active)) return;
    if (local_host_state != LOCAL_HOST_UNMANAGED && local_host_state != LOCAL_HOST_CHECKING &&
        push(on ? "host\ton" : "host\toff")) atomic_store(&host_active, on);
    else host_idle(NULL);
}

enum { PROXY_ENABLED = 1, PROXY_EDITABLE = 2, PROXY_SAVE_FAILED = 4 };
static atomic_int proxy_state = -1;
static GtkWidget *proxy_combo, *proxy_note;
static gulong proxy_handler;
static gboolean proxy_idle(gpointer data) {
    (void)data;
    if (!proxy_combo) return G_SOURCE_REMOVE;
    int state = atomic_load(&proxy_state);
    g_signal_handler_block(proxy_combo, proxy_handler);
    gtk_combo_box_set_active(GTK_COMBO_BOX(proxy_combo), state < 0 ? -1 : !!(state & PROXY_ENABLED));
    g_signal_handler_unblock(proxy_combo, proxy_handler);
    gtk_widget_set_sensitive(proxy_combo, state >= 0 && (state & PROXY_EDITABLE));
    const char *hint = L("适用于新建连接；仅使用当前进程已有的代理环境变量。", "Applies to new connections using the process's proxy environment variables.");
    if (state < 0) hint = L("正在读取代理设置…", "Reading proxy settings…");
    else if (state & PROXY_SAVE_FAILED) hint = L("无法保存代理设置", "Could not save the proxy setting");
    else if (!(state & PROXY_EDITABLE)) hint = L("由 UU_USE_PROXY 配置。", "Configured by UU_USE_PROXY.");
    gtk_label_set_text(GTK_LABEL(proxy_note), hint);
    return G_SOURCE_REMOVE;
}
void uu_viewer_ui_set_proxy(int enabled, int editable, int failed) {
    atomic_store(&proxy_state, (enabled ? PROXY_ENABLED : 0) | (editable ? PROXY_EDITABLE : 0) |
        (failed ? PROXY_SAVE_FAILED : 0));
    g_idle_add(proxy_idle, NULL);
}
static void on_proxy(GtkComboBox *combo, gpointer data) {
    (void)data;
    int state = atomic_load(&proxy_state), choice = gtk_combo_box_get_active(combo);
    if (state < 0 || !(state & PROXY_EDITABLE) || !gtk_widget_get_sensitive(GTK_WIDGET(combo))) {
        proxy_idle(NULL);
    } else if (choice >= 0 && choice != !!(state & PROXY_ENABLED)) {
        if (push(choice ? "proxy\ton" : "proxy\toff")) gtk_widget_set_sensitive(GTK_WIDGET(combo), FALSE);
        else {
            proxy_idle(NULL);
            gtk_label_set_text(GTK_LABEL(proxy_note), L("请求过多，请稍后重试", "Too many requests, try again later"));
        }
    }
}
static void on_language(GtkComboBox *c, gpointer d) {
    (void)d; int english = gtk_combo_box_get_active(c) == 1;
    if (english == uu_i18n_english()) return;
    if (!uu_i18n_save(english)) show_toast(L("无法保存语言设置", "Could not save the language"));
    else push("relaunch");
}
static void confirm_logout(void);
static void on_sign_out(GtkButton *b, gpointer d) { (void)b; (void)d; if (logged_in) confirm_logout(); }
static void on_settings_tab(GObject *stack, GParamSpec *pspec, gpointer d) {
    (void)stack; (void)pspec; (void)d;
    uu_shortcuts_cancel_recording();
}
static void build_settings(void) {
    settings_window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(settings_window), L("设置", "Settings"));
    gtk_window_set_transient_for(GTK_WINDOW(settings_window), GTK_WINDOW(window));
    gtk_window_set_default_size(GTK_WINDOW(settings_window), 680, 600);
    g_signal_connect(settings_window, "delete-event", G_CALLBACK(settings_hidden), NULL);
    g_signal_connect(settings_window, "key-press-event", G_CALLBACK(settings_key), NULL);
    own_titlebar(settings_window, L("设置", "Settings"));
    GtkWidget *root = vbox(0), *tabs = settings_tabs = gtk_stack_new(), *switcher = gtk_stack_switcher_new();
    g_signal_connect(tabs, "notify::visible-child", G_CALLBACK(on_settings_tab), NULL);
    add_class(switcher, "settings-tabs");
    gtk_stack_switcher_set_stack(GTK_STACK_SWITCHER(switcher), GTK_STACK(tabs));
    gtk_widget_set_halign(switcher, GTK_ALIGN_CENTER); gtk_widget_set_margin_top(switcher, 10); gtk_widget_set_margin_bottom(switcher, 6);
    gtk_box_pack_start(GTK_BOX(root), switcher, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(root), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL), FALSE, FALSE, 0);
    // 常规
    GtkWidget *general = settings_page();
    GtkWidget *acct = hbox(12), *acct_text = vbox(2);
    gtk_box_pack_start(GTK_BOX(acct_text), label(L("账号", "Account"), "devname"), FALSE, FALSE, 0);
    account_who = label("", "hint"); gtk_box_pack_start(GTK_BOX(acct_text), account_who, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(acct), acct_text, TRUE, TRUE, 0);
    account_out = button(L("退出登录", "Sign out"), "secondary"); gtk_widget_set_valign(account_out, GTK_ALIGN_CENTER);
    g_signal_connect(account_out, "clicked", G_CALLBACK(on_sign_out), NULL); gtk_box_pack_end(GTK_BOX(acct), account_out, FALSE, FALSE, 0);
    GtkWidget *g0[] = { acct };
    gtk_box_pack_start(GTK_BOX(general), settings_card(g0, 1), FALSE, FALSE, 0);
    const char *languages[] = {"中文", "English"}; GtkWidget *language = combo(languages, 2);
    gtk_combo_box_set_active(GTK_COMBO_BOX(language), uu_i18n_english());
    atk_object_set_name(gtk_widget_get_accessible(language), L("语言", "Language"));
    gboolean lang_override = uu_i18n_overridden();
    gtk_widget_set_sensitive(language, !lang_override);
    if (!lang_override) g_signal_connect(language, "changed", G_CALLBACK(on_language), NULL);
    GtkWidget *g4[] = { setting_row("语言 / Language", lang_override ? L("由 UU_LANG 配置。", "Configured by UU_LANG.") : NULL, language), uu_theme_selector() };
    gtk_box_pack_start(GTK_BOX(general), settings_card(g4, 2), FALSE, FALSE, 0);
    GtkWidget *gscroll = gtk_scrolled_window_new(NULL, NULL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(gscroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_container_add(GTK_CONTAINER(gscroll), general);
    gtk_stack_add_titled(GTK_STACK(tabs), gscroll, "general", L("常规", "General"));
    // 安全
    GtkWidget *security = settings_page();
    host_switch = gtk_switch_new(); gtk_switch_set_active(GTK_SWITCH(host_switch), atomic_load(&host_active));
    host_switch_handler = g_signal_connect(host_switch, "notify::active", G_CALLBACK(on_host), NULL);
    security_host_action = button(L("打开主机窗口", "Open host window"), "secondary");
    g_signal_connect(security_host_action, "clicked", G_CALLBACK(on_open_host), NULL);
    update_security_host();
    GtkWidget *s1[] = {
        setting_row(L("允许同账号控制本设备", "Allow the same account to control this device"),
            L("开启后，本机的被控服务将在登录时启动。", "Enable the host service and start it at sign-in."), host_switch),
        setting_row(L("远程协助", "Remote assistance"),
            L("协助权限和验证码由主机窗口管理。", "Manage assistance permissions and verification codes in the host window."), security_host_action),
    };
    gtk_box_pack_start(GTK_BOX(security), settings_card(s1, 2), FALSE, FALSE, 0);
    gtk_stack_add_titled(GTK_STACK(tabs), security, "security", L("安全", "Security"));
    // 键盘
    GtkWidget *keys = settings_page();
    gtk_box_pack_start(GTK_BOX(keys), uu_shortcuts_settings_widget(GTK_WINDOW(settings_window)), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(keys), label(L("SDL 远控窗口固定快捷键", "Built-in SDL window shortcuts"), "group"), FALSE, FALSE, 0);
    GtkWidget *k1[] = {
        setting_row(L("切换控制中心", "Toggle control center"), NULL, label("Ctrl+Alt+M", "hint")),
        setting_row(L("切换网络状态", "Toggle network status"), NULL, label("Ctrl+Alt+G", "hint")),
        setting_row(L("切换键盘处理模式", "Toggle keyboard handling mode"), NULL, label("Ctrl+Alt+K", "hint")),
        setting_row(L("打开文件传输", "Open file transfer"), NULL, label("Ctrl+Alt+F", "hint")),
        setting_row(L("切换全屏", "Toggle fullscreen"), NULL, label("Ctrl+Alt+Enter", "hint")),
    };
    gtk_box_pack_start(GTK_BOX(keys), settings_card(k1, G_N_ELEMENTS(k1)), FALSE, FALSE, 0);
    gtk_stack_add_titled(GTK_STACK(tabs), page_scroll(keys), "keys", L("键盘", "Keyboard"));
    // 网络
    GtkWidget *network = settings_page();
    const char *proxy[] = {L("直连", "Direct"), L("使用代理环境变量", "Use proxy environment variables")};
    proxy_combo = combo(proxy, G_N_ELEMENTS(proxy));
    atk_object_set_name(gtk_widget_get_accessible(proxy_combo), L("代理设置", "Proxy"));
    proxy_note = label("", "hint");
    proxy_handler = g_signal_connect(proxy_combo, "changed", G_CALLBACK(on_proxy), NULL);
    proxy_idle(NULL);
    GtkWidget *proxy_settings = vbox(6);
    gtk_box_pack_start(GTK_BOX(proxy_settings), setting_row(L("代理设置", "Proxy"), NULL, proxy_combo), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(proxy_settings), proxy_note, FALSE, FALSE, 0);
    GtkWidget *n1[] = { proxy_settings };
    gtk_box_pack_start(GTK_BOX(network), settings_card(n1, 1), FALSE, FALSE, 0);
    gtk_stack_add_titled(GTK_STACK(tabs), network, "network", L("网络", "Network"));
    gtk_box_pack_start(GTK_BOX(root), tabs, TRUE, TRUE, 0);
    gtk_container_add(GTK_CONTAINER(settings_window), root);
}
static void open_settings_at(const char *page) {
    gboolean created = !settings_window;
    if (created) build_settings();
    refresh_account();
    uu_shortcuts_request_refresh();
    if (!gtk_widget_get_visible(settings_window))
        gtk_window_set_focus_visible(GTK_WINDOW(settings_window), FALSE);
    // GtkStack can only select a visible page. Prepare the content before mapping the window.
    if (created) gtk_widget_show_all(gtk_bin_get_child(GTK_BIN(settings_window)));
    if (page) gtk_stack_set_visible_child_name(GTK_STACK(settings_tabs), page);
    if (created) gtk_widget_show_all(settings_window);
    gtk_window_present(GTK_WINDOW(settings_window));
}
static void confirm_logout(void) {
    GtkWidget *d = gtk_message_dialog_new(GTK_WINDOW(window), GTK_DIALOG_MODAL, GTK_MESSAGE_WARNING, GTK_BUTTONS_NONE, L("确定要退出登录吗？", "Sign out?"));
    gtk_message_dialog_format_secondary_text(GTK_MESSAGE_DIALOG(d), L("退出登录会中断正在进行中的连接，你的设备也将从本账户删除。请谨慎操作！", "Signing out ends active connections and removes your device from this account. Be careful!"));
    gtk_dialog_add_buttons(GTK_DIALOG(d), L("取消", "Cancel"), GTK_RESPONSE_CANCEL, L("确认", "Confirm"), GTK_RESPONSE_OK, NULL);
    if (gtk_dialog_run(GTK_DIALOG(d)) == GTK_RESPONSE_OK) push("logout");
    gtk_widget_destroy(d);
}
static void on_menu(GtkMenuItem *item, gpointer what) {
    (void)item;
    if (!strcmp(what, "settings")) open_settings_at(NULL);
    else if (!strcmp(what, "logout")) { if (logged_in) confirm_logout(); }
    else if (!strcmp(what, "refresh")) push("refresh");
    else if (!strcmp(what, "quit")) { atomic_store(&closed, 1); push("quit"); gtk_main_quit(); }
}
static void popup(GtkButton *b, gpointer kind) {
    GtkWidget *menu = gtk_menu_new();
    if (!strcmp(kind, "account")) {
        GtkWidget *who = gtk_menu_item_new_with_label(logged_in ? (user_text[0] ? user_text : L("已登录", "Signed in")) : L("未登录", "Not signed in")); gtk_widget_set_sensitive(who, FALSE);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), who);
        GtkWidget *out = gtk_menu_item_new_with_label(L("退出登录", "Sign out")); g_signal_connect(out, "activate", G_CALLBACK(on_menu), "logout");
        gtk_widget_set_sensitive(out, logged_in); gtk_menu_shell_append(GTK_MENU_SHELL(menu), out);
    } else if (!strcmp(kind, "notice")) {
        GtkWidget *none = gtk_menu_item_new_with_label(L("暂无通知", "No notifications")); gtk_widget_set_sensitive(none, FALSE);
        gtk_menu_shell_append(GTK_MENU_SHELL(menu), none);
    } else {
        const char *labels[] = {L("刷新设备列表", "Refresh device list"), L("设置", "Settings"), L("退出程序", "Quit")}, *whats[] = {"refresh", "settings", "quit"};
        for (int i = 0; i < 3; i++) { GtkWidget *it = gtk_menu_item_new_with_label(labels[i]); g_signal_connect(it, "activate", G_CALLBACK(on_menu), (gpointer)whats[i]); gtk_menu_shell_append(GTK_MENU_SHELL(menu), it); }
    }
    gtk_widget_show_all(menu);
    gtk_menu_popup_at_widget(GTK_MENU(menu), GTK_WIDGET(b), GDK_GRAVITY_SOUTH_EAST, GDK_GRAVITY_NORTH_EAST, NULL);
}
static gboolean on_delete(GtkWidget *w, GdkEvent *e, gpointer d) { (void)w; (void)e; (void)d; atomic_store(&closed, 1); push("quit"); gtk_main_quit(); return FALSE; }

static void *run(void *arg) {
    (void)arg;
    int ok = gtk_init_check(NULL, NULL);
    if (ok) { gtk_window_set_default_icon_name("uu-remote-linux"); } // same taskbar icon as the host (#13)
    if (ok) {
        uu_theme_init();
        uu_theme_load_css(CSS);
        window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
        const char *title = L("UU 远程 Linux 控制端（非官方）", "UU Remote Linux viewer (unofficial)");
        gtk_window_set_title(GTK_WINDOW(window), title);
        gtk_window_set_default_size(GTK_WINDOW(window), 1080, 720);
        g_signal_connect(window, "delete-event", G_CALLBACK(on_delete), NULL);
        GtkHeaderBar *bar = own_titlebar(window, title);
        // The page heading is drawn below. Keep the title used by the window manager.
        gtk_header_bar_set_custom_title(bar, gtk_label_new(NULL));
        GtkWidget *root = hbox(0); add_class(root, "launcher");
        // Sidebar
        GtkWidget *side = vbox(0); add_class(side, "sidebar"); gtk_widget_set_size_request(side, 220, -1);
        my_section = vbox(0);
        GtkWidget *mh = hbox(8); gtk_widget_set_margin_start(mh, 18); gtk_widget_set_margin_top(mh, 22); gtk_widget_set_margin_bottom(mh, 6);
        gtk_box_pack_start(GTK_BOX(mh), icon("computer-symbolic", 17), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(mh), label(L("我的设备", "My devices"), "section"), TRUE, TRUE, 0);
        gtk_box_pack_start(GTK_BOX(my_section), mh, FALSE, FALSE, 0);
        device_list = gtk_list_box_new(); g_signal_connect(device_list, "row-activated", G_CALLBACK(on_row), NULL);
        all_nav = nav_row("view-grid-symbolic", L("全部设备", "All devices"), "all");
        gtk_list_box_insert(GTK_LIST_BOX(device_list), all_nav, -1);
        gtk_box_pack_start(GTK_BOX(my_section), device_list, FALSE, FALSE, 0);
        GtkWidget *scroll = gtk_scrolled_window_new(NULL, NULL); gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
        gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(scroll), 0);
        GtkWidget *side_inner = vbox(0); gtk_box_pack_start(GTK_BOX(side_inner), my_section, FALSE, FALSE, 0);
        GtkWidget *welcome_nav = gtk_list_box_new(); g_signal_connect(welcome_nav, "row-activated", G_CALLBACK(on_row), NULL);
        GtkWidget *ah = hbox(8); gtk_widget_set_margin_start(ah, 18); gtk_widget_set_margin_top(ah, 16); gtk_widget_set_margin_bottom(ah, 6);
        gtk_box_pack_start(GTK_BOX(ah), icon("network-workgroup-symbolic", 17), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(ah), label(L("远程协助", "Remote assistance"), "section"), FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(side_inner), ah, FALSE, FALSE, 0);
        GtkWidget *assist = assist_list = gtk_list_box_new(); g_signal_connect(assist, "row-activated", G_CALLBACK(on_row), NULL);
        gtk_list_box_insert(GTK_LIST_BOX(assist), nav_row("network-workgroup-symbolic", L("开始协助", "Start assistance"), "assist"), -1);
        gtk_list_box_insert(GTK_LIST_BOX(assist), nav_row("starred-symbolic", L("收藏设备", "Favorites"), "favorite"), -1);
        gtk_box_pack_start(GTK_BOX(side_inner), assist, FALSE, FALSE, 0);
        gtk_list_box_unselect_all(GTK_LIST_BOX(assist));
        (void)welcome_nav;
        gtk_container_add(GTK_CONTAINER(scroll), side_inner);
        gtk_box_pack_start(GTK_BOX(side), scroll, TRUE, TRUE, 0);
        gtk_box_pack_start(GTK_BOX(root), side, FALSE, FALSE, 0);
        // Main area
        GtkWidget *main = vbox(0), *header = hbox(10); add_class(header, "header");
        badge = gtk_label_new(""); add_class(badge, "badge");
        title_label = label(L("全部设备", "All devices"), "title");
        gtk_label_set_line_wrap(GTK_LABEL(title_label), FALSE);
        gtk_label_set_ellipsize(GTK_LABEL(title_label), PANGO_ELLIPSIZE_END);
        more_button = icon_button("", "view-more-symbolic", "hbtn"); gtk_widget_set_tooltip_text(more_button, L("设备信息", "Device information")); g_signal_connect(more_button, "clicked", G_CALLBACK(on_more), NULL);
        gtk_box_pack_start(GTK_BOX(header), badge, FALSE, FALSE, 0);
        gtk_box_pack_start(GTK_BOX(header), title_label, TRUE, TRUE, 0);
        gtk_box_pack_start(GTK_BOX(header), more_button, FALSE, FALSE, 0);
        const char *icons[] = {"open-menu-symbolic", "avatar-default-symbolic", "preferences-system-notifications-symbolic"}, *kinds[] = {"menu", "account", "notice"};
        const char *tips[] = {L("菜单", "Menu"), L("账号", "Account"), L("通知", "Notifications")};
        for (int i = 0; i < 3; i++) { GtkWidget *b = icon_button("", icons[i], "hbtn"); gtk_widget_set_tooltip_text(b, tips[i]); g_signal_connect(b, "clicked", G_CALLBACK(popup), (gpointer)kinds[i]); gtk_box_pack_end(GTK_BOX(header), b, FALSE, FALSE, 0); }
        gtk_box_pack_start(GTK_BOX(main), header, FALSE, FALSE, 0);
        GtkWidget *overlay = gtk_overlay_new();
        stack = gtk_stack_new();
        gtk_stack_set_hhomogeneous(GTK_STACK(stack), FALSE);
        gtk_stack_set_vhomogeneous(GTK_STACK(stack), FALSE);
        gtk_stack_add_named(GTK_STACK(stack), build_welcome(), "welcome");
        gtk_stack_add_named(GTK_STACK(stack), build_login(), "login");
        gtk_stack_add_named(GTK_STACK(stack), build_device(), "device");
        gtk_stack_add_named(GTK_STACK(stack), build_all(), "all");
        gtk_stack_add_named(GTK_STACK(stack), build_assist(), "assist");
        gtk_stack_add_named(GTK_STACK(stack), build_favorite(), "favorite");
        gtk_container_add(GTK_CONTAINER(overlay), stack);
        toast = gtk_label_new(""); add_class(toast, "toast"); gtk_widget_set_halign(toast, GTK_ALIGN_CENTER); gtk_widget_set_valign(toast, GTK_ALIGN_START); gtk_widget_set_margin_top(toast, 30);
        gtk_overlay_add_overlay(GTK_OVERLAY(overlay), toast);
        gtk_box_pack_start(GTK_BOX(main), overlay, TRUE, TRUE, 0);
        gtk_box_pack_start(GTK_BOX(root), main, TRUE, TRUE, 0);
        gtk_container_add(GTK_CONTAINER(window), root);
        gtk_widget_show_all(window);
        gtk_widget_hide(badge); gtk_widget_hide(more_button); gtk_widget_hide(toast); gtk_widget_hide(my_section); gtk_widget_hide(all_box);
        gtk_stack_set_visible_child_name(GTK_STACK(stack), "welcome");
    }
    pthread_mutex_lock(&init_lock); init_state = ok ? 1 : -1; pthread_cond_signal(&init_cond); pthread_mutex_unlock(&init_lock);
    if (ok) gtk_main();
    atomic_store(&closed, 1);
    return NULL;
}

int uu_viewer_ui_start(void) {
    if (ui_started) return init_state == 1 ? 0 : -1;
    ui_started = 1;
    if (pthread_create(&ui_thread, NULL, run, NULL)) return -1;
    pthread_mutex_lock(&init_lock); while (!init_state) pthread_cond_wait(&init_cond, &init_lock); pthread_mutex_unlock(&init_lock);
    return init_state == 1 ? 0 : -1;
}
/// Lines of "id\tname\tplatform\tonline\tcurrent".
void uu_viewer_ui_set_devices(const char *tsv) {
    pthread_mutex_lock(&d_lock);
    /* A refresh (every 30 s) must keep the open device page usable: re-select by id, not reset. */
    char keep[sizeof devices[0].id] = "";
    if (selected >= 0 && selected < device_count) snprintf(keep, sizeof keep, "%s", devices[selected].id);
    device_count = 0;
    char *copy = strdup(tsv ? tsv : ""), *save = NULL;
    for (char *line = strtok_r(copy, "\n", &save); line && device_count < 64; line = strtok_r(NULL, "\n", &save)) {
        char *f[6] = {0}, *s2 = NULL; int n = 0;
        for (char *p = strtok_r(line, "\t", &s2); p && n < 6; p = strtok_r(NULL, "\t", &s2)) f[n++] = p;
        if (n < 5) continue;
        Device *d = &devices[device_count++];
        snprintf(d->id, sizeof d->id, "%s", f[0]); snprintf(d->name, sizeof d->name, "%s", f[1]);
        d->platform = atoi(f[2]); d->online = atoi(f[3]); d->current = atoi(f[4]);
        snprintf(d->thumb, sizeof d->thumb, "%s", n > 5 && f[5][0] == '/' ? f[5] : "");
    }
    free(copy);
    selected = -1;
    for (int i = 0; keep[0] && i < device_count; i++) if (!strcmp(devices[i].id, keep)) { selected = i; break; }
    pthread_mutex_unlock(&d_lock);
    if (init_state == 1) g_idle_add(apply_devices, NULL);
}
void uu_viewer_ui_set_login(int signed_in, const char *qr_png, const char *status, const char *user) {
    logged_in = signed_in;
    snprintf(qr_path, sizeof qr_path, "%s", qr_png ? qr_png : "");
    snprintf(status_text, sizeof status_text, "%s", status ? status : "");
    snprintf(user_text, sizeof user_text, "%s", user ? user : "");
    if (init_state == 1) g_idle_add(apply_login, NULL);
}
int uu_viewer_ui_take_command(char *out, size_t len) {
    pthread_mutex_lock(&q_lock);
    int has = q_len > 0;
    if (has) { snprintf(out, len, "%s", queue[q_head]); memset(queue[q_head], 0, sizeof queue[q_head]); q_head = (q_head + 1) % 16; q_len--; }
    pthread_mutex_unlock(&q_lock);
    return has;
}
int uu_viewer_ui_closed(void) { return atomic_load(&closed); }
static char toast_text[256];
static gboolean apply_toast(gpointer d) { (void)d; show_toast(toast_text); return G_SOURCE_REMOVE; }
void uu_viewer_ui_toast(const char *text) {
    snprintf(toast_text, sizeof toast_text, "%s", text ? text : "");
    if (init_state == 1) g_idle_add(apply_toast, NULL);
}

static int replace_result;
static gboolean confirm_replace(gpointer d) {
    (void)d;
    GtkWidget *dialog = gtk_message_dialog_new(GTK_WINDOW(window), GTK_DIALOG_MODAL | GTK_DIALOG_DESTROY_WITH_PARENT,
        GTK_MESSAGE_QUESTION, GTK_BUTTONS_NONE, L("打开后将断开当前与该设备的连接，继续吗？", "Opening this disconnects your current connection to this device. Continue?"));
    gtk_dialog_add_buttons(GTK_DIALOG(dialog), L("取消", "Cancel"), GTK_RESPONSE_CANCEL, L("继续", "Continue"), GTK_RESPONSE_OK, NULL);
    int accepted = gtk_dialog_run(GTK_DIALOG(dialog)) == GTK_RESPONSE_OK;
    gtk_widget_destroy(dialog);
    pthread_mutex_lock(&init_lock); replace_result = accepted; pthread_cond_signal(&init_cond); pthread_mutex_unlock(&init_lock);
    return G_SOURCE_REMOVE;
}
int uu_viewer_ui_confirm_replace(void) {
    pthread_mutex_lock(&init_lock); replace_result = -1; g_idle_add(confirm_replace, NULL);
    while (replace_result < 0 && !atomic_load(&closed)) {
        struct timespec until; clock_gettime(CLOCK_REALTIME, &until); until.tv_sec++;
        pthread_cond_timedwait(&init_cond, &init_lock, &until);
    }
    int result = replace_result; pthread_mutex_unlock(&init_lock); return result;
}
