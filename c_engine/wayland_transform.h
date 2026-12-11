#include <stdint.h>
/* Map upright output pixels to untransformed capture/device coordinates (Smithay Transform). */
static inline void uu_source_pixel(int transform,uint32_t w,uint32_t h,uint32_t x,uint32_t y,uint32_t *sx,uint32_t *sy) {
    *sx=x;*sy=y;
    switch(transform) {
        case 1:*sx=y;*sy=h-1-x;break;
        case 2:*sx=w-1-x;*sy=h-1-y;break;
        case 3:*sx=w-1-y;*sy=x;break;
    }
}
/* niri provides all pure rotations. Hyprland portrait buffers are accepted below. */
static inline int uu_output_transform_supported(int transform,int niri,int hyprland,uint32_t w,uint32_t h) {
    return transform==0 || (niri && transform>=1 && transform<=3) ||
        (hyprland && w!=h && (transform==1 || transform==3));
}
/* Hyprland's screenshare renderer returns upright buffers. Older screencopy
   renders the native mode. A rectangular portrait mode distinguishes the two. */
static inline int uu_capture_transform(int transform,int niri,int hyprland,
        uint32_t mw,uint32_t mh,uint32_t fw,uint32_t fh) {
    if(hyprland && !niri && (transform&1) && fw==mh && fh==mw) return 0;
    return fw==mw && fh==mh ? transform:-1;
}
