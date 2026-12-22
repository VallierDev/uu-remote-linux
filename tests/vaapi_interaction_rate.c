/* Intel iHD HEVC synthetic 1080p interaction cadence test.
 * Outputs 180 frames; bitrate ceiling is unchanged during 30->60->30 FPS.
 * Exit 77 if hardware does not support rate changes. No user screen access. */
#include <assert.h>
#include "../c_engine/vaapi_engine.c"
int main(void) {
    VaapiConfig c={.width=1920,.height=1080,.cap_width=1920,.cap_height=1080,
        .fps=30,.gop=180,.target_bps=1500000,.max_bps=2000000,.buffer_bits=2000000,
        .is_hevc=1,.device=getenv("UU_VAAPI_DEVICE")};
    VaapiEngine *e=vaapi_create(&c);
    if (!vaapi_can_update_rate(e)) {vaapi_destroy(e);return 77;}
    uint8_t *pixels=malloc(1920u*1080u*4u);assert(pixels);
    uint64_t bytes[3]={0};
    for (unsigned i=0;i<180;i++) {
        if(i==60) assert(vaapi_update_rate(e,60,360,1500000,2000000,2000000)==0);
        if(i==120) assert(vaapi_update_rate(e,30,180,1500000,2000000,2000000)==0);
        assert(e->max_bps==2000000 && e->target_bps==1500000);
        for(unsigned y=0;y<1080;y++)for(unsigned x=0;x<1920;x++) {
            uint8_t v=((x/3+(y+i*3)/9)%7==0 || (x/17+(y+i*3)/3)%13==0)?30:235;
            uint8_t *p=pixels+(y*1920+x)*4;p[0]=p[1]=p[2]=v;p[3]=255;
        }
        assert(vaapi_upload_host_buffer(e,pixels,1920*4)==0);
        const uint8_t *out=NULL;uint32_t len=0;
        assert(vaapi_encode_frame(e,i==95,&out,&len)==0 && out && len);
        assert(fwrite(out,1,len,stdout)==len);
        bytes[i/60]+=len;
    }
    fprintf(stderr,"30/60/30 fps phases kbps: %llu/%llu/%llu\n",
        (unsigned long long)(bytes[0]*8/2000),(unsigned long long)(bytes[1]*8/1000),
        (unsigned long long)(bytes[2]*8/2000));
    free(pixels);vaapi_destroy(e);return 0;
}
