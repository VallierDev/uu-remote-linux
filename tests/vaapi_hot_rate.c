/* Intel legacy iHD HEVC hardware test; synthetic motion, no desktop access.
 * cc tests/vaapi_hot_rate.c -o /tmp/vaapi-hot-rate -ldl
 * /tmp/vaapi-hot-rate > /tmp/hot-rate.hevc
 * ffmpeg -xerror -v error -i /tmp/hot-rate.hevc -f null -
 * Expect 240 frames, IDR only at frame 0, and the low-rate window substantially smaller.
 * Exit 77 when the current device does not support the tested hot-rate path.
 */
#include <assert.h>
#include "../c_engine/vaapi_engine.c"

int main(void) {
    VaapiConfig c={.width=1920,.height=1080,.cap_width=1920,.cap_height=1080,
        .fps=30,.gop=300,.target_bps=1500000,.max_bps=2000000,.buffer_bits=2000000,
        .is_hevc=1,.device=getenv("UU_VAAPI_DEVICE")};
    VaapiEngine *engine=vaapi_create(&c);
    if (!vaapi_can_update_rate(engine)) { vaapi_destroy(engine); return 77; }
    uint8_t *pixels=malloc(1920u*1080u*4u), *base=malloc(1920u*1080u*4u);
    assert(pixels && base);
    for (unsigned y=0;y<1080;++y) for (unsigned x=0;x<1920;++x) {
        uint8_t color=((x/3+y/9)%7==0 || (x/17+y/3)%13==0)?30:235;
        uint8_t *p=base+(y*1920+x)*4;
        p[0]=p[1]=p[2]=color; p[3]=255;
    }
    uint64_t rates[3]={0};
    for (unsigned i=0;i<240;i++) {
        for (unsigned y=0;y<1080;y++)
            memcpy(pixels+y*1920*4, base+((y+i*3)%1080)*1920*4,1920*4);
        if (i==75) assert(vaapi_update_rate(engine,30,300,600000,800000,800000)==0);
        if (i==150) assert(vaapi_update_rate(engine,30,300,1500000,2000000,2000000)==0);
        assert(vaapi_upload_host_buffer(engine,pixels,1920*4)==0);
        const uint8_t *data=NULL; uint32_t size=0;
        assert(vaapi_encode_frame(engine,i==0,&data,&size)==0 && data && size);
        assert(fwrite(data,1,size,stdout)==size);
        if (i>=30 && i<75) rates[0]+=size;
        if (i>=105 && i<150) rates[1]+=size;
        if (i>=180 && i<225) rates[2]+=size;
    }
    fprintf(stderr,"steady windows in kbit/s: %llu -> %llu -> %llu\n",
        (unsigned long long)(rates[0]*8*30/45/1000),
        (unsigned long long)(rates[1]*8*30/45/1000),
        (unsigned long long)(rates[2]*8*30/45/1000));
    assert(rates[1]<rates[0] && rates[1]<rates[2]);
    free(pixels); free(base); vaapi_destroy(engine);
    return 0;
}
