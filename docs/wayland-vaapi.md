# Native Wayland VAAPI capture

The `wayland,inproc-av` build can feed native wlroots screencopy DMA-BUFs into the
existing VAAPI engine. This extends the X11/Portal implementation; it does not
replace either backend. The new path is opt-in:

```sh
UU_DESKTOP_BACKEND=wayland UU_VIDEO_ENCODER=vaapi UU_VIDEO_CODEC=h264 \
UU_WAYLAND_DMABUF=1 UU_WAYLAND_VAAPI_INPROC=1 uuremote-server
```

Run inside the graphical user session with access to the VAAPI render node.
`UU_VAAPI_DEVICE` selects the encoder device. `UU_WAYLAND_DMABUF_DEVICE` selects the
GBM allocation device; both should refer to a compatible GPU. No permissions are
changed automatically. A build with `engine-plugins` needs the matching Wayland
plugin from the same build.

The compositor writes a single-plane linear RGB DMA-BUF. VAAPI imports it, VPP
converts/scales it and the hardware encodes H.264/HEVC. The capture lease remains
locked until VA completion; only the compressed packet is copied to host memory.
There is no raw-video pipe, CPU pixel mapping or FFmpeg video subprocess on this
path. This is zero **CPU pixel copying**, not a promise that the compositor/VPP
never performs GPU copies. Startup still checks FFmpeg for other paths and tools.
The capture engine requests `DRM_FORMAT_MOD_LINEAR` explicitly when the loaded
GBM library supports this allocation. With older GBM or a failed explicit
allocation it retries the legacy linear usage flag. In either case it checks the
exported modifier, plane count and stride before handing the buffer to Wayland.

Confirm `pipeline=in-process` followed by
`Native Wayland VAAPI pipeline=dma-buf zero_cpu_copy=true`. Unsupported layouts,
rotated/flipped outputs, missing DMA-BUF support or driver errors leave the
existing FFmpeg fallback available. The initial implementation accepts normal
output transforms and single-plane linear RGB only. GPU format/modifier support
and hybrid-GPU operation require their own validation. The native engine shares
one connection/buffer pair, so only one stream holds the DMA-BUF session at a
time; additional streams use the existing fallback instead of reusing a live
encoder surface.

## Damage-driven pacing

After the first picture, `copy_with_damage` waits for output changes. The viewer's
FPS setting is an upper bound. A static output sends approximately one keepalive
picture per second; IDR requests can encode the last imported picture sooner.
The alternate buffer remains pending, so an idle keepalive does not overwrite a
compositor-owned capture buffer. Capture checks readiness without blocking under
the input mutex; retries are paced in Rust outside that mutex. Pending protocol
work retries independently of the encoded-frame FPS deadline, with a short retry
and a 10 ms idle backoff. An ordinary copy (including the first frame) times out
and falls back if the compositor never replies. A damage-only wait on a static
desktop does not time out. A missed frame slot does not add a second full
frame interval after encoding. Cancelling the encoder releases its pending
request before the next stream starts. Current-frame RTP
timestamps follow encoder completion time, including idle gaps and resumed motion.
Distinct pictures advance by at least one 90 kHz tick even when FFmpeg splits
several pictures from one read. Locked-desktop pictures use the same clock.

`UU_WAYLAND_DYNAMIC_FPS=0` restores fixed-rate capture for comparison. This option
affects only native Wayland VAAPI. It does not change Portal or CPU encoding.

## Verification

Hardware-free checks:

```sh
cargo test --locked
cargo test --locked --features wayland,inproc-av
sh tests/run-wayland-dmabuf-tests.sh
```

The native C test uses controlled protocol/GBM endpoints and executes the actual
capture code under ASan/UBSan. It checks lease ordering, consumer failure, timeout
followed by readiness, damage request selection, explicit linear allocation,
legacy GBM fallback, unsupported layouts and cleanup.
Rust tests cover FFI error/panic containment, idle/IDR pacing and RTP timestamps.

On an unlocked wlroots desktop, with a static test scene, build and run the
ignored hardware regression:

```sh
UU_WAYLAND_DMABUF=1 UU_WAYLAND_DYNAMIC_FPS=1 cargo test --release --locked --features wayland,inproc-av \
  wayland_dma_idle_idr_and_restarts -- --ignored --nocapture --test-threads=1
```

It runs ten native capture/encode cycles, checks first-frame IDRs, requests an IDR
while idle, bounds shutdown and checks file-descriptor growth. It does not inject
keyboard input or read account credentials. A changing desktop can prevent the
idle precondition; use an isolated static scene.

Development measurements on Intel i3-8145U/UHD 620, 1080p H.264, target 30 fps,
2 Mbps: one 24-second probe session transitioned idle → animated → idle, with
probe-process CPU of 2.12%, 3.62%, and 0.25% (100% = one logical CPU). A five-second
active window encoded 151 changed pictures. All 273 output pictures decoded;
263 were distinct. The probe was intentionally terminated after the timed phases.
These figures exclude audio, network, compositor and scene-generator work. They
are observations from the development build, not equivalent-content benchmarks
or guarantees for other hardware. Earlier fixed-rate FFmpeg/native comparisons
had different distinct-picture counts and are not used to claim a speedup.

Full-client lock/unlock, multi-monitor switching, HEVC, long-running resource
behavior and non-Intel drivers are not covered by that measurement.

### Radeon 680M measurements

The legacy GBM allocation with `GBM_BO_USE_LINEAR` reported
`DRM_FORMAT_MOD_INVALID` on Radeon 680M (Rembrandt, `1002:1681`). The capture
engine rejected that buffer and fell back. Explicitly requesting the linear
modifier with the rendering usage flag enabled in-process capture on the same
render node.

In a private Sway 1.12 session on that GPU with Mesa 26.3.1, we compared three
runs of each path, alternating the run order. Each run sought to the start of
the same eight-second synthetic moving clip and captured 240 pictures at
1920×1080, 30 fps, H.264 and the 2 Mbps quality preset. Dynamic FPS was off.

| Pipeline | First picture, median (range) | CPU, median (range) | Output fps after first picture | Decoded / distinct pictures per run |
| --- | ---: | ---: | ---: | ---: |
| In-process DMA-BUF VAAPI | 131.5 ms (110.0–270.8) | 2.7% (2.5–5.1%) | 29.8–30.0 | 240 / 240 |
| SHM + FFmpeg VAAPI | 247.1 ms (224.7–256.0) | 68.8% (68.5–69.2%) | 30.3 | 240 / 239–240 |

First picture measures process launch to the first encoded bytes written by the
probe. CPU was sampled from the probe and its child processes over each run, with
100% equal to one logical CPU. The measurements exclude the compositor, scene
player and post-run decoding. The two paths target the same rate and view the same
scene. They can sample different source pictures and produce different encodings.

To repeat the comparison, play the same moving scene on an isolated 1920×1080
output. Use the probe settings below and restart playback before each trial.

```sh
export UU_DESKTOP_BACKEND=wayland UU_VIDEO_ENCODER=vaapi UU_VIDEO_CODEC=h264
export UU_VAAPI_DEVICE=/dev/dri/renderD128 UU_WAYLAND_DMABUF_DEVICE=/dev/dri/renderD128
export UU_WAYLAND_FPS=30 UU_PROBE_FPS=30 UU_PROBE_QUALITY=2 UU_PROBE_FRAMES=240
export UU_WAYLAND_DYNAMIC_FPS=0
UU_WAYLAND_DMABUF=1 UU_WAYLAND_VAAPI_INPROC=1 uuremote-server desktop-video-probe native.h264
UU_WAYLAND_DMABUF=0 UU_WAYLAND_VAAPI_INPROC=0 uuremote-server desktop-video-probe ffmpeg.h264
```

Pointing only `UU_WAYLAND_DMABUF_DEVICE` at a missing node triggered SHM +
FFmpeg VAAPI fallback, with all 240 pictures decoded. The static-scene hardware
test on Sway completed ten in-process restarts with an idle IDR in each cycle,
bounded cancellation, and no file-descriptor growth after warm-up.

On a private Hyprland 0.57.2 headless output at the same resolution, the
in-process path, the explicit FFmpeg path, and the missing-node fallback each
produced 120 distinct and decodable H.264 pictures. All started with an IDR.
The Hyprland test scene continued to report damage during the idle test window,
so the ten-cycle idle result applies to Sway.
