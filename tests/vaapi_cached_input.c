/* Synthetic 1080p HEVC regression. Run both cached and always-convert modes,
 * and strict-decode both streams. No user screen or network is accessed. */
#include <assert.h>
#include <time.h>
#include "../c_engine/vaapi_engine.c"

int main(int argc, char **argv) {
    int reuse = argc < 2 || strcmp(argv[1], "baseline");
    int adaptive = argc > 1 && !strcmp(argv[1], "adaptive");
    VaapiConfig c={.width=1920,.height=1080,.cap_width=1920,.cap_height=1080,
        .fps=30,.gop=adaptive?180:60,.target_bps=1500000,.max_bps=2000000,.buffer_bits=2000000,
        .is_hevc=1,.device=getenv("UU_VAAPI_DEVICE")};
    VaapiEngine *e=vaapi_create(&c);
    if (!vaapi_can_update_rate(e)) { vaapi_destroy(e); return 77; }
    uint8_t *pixels=malloc(1920u*1080u*4u), *base=malloc(1920u*1080u*4u);
    assert(pixels && base);
    for (unsigned y=0;y<1080;++y) for (unsigned x=0;x<1920;++x) {
        uint8_t color=((x/3+y/9)%7==0 || (x/17+y/3)%13==0)?30:235;
        uint8_t *p=base+(y*1920+x)*4;
        p[0]=p[1]=p[2]=color; p[3]=255;
    }
    uint64_t bytes[3]={0};
    for (unsigned i=0;i<240;i++) {
        int changed=i==0 || (i>=100 && i<=160);
        if (changed) {
            unsigned offset=i<100?0:(i-100)*3;
            for (unsigned y=0;y<1080;y++)
                memcpy(pixels+y*1920*4,base+((y+offset)%1080)*1920*4,1920*4);
            assert(vaapi_upload_host_buffer(e,pixels,1920*4)==0);
        }
        if (adaptive && i==35) assert(vaapi_update_content_rate(e,17,1)==0);
        if (adaptive && i==100) assert(vaapi_update_content_rate(e,30,0)==0);
        if (adaptive && i==195) assert(vaapi_update_content_rate(e,17,1)==0);
        const uint8_t *data=NULL; uint32_t size=0;
        // Simulate feedback during idle, then an active two-second IDR boundary.
        int force=i==45 || (adaptive && i==145);
        assert(vaapi_encode_frame_cached(e,force,changed || !reuse,&data,&size)==0 && data && size);
        assert(fwrite(data,1,size,stdout)==size);
        bytes[i<100?0:i<160?1:2]+=size;
    }
    uint64_t runs=vaapi_vpp_runs(e);
    fprintf(stderr,"VPP runs=%llu/240, phase bytes=%llu/%llu/%llu\n",(unsigned long long)runs,
        (unsigned long long)bytes[0],(unsigned long long)bytes[1],(unsigned long long)bytes[2]);
    assert(runs==(reuse?62:240));
    free(pixels); free(base); vaapi_destroy(e);
    return 0;
}
