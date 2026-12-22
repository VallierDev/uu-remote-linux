/* Run against an isolated synthetic Xvfb display, not the real desktop.
 * Exercises the same XDamage/XFixes/copy path without requiring DRI3 on Xvfb.
 * cc tests/dri3_dirty_region.c -o test -lX11-xcb -lX11 -lxcb -lxcb-dri3 -lxcb-damage -lxcb-xfixes -lgbm
 */
#include <assert.h>
#include "../c_engine/dri3_capture.c"

static void sync_x(xcb_connection_t *c) {
    xcb_get_input_focus_reply_t *r=xcb_get_input_focus_reply(c,xcb_get_input_focus(c),NULL);
    assert(r); free(r);
}
static void paint(xcb_connection_t *c, xcb_drawable_t root, xcb_gcontext_t gc, uint32_t color, xcb_rectangle_t r) {
    xcb_change_gc(c,gc,XCB_GC_FOREGROUND,&color);
    xcb_poly_fill_rectangle(c,root,gc,1,&r);
}
static void equal_snapshot(Dri3Capture *cap) {
    xcb_get_image_reply_t *a=xcb_get_image_reply(cap->conn,xcb_get_image(cap->conn,XCB_IMAGE_FORMAT_Z_PIXMAP,
        cap->screen->root,0,0,cap->width,cap->height,UINT32_MAX),NULL);
    xcb_get_image_reply_t *b=xcb_get_image_reply(cap->conn,xcb_get_image(cap->conn,XCB_IMAGE_FORMAT_Z_PIXMAP,
        cap->pix,0,0,cap->width,cap->height,UINT32_MAX),NULL);
    assert(a && b);
    int len=xcb_get_image_data_length(a);
    assert(len==xcb_get_image_data_length(b) && !memcmp(xcb_get_image_data(a),xcb_get_image_data(b),len));
    free(a); free(b);
}
int main(void) {
    const char *display=getenv("UU_TEST_DISPLAY");
    assert(display && *display && "must explicitly specify a synthetic Xvfb display");
    int screen_num;
    xcb_connection_t *c=xcb_connect(display,&screen_num);
    xcb_screen_t *screen=xcb_setup_roots_iterator(xcb_get_setup(c)).data;
    assert(!xcb_connection_has_error(c) && screen && screen->width_in_pixels==320 && screen->height_in_pixels==240);
    xcb_drawable_t root=screen->root;
    xcb_gcontext_t gc=xcb_generate_id(c);
    uint32_t gc_mode=XCB_SUBWINDOW_MODE_INCLUDE_INFERIORS;
    xcb_create_gc(c,gc,root,XCB_GC_SUBWINDOW_MODE,&gc_mode);
    Dri3Capture cap={.conn=c,.screen=screen,.width=320,.height=240,.gc=gc};
    cap.pix=xcb_generate_id(c);
    xcb_create_pixmap(c,screen->root_depth,cap.pix,root,320,240);
    const xcb_query_extension_reply_t *damage_info=xcb_get_extension_data(c,&xcb_damage_id);
    assert(damage_info && damage_info->present);
    cap.damage_event_code=damage_info->first_event;
    xcb_damage_query_version_reply_t *dv=xcb_damage_query_version_reply(c,xcb_damage_query_version(c,1,1),NULL);
    xcb_xfixes_query_version_reply_t *fv=xcb_xfixes_query_version_reply(c,xcb_xfixes_query_version(c,2,0),NULL);
    assert(dv && fv); free(dv); free(fv);
    cap.damage=xcb_generate_id(c);
    xcb_damage_create(c,cap.damage,root,XCB_DAMAGE_REPORT_LEVEL_NON_EMPTY);
    cap.damage_region=xcb_generate_id(c);
    xcb_xfixes_create_region(c,cap.damage_region,0,NULL);
    paint(c,root,gc,0x123456,(xcb_rectangle_t){0,0,320,240});
    sync_x(c);
    uint64_t px=0, partial_total=0;
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    // Clear the initial notification, preserve any pending damage thereafter.
    while (dri3_capture_wait_damage(&cap,0)>0) {}
    for (int i=0;i<40;i++) {
        paint(c,root,gc,0xffffff,(xcb_rectangle_t){12+i,25,16,12});
        sync_x(c);
        assert(dri3_capture_wait_damage(&cap,100)>0);
        // A second, disjoint region arrives while the first notification is
        // outstanding. Both must be copied despite one NON_EMPTY event.
        paint(c,root,gc,0x888888,(xcb_rectangle_t){220-i,150,8,10});
        sync_x(c);
        assert(dri3_capture_blit(&cap,0,&px)==0 && px==16*12+8*10);
        partial_total+=px;
        equal_snapshot(&cap);
    }
    paint(c,root,gc,0x000000,(xcb_rectangle_t){0,0,320,200});
    sync_x(c);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    // Explicit forced resync and empty region both conservatively copy full.
    paint(c,root,gc,0xabcdef,(xcb_rectangle_t){0,0,4,4});
    sync_x(c);
    assert(dri3_capture_blit(&cap,1,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    // Excessively complex region and periodic full refresh.
    for(int i=0;i<40;i++) paint(c,root,gc,0x010203,(xcb_rectangle_t){(i%8)*30,(i/8)*30,3,3});
    sync_x(c);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    cap.last_full_ms=0;
    paint(c,root,gc,0x102030,(xcb_rectangle_t){7,8,3,3});
    sync_x(c);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240);
    equal_snapshot(&cap);
    // Mapped/moved/removed child windows must not leave stale pixels.
    xcb_window_t child=xcb_generate_id(c);
    uint32_t bg=0x00ff00;
    xcb_create_window(c,screen->root_depth,child,root,30,40,40,30,0,XCB_WINDOW_CLASS_INPUT_OUTPUT,
        screen->root_visual,XCB_CW_BACK_PIXEL,&bg);
    xcb_map_window(c,child);
    sync_x(c);
    assert(dri3_capture_wait_damage(&cap,100)>0);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px<320*240);
    equal_snapshot(&cap);
    uint32_t pos[]={100,120};
    xcb_configure_window(c,child,XCB_CONFIG_WINDOW_X|XCB_CONFIG_WINDOW_Y,pos);
    sync_x(c);
    assert(dri3_capture_wait_damage(&cap,100)>0);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px<320*240);
    equal_snapshot(&cap);
    xcb_destroy_window(c,child);
    sync_x(c);
    assert(dri3_capture_wait_damage(&cap,100)>0);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px<320*240);
    equal_snapshot(&cap);
    // Failed XFixes region cannot permit stale partial updates.
    xcb_xfixes_destroy_region(c,cap.damage_region);
    sync_x(c);
    paint(c,root,gc,0xff0000,(xcb_rectangle_t){20,21,3,3});
    sync_x(c);
    assert(dri3_capture_blit(&cap,0,&px)==0 && px==320*240 && cap.damage_region==XCB_NONE);
    equal_snapshot(&cap);
    printf("40 partial frames pixel-exact; copied %llu of %llu pixels; large/complex/forced/empty/periodic full paths pixel-exact\n",
        (unsigned long long)partial_total,(unsigned long long)40*320*240);
    xcb_disconnect(c);
    return 0;
}
