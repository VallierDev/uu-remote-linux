#ifndef UU_VIEWER_SHORTCUTS_H
#define UU_VIEWER_SHORTCUTS_H

#include <gtk/gtk.h>
#include <stddef.h>

GtkWidget *uu_shortcuts_settings_widget(GtkWindow *owner);
gboolean uu_shortcuts_handle_key_press(GdkEventKey *e);
gboolean uu_shortcuts_handle_key_release(GdkEventKey *e);
void uu_shortcuts_cancel_recording(void);
void uu_shortcuts_request_refresh(void);

void uu_shortcuts_ui_set_state(int grab_keys, const char *local_lines, const char *remote_lines);
void uu_shortcuts_ui_feedback(const char *text, int is_error);
int uu_shortcuts_ui_take_command(char *out, size_t len);

int uu_shortcuts_window_start(void);
void uu_shortcuts_window_present(void);
int uu_shortcuts_window_closed(void);

#endif
