// GTK3 shortcut exception configurator (visual key recorder, manual entry, preset templates,
// and removable chip lists for Remote-first blacklist & Local-first whitelist). Embedded in the
// launcher's Settings -> Keyboard tab and also available standalone via `uuremote-viewer shortcuts-ui`.
// Key names are displayed only inside this local window and never logged.
#include "viewer_shortcuts.h"
#include "i18n.h"
#include "ui_theme.h"
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { MOD_CTRL = 1, MOD_ALT = 2, MOD_SHIFT = 4, MOD_SUPER = 8 };
enum { REC_NONE = 0, REC_LOCAL = 1, REC_REMOTE = 2 };

static const char *SHORTCUT_CSS =
    ".shortcut-flow-frame { background-color: @uu_bg; border: 1px solid @uu_border; border-radius: 8px; padding: 8px 10px; }\n"
    ".shortcut-chip { background-color: @uu_tint; border: 1px solid @uu_border; border-radius: 8px; padding: 3px 4px 3px 10px; }\n"
    ".shortcut-chip label { font-family: monospace; font-size: 13px; color: @uu_fg; }\n"
    "button.chip-del { min-width: 22px; min-height: 22px; padding: 0 5px; border-radius: 6px; font-size: 14px; }\n"
    "button.recording { background-color: @uu_accent; color: @uu_accent_fg; border-color: @uu_accent; font-weight: 600; }\n"
    ".active-badge { background-color: @uu_tint; color: @uu_success; border-radius: 8px; padding: 3px 10px; font-size: 12px; font-weight: 600; }\n";

#define Q_CAP 32
static char cmd_queue[Q_CAP][256];
static int q_head, q_len;
static pthread_mutex_t q_lock = PTHREAD_MUTEX_INITIALIZER;

static pthread_mutex_t state_lock = PTHREAD_MUTEX_INITIALIZER;
static int cached_grab_keys;
static char *cached_local;
static char *cached_remote;

static GtkWindow *owner_window;
static GtkWidget *shortcuts_root;
static GtkWidget *mode_combo;
static gulong mode_handler;
static GtkWidget *feedback_label;
static guint feedback_timer;

typedef struct {
    int kind; // REC_LOCAL or REC_REMOTE
    GtkWidget *badge;
    GtkWidget *count_label;
    GtkWidget *record_btn;
    GtkWidget *entry;
    GtkWidget *preset_combo;
    GtkWidget *flow;
    GtkWidget *flow_scroll;
    GtkWidget *empty_label;
} SectionWidgets;

static SectionWidgets sec_local, sec_remote;
static int widgets_ready;
static int css_loaded;

static int rec_target = REC_NONE;
static unsigned rec_mods;
static GdkSeat *grabbed_seat;

// Standalone window state (`uuremote-viewer shortcuts-ui`)
static GtkWidget *standalone_win;
static atomic_int standalone_closed;
static atomic_int standalone_init;
static int standalone_started;
static pthread_mutex_t standalone_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t standalone_cond = PTHREAD_COND_INITIALIZER;

static int push_cmd(const char *cmd) {
    pthread_mutex_lock(&q_lock);
    int ok = q_len < Q_CAP;
    if (ok) {
        snprintf(cmd_queue[(q_head + q_len) % Q_CAP], sizeof cmd_queue[0], "%s", cmd);
        q_len++;
    }
    pthread_mutex_unlock(&q_lock);
    return ok;
}

int uu_shortcuts_ui_take_command(char *out, size_t len) {
    pthread_mutex_lock(&q_lock);
    int has = q_len > 0;
    if (has) {
        snprintf(out, len, "%s", cmd_queue[q_head]);
        memset(cmd_queue[q_head], 0, sizeof cmd_queue[0]);
        q_head = (q_head + 1) % Q_CAP;
        q_len--;
    }
    pthread_mutex_unlock(&q_lock);
    return has;
}

void uu_shortcuts_request_refresh(void) { push_cmd("refresh"); }

static void add_cls(GtkWidget *w, const char *cls) {
    gtk_style_context_add_class(gtk_widget_get_style_context(w), cls);
}
static void rm_cls(GtkWidget *w, const char *cls) {
    gtk_style_context_remove_class(gtk_widget_get_style_context(w), cls);
}
static GtkWidget *mk_hbox(int s) { return gtk_box_new(GTK_ORIENTATION_HORIZONTAL, s); }
static GtkWidget *mk_vbox(int s) { return gtk_box_new(GTK_ORIENTATION_VERTICAL, s); }
static GtkWidget *mk_label(const char *text, const char *cls) {
    GtkWidget *l = gtk_label_new(text);
    if (cls) add_cls(l, cls);
    gtk_label_set_xalign(GTK_LABEL(l), 0);
    gtk_label_set_line_wrap(GTK_LABEL(l), TRUE);
    return l;
}
static GtkWidget *mk_button(const char *text, const char *cls) {
    GtkWidget *b = gtk_button_new_with_label(text);
    if (cls) add_cls(b, cls);
    return b;
}

static gboolean hide_feedback(gpointer d) {
    (void)d;
    feedback_timer = 0;
    if (feedback_label) gtk_widget_hide(feedback_label);
    return G_SOURCE_REMOVE;
}

static void set_feedback_now(const char *text, int is_error) {
    if (!feedback_label) return;
    if (feedback_timer) { g_source_remove(feedback_timer); feedback_timer = 0; }
    if (!text || !text[0]) { gtk_widget_hide(feedback_label); return; }
    if (is_error) add_cls(feedback_label, "error"); else rm_cls(feedback_label, "error");
    gtk_label_set_text(GTK_LABEL(feedback_label), text);
    gtk_widget_show(feedback_label);
    feedback_timer = g_timeout_add(4500, hide_feedback, NULL);
}

typedef struct { char *text; int is_error; } FeedbackMsg;
static gboolean feedback_idle(gpointer data) {
    FeedbackMsg *m = data;
    set_feedback_now(m->text, m->is_error);
    g_free(m->text);
    g_free(m);
    return G_SOURCE_REMOVE;
}

void uu_shortcuts_ui_feedback(const char *text, int is_error) {
    FeedbackMsg *m = g_new0(FeedbackMsg, 1);
    m->text = g_strdup(text ? text : "");
    m->is_error = is_error;
    g_idle_add(feedback_idle, m);
}

static void update_record_button_label(SectionWidgets *sec) {
    if (!sec->record_btn) return;
    if (rec_target != sec->kind) {
        rm_cls(sec->record_btn, "recording");
        gtk_button_set_label(GTK_BUTTON(sec->record_btn), L("● 按键录入", "● Record key"));
        return;
    }
    add_cls(sec->record_btn, "recording");
    if (!rec_mods) {
        gtk_button_set_label(GTK_BUTTON(sec->record_btn), L("按下组合键… (Esc 取消)", "Press keys… (Esc)"));
        return;
    }
    char buf[96] = "";
    if (rec_mods & MOD_CTRL) g_strlcat(buf, "Ctrl+", sizeof buf);
    if (rec_mods & MOD_ALT) g_strlcat(buf, "Alt+", sizeof buf);
    if (rec_mods & MOD_SHIFT) g_strlcat(buf, "Shift+", sizeof buf);
    if (rec_mods & MOD_SUPER) g_strlcat(buf, "Super+", sizeof buf);
    g_strlcat(buf, "…", sizeof buf);
    gtk_button_set_label(GTK_BUTTON(sec->record_btn), buf);
}

void uu_shortcuts_cancel_recording(void) {
    if (grabbed_seat) {
        gdk_seat_ungrab(grabbed_seat);
        grabbed_seat = NULL;
    }
    if (rec_target != REC_NONE) {
        rec_target = REC_NONE;
        rec_mods = 0;
        update_record_button_label(&sec_local);
        update_record_button_label(&sec_remote);
    }
}

static void start_recording(SectionWidgets *sec) {
    if (rec_target == sec->kind) {
        uu_shortcuts_cancel_recording();
        set_feedback_now(L("已取消录入", "Recording canceled"), 0);
        return;
    }
    uu_shortcuts_cancel_recording();
    rec_target = sec->kind;
    rec_mods = 0;
    update_record_button_label(&sec_local);
    update_record_button_label(&sec_remote);
    gtk_widget_grab_focus(sec->record_btn);

    GtkWidget *top = owner_window ? GTK_WIDGET(owner_window) : gtk_widget_get_toplevel(sec->record_btn);
    GdkWindow *gdk_win = top ? gtk_widget_get_window(top) : NULL;
    if (gdk_win) {
        GdkDisplay *display = gdk_window_get_display(gdk_win);
        GdkSeat *seat = display ? gdk_display_get_default_seat(display) : NULL;
        GdkEvent *ev = gtk_get_current_event();
        if (seat && gdk_seat_grab(seat, gdk_win, GDK_SEAT_CAPABILITY_KEYBOARD, FALSE, NULL, ev, NULL, NULL) == GDK_GRAB_SUCCESS)
            grabbed_seat = seat;
        if (ev) gdk_event_free(ev);
    }
    set_feedback_now(L("正在录入：请直接按下组合键（单按 Esc 取消；若被系统拦截可右侧手动输入）",
                       "Recording: press the shortcut now (Esc alone cancels; or type manually on the right)"), 0);
}

static unsigned mods_from_gdk_state(GdkModifierType state) {
    unsigned mods = 0;
    if (state & GDK_CONTROL_MASK) mods |= MOD_CTRL;
    // Note: in XKB `symbols/pc`, Alt (Mod1) also activates virtual Meta; Super is Mod4 / GDK_SUPER_MASK.
    if (state & (GDK_MOD1_MASK | GDK_MOD5_MASK)) mods |= MOD_ALT;
    if (state & GDK_SHIFT_MASK) mods |= MOD_SHIFT;
    if (state & (GDK_SUPER_MASK | GDK_MOD4_MASK)) mods |= MOD_SUPER;
    return mods;
}

static unsigned mod_from_key(guint16 hw_keycode, guint kv) {
    // Disambiguate physical Alt (<LALT>=64, <RALT>=108) vs Super (<LWIN>=133, <RWIN>=134),
    // because Shift+Alt yields GDK_KEY_Meta_L in standard XKB layouts.
    if (hw_keycode == 64 || hw_keycode == 108) {
        if (kv == GDK_KEY_Alt_L || kv == GDK_KEY_Alt_R || kv == GDK_KEY_Meta_L || kv == GDK_KEY_Meta_R ||
            kv == GDK_KEY_ISO_Level3_Shift || kv == GDK_KEY_Mode_switch)
            return MOD_ALT;
    }
    if (hw_keycode == 133 || hw_keycode == 134) {
        if (kv == GDK_KEY_Super_L || kv == GDK_KEY_Super_R || kv == GDK_KEY_Meta_L || kv == GDK_KEY_Meta_R ||
            kv == GDK_KEY_Hyper_L || kv == GDK_KEY_Hyper_R)
            return MOD_SUPER;
    }
    switch (kv) {
        case GDK_KEY_Control_L: case GDK_KEY_Control_R: return MOD_CTRL;
        case GDK_KEY_Shift_L: case GDK_KEY_Shift_R: case GDK_KEY_Shift_Lock: return MOD_SHIFT;
        case GDK_KEY_Alt_L: case GDK_KEY_Alt_R: case GDK_KEY_ISO_Level3_Shift: case GDK_KEY_Mode_switch: return MOD_ALT;
        case GDK_KEY_Super_L: case GDK_KEY_Super_R: case GDK_KEY_Hyper_L: case GDK_KEY_Hyper_R:
        case GDK_KEY_Meta_L: case GDK_KEY_Meta_R: return MOD_SUPER;
        default: return 0;
    }
}

static guint unshifted_keyval(GdkEventKey *e) {
    GdkDisplay *display = e->window ? gdk_window_get_display(e->window) : gdk_display_get_default();
    GdkKeymap *keymap = display ? gdk_keymap_get_for_display(display) : NULL;
    guint base_kv = 0;
    if (keymap && gdk_keymap_translate_keyboard_state(keymap, e->hardware_keycode, 0, e->group, &base_kv, NULL, NULL, NULL) && base_kv)
        return base_kv;
    return e->keyval;
}

gboolean uu_shortcuts_handle_key_press(GdkEventKey *e) {
    if (rec_target == REC_NONE) return FALSE;
    if (!shortcuts_root || !gtk_widget_get_mapped(shortcuts_root)) {
        uu_shortcuts_cancel_recording();
        return FALSE;
    }
    GdkDisplay *display = e->window ? gdk_window_get_display(e->window) : gdk_display_get_default();
    GdkModifierType state = e->state;
    if (display) gdk_keymap_add_virtual_modifiers(gdk_keymap_get_for_display(display), &state);
    unsigned mods = mods_from_gdk_state(state);
    guint base_kv = unshifted_keyval(e);
    unsigned own_mod = mod_from_key(e->hardware_keycode, base_kv);
    if (!own_mod) own_mod = mod_from_key(e->hardware_keycode, e->keyval);

    if (own_mod) {
        rec_mods = mods | own_mod;
        update_record_button_label(rec_target == REC_LOCAL ? &sec_local : &sec_remote);
        return TRUE;
    }
    if (mods == 0 && (base_kv == GDK_KEY_Escape || e->keyval == GDK_KEY_Escape)) {
        uu_shortcuts_cancel_recording();
        set_feedback_now(L("已取消录入", "Recording canceled"), 0);
        return TRUE;
    }
    int target = rec_target;
    uu_shortcuts_cancel_recording();

    const char *raw_name = gdk_keyval_name(gdk_keyval_to_lower(base_kv));
    char safe_name[64] = "";
    if (raw_name) {
        size_t j = 0;
        for (size_t i = 0; raw_name[i] && j + 1 < sizeof safe_name; i++) {
            char ch = raw_name[i];
            if (ch != '\t' && ch != '\n' && ch != '\r') safe_name[j++] = ch;
        }
        safe_name[j] = '\0';
    }
    char cmd[256];
    snprintf(cmd, sizeof cmd, "record\t%s\t%u\t%u\t%s",
             target == REC_LOCAL ? "local" : "remote",
             (unsigned)e->hardware_keycode, mods, safe_name);
    push_cmd(cmd);
    memset(cmd, 0, sizeof cmd);
    return TRUE;
}

gboolean uu_shortcuts_handle_key_release(GdkEventKey *e) {
    if (rec_target == REC_NONE) return FALSE;
    if (!shortcuts_root || !gtk_widget_get_mapped(shortcuts_root)) {
        uu_shortcuts_cancel_recording();
        return FALSE;
    }
    GdkDisplay *display = e->window ? gdk_window_get_display(e->window) : gdk_display_get_default();
    GdkModifierType state = e->state;
    if (display) gdk_keymap_add_virtual_modifiers(gdk_keymap_get_for_display(display), &state);
    guint base_kv = unshifted_keyval(e);
    unsigned own_mod = mod_from_key(e->hardware_keycode, base_kv);
    if (!own_mod) own_mod = mod_from_key(e->hardware_keycode, e->keyval);
    rec_mods = mods_from_gdk_state(state) & ~own_mod;
    update_record_button_label(rec_target == REC_LOCAL ? &sec_local : &sec_remote);
    return TRUE;
}

static void on_mode_changed(GtkComboBox *c, gpointer d) {
    (void)d;
    uu_shortcuts_cancel_recording();
    int active = gtk_combo_box_get_active(c);
    if (active == 0) push_cmd("mode\tlocal");
    else if (active == 1) push_cmd("mode\tremote");
}

static void on_record_clicked(GtkButton *b, gpointer data) {
    (void)b;
    start_recording((SectionWidgets *)data);
}

static void submit_manual(SectionWidgets *sec) {
    uu_shortcuts_cancel_recording();
    const char *raw = gtk_entry_get_text(GTK_ENTRY(sec->entry));
    if (!raw || !raw[0]) {
        set_feedback_now(L("请先输入快捷键（如 Super+1）或点击左侧「按键录入」",
                           "Enter a shortcut (e.g. Super+1) or click Record key"), 1);
        return;
    }
    if (strpbrk(raw, "\t\r\n")) {
        set_feedback_now(L("快捷键不能包含换行或制表符", "Shortcut cannot contain tabs or line breaks"), 1);
        return;
    }
    char cmd[256];
    int n = snprintf(cmd, sizeof cmd, "add\t%s\t%s", sec->kind == REC_LOCAL ? "local" : "remote", raw);
    if (n < 0 || (size_t)n >= sizeof cmd) {
        set_feedback_now(L("快捷键文本过长", "Shortcut text is too long"), 1);
        return;
    }
    if (push_cmd(cmd)) gtk_entry_set_text(GTK_ENTRY(sec->entry), "");
    memset(cmd, 0, sizeof cmd);
}

static gboolean on_entry_focus_in(GtkWidget *w, GdkEventFocus *e, gpointer d) {
    (void)w; (void)e; (void)d;
    uu_shortcuts_cancel_recording();
    return FALSE;
}
static void on_manual_add(GtkButton *b, gpointer data) { (void)b; submit_manual((SectionWidgets *)data); }
static void on_manual_activate(GtkEntry *e, gpointer data) { (void)e; submit_manual((SectionWidgets *)data); }

static void on_apply_preset(GtkButton *b, gpointer data) {
    (void)b;
    uu_shortcuts_cancel_recording();
    SectionWidgets *sec = data;
    const char *id = gtk_combo_box_get_active_id(GTK_COMBO_BOX(sec->preset_combo));
    if (!id || !id[0]) return;
    char cmd[128];
    snprintf(cmd, sizeof cmd, "preset\t%s", id);
    push_cmd(cmd);
}

static void on_clear_list(GtkButton *b, gpointer data) {
    (void)b;
    uu_shortcuts_cancel_recording();
    SectionWidgets *sec = data;
    push_cmd(sec->kind == REC_LOCAL ? "clear\tlocal" : "clear\tremote");
}

static void on_remove_chip(GtkButton *b, gpointer data) {
    (void)data;
    uu_shortcuts_cancel_recording();
    const char *kind = g_object_get_data(G_OBJECT(b), "uu-kind");
    const char *chord = g_object_get_data(G_OBJECT(b), "uu-chord");
    if (!kind || !chord) return;
    char cmd[256];
    int n = snprintf(cmd, sizeof cmd, "remove\t%s\t%s", kind, chord);
    if (n > 0 && (size_t)n < sizeof cmd) push_cmd(cmd);
    memset(cmd, 0, sizeof cmd);
}

static void destroy_child(GtkWidget *w, gpointer d) { (void)d; gtk_widget_destroy(w); }

static void populate_section(SectionWidgets *sec, const char *lines, int is_active) {
    if (!sec->flow) return;
    gtk_widget_set_visible(sec->badge, is_active);
    gtk_container_foreach(GTK_CONTAINER(sec->flow), destroy_child, NULL);

    int count = 0;
    const char *kind_str = sec->kind == REC_LOCAL ? "local" : "remote";
    if (lines && lines[0]) {
        char **items = g_strsplit(lines, "\n", -1);
        for (char **p = items; *p; p++) {
            if (!(*p)[0]) continue;
            count++;
            GtkWidget *chip = mk_hbox(4);
            add_cls(chip, "shortcut-chip");
            GtkWidget *lbl = gtk_label_new(*p);
            GtkWidget *del = mk_button("×", "flat");
            add_cls(del, "chip-del");
            gtk_widget_set_tooltip_text(del, L("移除", "Remove"));
            atk_object_set_name(gtk_widget_get_accessible(del), L("移除快捷键", "Remove shortcut"));
            g_object_set_data(G_OBJECT(del), "uu-kind", (gpointer)kind_str);
            g_object_set_data_full(G_OBJECT(del), "uu-chord", g_strdup(*p), g_free);
            g_signal_connect(del, "clicked", G_CALLBACK(on_remove_chip), NULL);
            gtk_box_pack_start(GTK_BOX(chip), lbl, FALSE, FALSE, 0);
            gtk_box_pack_start(GTK_BOX(chip), del, FALSE, FALSE, 0);
            gtk_widget_show_all(chip);
            gtk_container_add(GTK_CONTAINER(sec->flow), chip);
            GtkWidget *parent = gtk_widget_get_parent(chip);
            if (parent) {
                gtk_widget_set_can_focus(parent, FALSE);
                gtk_widget_show(parent);
            }
        }
        g_strfreev(items);
    }
    char cnt_buf[64];
    snprintf(cnt_buf, sizeof cnt_buf, L("共 %d 项", "%d configured"), count);
    gtk_label_set_text(GTK_LABEL(sec->count_label), cnt_buf);
    gtk_widget_set_visible(sec->empty_label, count == 0);
    gtk_widget_set_visible(sec->flow_scroll, count > 0);
}

static void apply_cached_state(void) {
    if (!widgets_ready) return;
    pthread_mutex_lock(&state_lock);
    int grab = cached_grab_keys;
    char *loc = g_strdup(cached_local ? cached_local : "");
    char *rem = g_strdup(cached_remote ? cached_remote : "");
    pthread_mutex_unlock(&state_lock);

    g_signal_handler_block(mode_combo, mode_handler);
    gtk_combo_box_set_active(GTK_COMBO_BOX(mode_combo), grab ? 1 : 0);
    g_signal_handler_unblock(mode_combo, mode_handler);

    populate_section(&sec_local, loc, grab != 0);
    populate_section(&sec_remote, rem, grab == 0);
    g_free(loc);
    g_free(rem);
}

static gboolean apply_state_idle(gpointer d) {
    (void)d;
    apply_cached_state();
    return G_SOURCE_REMOVE;
}

void uu_shortcuts_ui_set_state(int grab_keys, const char *local_lines, const char *remote_lines) {
    pthread_mutex_lock(&state_lock);
    cached_grab_keys = grab_keys != 0;
    g_free(cached_local);
    g_free(cached_remote);
    cached_local = g_strdup(local_lines ? local_lines : "");
    cached_remote = g_strdup(remote_lines ? remote_lines : "");
    pthread_mutex_unlock(&state_lock);
    g_idle_add(apply_state_idle, NULL);
}

static GtkWidget *build_section_card(
    SectionWidgets *sec,
    int kind,
    const char *title,
    const char *desc,
    const char *placeholder,
    const char *empty_hint,
    const char *const *preset_ids,
    const char *const *preset_names,
    int preset_count
) {
    sec->kind = kind;
    GtkWidget *card = mk_vbox(10);
    add_cls(card, "card");

    GtkWidget *head = mk_hbox(8);
    gtk_box_pack_start(GTK_BOX(head), mk_label(title, "group"), FALSE, FALSE, 0);
    sec->badge = gtk_label_new(L("当前模式生效", "Active mode"));
    add_cls(sec->badge, "active-badge");
    gtk_widget_set_no_show_all(sec->badge, TRUE);
    gtk_box_pack_start(GTK_BOX(head), sec->badge, FALSE, FALSE, 0);
    sec->count_label = mk_label("", "note");
    gtk_box_pack_end(GTK_BOX(head), sec->count_label, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(card), head, FALSE, FALSE, 0);

    gtk_box_pack_start(GTK_BOX(card), mk_label(desc, "hint"), FALSE, FALSE, 0);

    // Input row: visual key recorder + manual entry + Add button
    GtkWidget *input_row = mk_hbox(8);
    sec->record_btn = mk_button(L("● 按键录入", "● Record key"), NULL);
    g_signal_connect(sec->record_btn, "clicked", G_CALLBACK(on_record_clicked), sec);
    gtk_box_pack_start(GTK_BOX(input_row), sec->record_btn, FALSE, FALSE, 0);

    sec->entry = gtk_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(sec->entry), placeholder);
    gtk_entry_set_max_length(GTK_ENTRY(sec->entry), 64);
    g_signal_connect(sec->entry, "focus-in-event", G_CALLBACK(on_entry_focus_in), NULL);
    g_signal_connect(sec->entry, "activate", G_CALLBACK(on_manual_activate), sec);
    gtk_box_pack_start(GTK_BOX(input_row), sec->entry, TRUE, TRUE, 0);

    GtkWidget *add_btn = mk_button(L("添加", "Add"), NULL);
    g_signal_connect(add_btn, "clicked", G_CALLBACK(on_manual_add), sec);
    gtk_box_pack_start(GTK_BOX(input_row), add_btn, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(card), input_row, FALSE, FALSE, 0);

    // Preset template row: template selector + Apply preset + Clear
    GtkWidget *preset_row = mk_hbox(8);
    gtk_box_pack_start(GTK_BOX(preset_row), mk_label(L("预设模板", "Preset"), "note"), FALSE, FALSE, 0);
    sec->preset_combo = gtk_combo_box_text_new();
    for (int i = 0; i < preset_count; i++)
        gtk_combo_box_text_append(GTK_COMBO_BOX_TEXT(sec->preset_combo), preset_ids[i], preset_names[i]);
    gtk_combo_box_set_active(GTK_COMBO_BOX(sec->preset_combo), 0);
    gtk_widget_set_hexpand(sec->preset_combo, TRUE);
    gtk_box_pack_start(GTK_BOX(preset_row), sec->preset_combo, TRUE, TRUE, 0);

    GtkWidget *apply_btn = mk_button(L("应用预设", "Apply preset"), NULL);
    g_signal_connect(apply_btn, "clicked", G_CALLBACK(on_apply_preset), sec);
    gtk_box_pack_start(GTK_BOX(preset_row), apply_btn, FALSE, FALSE, 0);

    GtkWidget *clear_btn = mk_button(L("清空", "Clear"), NULL);
    g_signal_connect(clear_btn, "clicked", G_CALLBACK(on_clear_list), sec);
    gtk_box_pack_start(GTK_BOX(preset_row), clear_btn, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(card), preset_row, FALSE, FALSE, 0);

    // Chip container
    GtkWidget *frame_box = mk_vbox(0);
    add_cls(frame_box, "shortcut-flow-frame");

    sec->empty_label = mk_label(empty_hint, "note");
    gtk_widget_set_no_show_all(sec->empty_label, TRUE);
    gtk_box_pack_start(GTK_BOX(frame_box), sec->empty_label, FALSE, FALSE, 0);

    sec->flow = gtk_flow_box_new();
    gtk_flow_box_set_selection_mode(GTK_FLOW_BOX(sec->flow), GTK_SELECTION_NONE);
    gtk_flow_box_set_max_children_per_line(GTK_FLOW_BOX(sec->flow), 12);
    gtk_flow_box_set_row_spacing(GTK_FLOW_BOX(sec->flow), 6);
    gtk_flow_box_set_column_spacing(GTK_FLOW_BOX(sec->flow), 6);
    gtk_flow_box_set_homogeneous(GTK_FLOW_BOX(sec->flow), FALSE);

    sec->flow_scroll = gtk_scrolled_window_new(NULL, NULL);
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(sec->flow_scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(sec->flow_scroll), 110);
    gtk_widget_set_size_request(sec->flow_scroll, -1, 140);
    gtk_container_add(GTK_CONTAINER(sec->flow_scroll), sec->flow);
    gtk_widget_show_all(sec->flow_scroll);
    gtk_widget_hide(sec->flow_scroll);
    gtk_widget_set_no_show_all(sec->flow_scroll, TRUE);
    gtk_box_pack_start(GTK_BOX(frame_box), sec->flow_scroll, FALSE, FALSE, 0);

    gtk_box_pack_start(GTK_BOX(card), frame_box, FALSE, FALSE, 0);
    return card;
}

static gboolean on_owner_key_release(GtkWidget *w, GdkEventKey *e, gpointer d) {
    (void)w; (void)d;
    return uu_shortcuts_handle_key_release(e);
}
static gboolean on_owner_focus_out(GtkWidget *w, GdkEventFocus *e, gpointer d) {
    (void)w; (void)e; (void)d;
    uu_shortcuts_cancel_recording();
    return FALSE;
}
static void on_widget_unmap(GtkWidget *w, gpointer d) {
    (void)w; (void)d;
    uu_shortcuts_cancel_recording();
}
static void on_shortcuts_destroy(GtkWidget *w, gpointer d) {
    (void)d;
    uu_shortcuts_cancel_recording();
    if (feedback_timer) { g_source_remove(feedback_timer); feedback_timer = 0; }
    if (shortcuts_root == w) {
        shortcuts_root = NULL;
        widgets_ready = 0;
        mode_combo = NULL;
        feedback_label = NULL;
        memset(&sec_local, 0, sizeof sec_local);
        memset(&sec_remote, 0, sizeof sec_remote);
    }
}

GtkWidget *uu_shortcuts_settings_widget(GtkWindow *owner) {
    if (!css_loaded) {
        uu_theme_load_css(SHORTCUT_CSS);
        css_loaded = 1;
    }
    owner_window = owner;
    if (owner) {
        g_signal_connect(owner, "key-release-event", G_CALLBACK(on_owner_key_release), NULL);
        g_signal_connect(owner, "focus-out-event", G_CALLBACK(on_owner_focus_out), NULL);
        g_signal_connect(owner, "unmap", G_CALLBACK(on_widget_unmap), NULL);
    }

    GtkWidget *box = mk_vbox(14);
    shortcuts_root = box;
    g_signal_connect(box, "unmap", G_CALLBACK(on_widget_unmap), NULL);
    g_signal_connect(box, "hide", G_CALLBACK(on_widget_unmap), NULL);
    g_signal_connect(box, "destroy", G_CALLBACK(on_shortcuts_destroy), NULL);

    // Card 1: default keyboard priority mode
    GtkWidget *mode_card = mk_vbox(8);
    add_cls(mode_card, "card");
    GtkWidget *mode_row = mk_hbox(12);
    GtkWidget *mode_text = mk_vbox(2);
    gtk_box_pack_start(GTK_BOX(mode_text), mk_label(L("键盘处理模式", "Keyboard handling mode"), "group"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(mode_text), mk_label(
        L("远控窗口内可随时按 Ctrl+Alt+K 切换；此处修改与黑白名单保存后对已打开的远控窗口即时生效。",
          "Press Ctrl+Alt+K in a remote window to toggle anytime; changes here apply immediately to open remote windows."),
        "hint"), FALSE, FALSE, 0);
    mode_combo = gtk_combo_box_text_new();
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(mode_combo), L("本地优先（保留本机系统快捷键）", "Local first (keep local shortcuts)"));
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(mode_combo), L("远端优先（发送系统快捷键）", "Remote first (send system shortcuts)"));
    gtk_combo_box_set_active(GTK_COMBO_BOX(mode_combo), 0);
    gtk_widget_set_valign(mode_combo, GTK_ALIGN_CENTER);
    atk_object_set_name(gtk_widget_get_accessible(mode_combo), L("键盘处理模式", "Keyboard handling mode"));
    mode_handler = g_signal_connect(mode_combo, "changed", G_CALLBACK(on_mode_changed), NULL);
    gtk_box_pack_start(GTK_BOX(mode_row), mode_text, TRUE, TRUE, 0);
    gtk_box_pack_end(GTK_BOX(mode_row), mode_combo, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(mode_card), mode_row, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), mode_card, FALSE, FALSE, 0);

    // Inline feedback banner
    feedback_label = mk_label("", "status");
    gtk_widget_set_no_show_all(feedback_label, TRUE);
    gtk_box_pack_start(GTK_BOX(box), feedback_label, FALSE, FALSE, 0);

    // Card 2: Remote-first local blacklist
    const char *local_preset_ids[] = { "omarchy-mac" };
    const char *local_preset_names[] = {
        L("Omarchy 远控 Mac 推荐（工作区/菜单/锁屏/截图/媒体，避让常用 Cmd）",
          "Omarchy for remote Mac (workspaces, menus, lock, capture, media)")
    };
    GtkWidget *blacklist_card = build_section_card(
        &sec_local,
        REC_LOCAL,
        L("远端优先 · 本机保留黑名单", "Remote-first · Keep local (blacklist)"),
        L("「远端优先」下系统快捷键默认发往被控端；以下列表中的快捷键会排除并留在本机执行。",
          "In Remote-first mode, system shortcuts go to the remote host except those listed here, which stay on this desktop."),
        L("手动输入，如 Super+1、Alt+Super+Space、VolumeUp", "Or type e.g. Super+1, Alt+Super+Space, VolumeUp"),
        L("暂无黑名单快捷键（所有系统快捷键均发往远端）", "No blacklisted shortcuts (all system shortcuts go to the remote host)"),
        local_preset_ids,
        local_preset_names,
        1
    );
    gtk_box_pack_start(GTK_BOX(box), blacklist_card, FALSE, FALSE, 0);

    // Card 3: Local-first remote whitelist
    const char *remote_preset_ids[] = { "remote-switch", "remote-mac-cmd" };
    const char *remote_preset_names[] = {
        L("常用远端切窗（Super+Tab / Alt+Tab / Super+Space 等）",
          "Common remote switching (Super+Tab, Alt+Tab, Super+Space, …)"),
        L("远控 Mac 常用 Cmd 快捷键（Cmd+Tab/Space/C/V/X/A/Z/S/F/W/T…）",
          "Common Mac Cmd shortcuts (Cmd+Tab/Space/C/V/X/A/Z/S/F/W/T…)")
    };
    GtkWidget *whitelist_card = build_section_card(
        &sec_remote,
        REC_REMOTE,
        L("本地优先 · 发往远端白名单", "Local-first · Send to remote (whitelist)"),
        L("「本地优先」下系统快捷键默认留在本机；以下白名单中的快捷键会被捕获并发送到被控端。",
          "In Local-first mode, system shortcuts stay local except those whitelisted here, which are sent to the remote host."),
        L("手动输入，如 Super+Tab 或 Alt+Tab", "Or type e.g. Super+Tab, Alt+Tab"),
        L("暂无白名单快捷键（不启用全局快捷键捕获）", "No whitelisted shortcuts (global shortcut capture stays off)"),
        remote_preset_ids,
        remote_preset_names,
        2
    );
    gtk_box_pack_start(GTK_BOX(box), whitelist_card, FALSE, FALSE, 0);

    widgets_ready = 1;
    apply_cached_state();
    return box;
}

// ---- Standalone window (`uuremote-viewer shortcuts-ui`) ----

static gboolean on_standalone_key_press(GtkWidget *w, GdkEventKey *e, gpointer d) {
    (void)d;
    if (uu_shortcuts_handle_key_press(e)) return TRUE;
    GdkModifierType mods = e->state & gtk_accelerator_get_default_mod_mask();
    if (e->keyval == GDK_KEY_Escape && mods == 0) {
        gtk_widget_destroy(w);
        return TRUE;
    }
    return FALSE;
}

static void on_standalone_destroy(GtkWidget *w, gpointer d) {
    (void)w; (void)d;
    uu_shortcuts_cancel_recording();
    standalone_win = NULL;
    atomic_store(&standalone_closed, 1);
    gtk_main_quit();
}

static void *standalone_thread(void *arg) {
    (void)arg;
    int ok = gtk_init_check(NULL, NULL);
    if (ok) {
        gtk_window_set_default_icon_name("uu-remote-linux");
        uu_theme_init();
        standalone_win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
        const char *title = L("快捷键黑白名单配置", "Shortcut exception lists");
        gtk_window_set_title(GTK_WINDOW(standalone_win), title);
        gtk_window_set_default_size(GTK_WINDOW(standalone_win), 700, 680);
        GtkWidget *bar = gtk_header_bar_new();
        gtk_header_bar_set_title(GTK_HEADER_BAR(bar), title);
        gtk_header_bar_set_show_close_button(GTK_HEADER_BAR(bar), TRUE);
        gtk_window_set_titlebar(GTK_WINDOW(standalone_win), bar);

        g_signal_connect(standalone_win, "key-press-event", G_CALLBACK(on_standalone_key_press), NULL);
        g_signal_connect(standalone_win, "destroy", G_CALLBACK(on_standalone_destroy), NULL);

        GtkWidget *scroll = gtk_scrolled_window_new(NULL, NULL);
        gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
        gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(scroll), 0);
        GtkWidget *page = mk_vbox(14);
        gtk_container_set_border_width(GTK_CONTAINER(page), 22);
        gtk_box_pack_start(GTK_BOX(page), uu_shortcuts_settings_widget(GTK_WINDOW(standalone_win)), FALSE, FALSE, 0);
        gtk_container_add(GTK_CONTAINER(scroll), page);
        gtk_container_add(GTK_CONTAINER(standalone_win), scroll);
        gtk_widget_show_all(standalone_win);
        apply_cached_state();
    }
    pthread_mutex_lock(&standalone_lock);
    atomic_store(&standalone_init, ok ? 1 : -1);
    pthread_cond_signal(&standalone_cond);
    pthread_mutex_unlock(&standalone_lock);
    if (ok) gtk_main();
    atomic_store(&standalone_closed, 1);
    return NULL;
}

int uu_shortcuts_window_start(void) {
    if (standalone_started) return atomic_load(&standalone_init) == 1 ? 0 : -1;
    standalone_started = 1;
    atomic_store(&standalone_closed, 0);
    pthread_t t;
    if (pthread_create(&t, NULL, standalone_thread, NULL) != 0) return -1;
    pthread_detach(t);
    pthread_mutex_lock(&standalone_lock);
    while (!atomic_load(&standalone_init)) pthread_cond_wait(&standalone_cond, &standalone_lock);
    int res = atomic_load(&standalone_init);
    pthread_mutex_unlock(&standalone_lock);
    return res == 1 ? 0 : -1;
}

static gboolean present_standalone_idle(gpointer d) {
    (void)d;
    if (standalone_win && !atomic_load(&standalone_closed))
        gtk_window_present(GTK_WINDOW(standalone_win));
    return G_SOURCE_REMOVE;
}

void uu_shortcuts_window_present(void) {
    if (standalone_started && atomic_load(&standalone_init) == 1 && !atomic_load(&standalone_closed))
        g_idle_add(present_standalone_idle, NULL);
}

int uu_shortcuts_window_closed(void) {
    return atomic_load(&standalone_closed);
}
