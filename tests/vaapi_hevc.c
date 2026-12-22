/* Hardware regression, synthetic content only:
 * cc tests/vaapi_hevc.c -o /tmp/vaapi-hevc -ldl
 * /tmp/vaapi-hevc > /tmp/native.hevc
 * ffmpeg -xerror -v error -i /tmp/native.hevc -f null -
 * ffprobe -v error -select_streams v:0 -show_entries frame=key_frame -of csv=p=0 /tmp/native.hevc
 * Expect 90 frames, IDRs at frame 0 and 30, displayed size 1920x1080.
 */
#include <assert.h>
#include "../c_engine/vaapi_engine.c"

int main(void) {
    const char *device = getenv("UU_VAAPI_DEVICE");
    VaapiConfig config = {.width=1920, .height=1080, .cap_width=1920, .cap_height=1080,
        .fps=30, .gop=60, .target_bps=1500000, .max_bps=2000000,
        .buffer_bits=2000000, .is_hevc=1, .device=device};
    VaapiEngine *engine = vaapi_create(&config);
    assert(engine);
    uint8_t *pixels = malloc(1920u*1080u*4u);
    assert(pixels);
    for (unsigned y=0; y<1080; ++y) {
        for (unsigned x=0; x<1920; ++x) {
            uint8_t shade = ((x/11 + y/17) % 5 == 0) ? 35 : 235;
            uint8_t *p = pixels + (y*1920+x)*4;
            p[0] = shade; p[1] = shade; p[2] = shade; p[3] = 255;
        }
    }
    assert(vaapi_upload_host_buffer(engine, pixels, 1920*4)==0);
    for (unsigned i=0; i<90; ++i) {
        const uint8_t *data=NULL;
        uint32_t size=0;
        assert(vaapi_encode_frame(engine, i==0 || i==30, &data, &size)==0);
        assert(data && size && fwrite(data, 1, size, stdout)==size);
    }
    free(pixels);
    vaapi_destroy(engine);
    return 0;
}
