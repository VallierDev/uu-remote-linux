# Send-side bitrate response

## Problem and cause

Symptom: the viewer's picture freezes while the desktop keeps reacting to its clicks. Capture is
healthy — `Portal frames: new=897 repeated=4 window_s=30` and `Desktop latest-frame stats: sent=900`
keep counting — so the frames leave the host and never arrive. The viewer's own report agrees:
`avg_received_fps` decays 29 → 26 → 24 → 22 → 0 while the data channel (input) still works.

Cause: webrtc-rs 0.10 has no congestion control. An overloaded path only produces NACKs, and the
retransmissions multiply the traffic until nothing gets through. Measured on a hotel Wi-Fi relay path
with 6 Mbit/s requested:

```
21:33:32 Video receiver report: lost=0     fraction_lost=0   rtt=17ms    nack=16
21:33:33 Video receiver report: lost=425   fraction_lost=25  rtt=123ms   nack=10559
21:33:52 Video receiver report: lost=4746  fraction_lost=25  rtt=1701ms  nack=142733
21:34:12 Video receiver report: lost=26677 fraction_lost=25   rtt=2729ms  nack=261952
21:34:02 ICE path: tx_bps=Some(45780471)                                 ← 0.8-2 Mbit/s when healthy
```

Two facts matter for the fix: the desktop is still captured and encoded the whole time (so this is
not a capture or privacy-screen problem), and the viewer's 自动清晰度 is not a substitute — it
translates "auto" into `quality=6, custom_bitrate=u64::MAX` (i.e. unlimited), so the host really does
push 20-30 Mbit/s until the path breaks, and only then does the client lower its preset. By that
point the RTT is seconds and the picture is already dead.

## Implementation

`src/video_governor.rs` keeps the encoder's bitrate cap at or below what RTCP says the path carries.
It reads the receiver reports the feedback task already parses and, when the cap changes, writes
`VideoSettings.net_kbps`; the existing settings watch applies the new values. The validated Intel
native HEVC VBR path hot-updates rate-only changes; other encoders reopen (RTP timeline preserved,
first frame is an IDR).

- Emergency signals: `fraction_lost >= 8%` or two RTT reports at or above max(300 ms, session minimum RTT + 250 ms). NACK counts are deliberately **not** a
  trigger: they arrive in bursts (hundreds within 100 ms on a clean path), so an instantaneous rate
  reads as congestion on a perfect link and makes the cap sawtooth (measured 0% loss, 18 ms RTT being
  halved).
- Decrease: halve, floor 800 kbit/s, at most every 3 s. The rate that broke the path is remembered and
  recovery aims at 90% of it, so a path whose capacity is 3 Mbit/s does not retry 3.1 Mbit/s every
  twenty seconds.
- Legacy increase: +25% (at least 500 kbit/s) every 4 s, never above the aim. After 60 s without loss the aim
  is ignored once, which is the only way to discover that the path improved.
- Ceiling: the viewer's own choice (`max_kbps`) stays the ceiling; when it is absent or unlimited, the
  ceiling is `AUTO_CEILING_KBPS` (8 Mbit/s) instead of the encoder default. The viewer therefore stays
  in charge of 画质. The legacy safety net responds to clear loss or severe sustained RTT growth.
- Modest loss alone does not cause a bitrate reduction; the additional evidence-based early
  control below can intervene before the emergency threshold.

### Early response and bounded RTP pacing

Desktop sender telemetry measures completed video RTP payload plus approximate header bytes and
the number of frames whose pre-send age is at least 80 ms. It excludes locked-desktop synthetic
pictures and intentional sleep of the current frame. Only fresh windows of at least 250 ms and
three completed frames qualify. This is **offered traffic**, not acknowledged receiver goodput:
RTCP loss and RTT are still required to distinguish local encoder backlog from network trouble.

- A rise of at least 80 ms above the session's minimum RTT, in three distinct fresh busy-sender
  windows (sent rate >=65% of current cap, or >=2 aged frames and >=25% of the window),
  permits a 15% reduction, no faster than the existing 3 s decrease gate. A further early cut
  requires at least 25 ms of new RTT movement after the previous cut (or a return to the clean
  RTT range). A flat propagation-delay step cannot repeatedly ratchet the cap down.
- Recovery with live observations uses +10% (minimum 100 kbit/s) every 4 s after the existing
  settle interval. The original loss/RTT emergency cut, floor, viewer ceiling, and optional FPS
  ladder remain. `UU_VIDEO_ADAPTIVE_NETWORK=0` restores legacy decisions.
- New live video RTP bursts exceeding both 16 KiB and twice the nominal frame budget are sent
  in groups (at most 16 groups) at approximately twice the encoder cap, bounded by 20 ms
  with healthy feedback, 40 ms with moderate feedback, and 80 ms with weak or unknown feedback.
  Small frames are sent immediately. Absolute deadlines avoid extra debt;
  no RTP sequence number, media timestamp, marker, or UU header-extension semantics change.
  This is burst smoothing, not a strict wire-rate limiter: retransmissions, audio, data channels
  and oversized IDRs can still exceed the cap. `UU_VIDEO_PACING=0` restores immediate sending.
- Latency mode: three distinct RTCP reports with loss <1%, RTT <=80 ms and no sustained
  local queue promote to healthy; loss <3% and RTT <=150 ms permit moderate mode.
  Severe loss, RTT >180 ms, or high local queue with elevated RTT restores safe mode;
  feedback silence >6 s also restores safe mode. Mild single RTT spikes have hysteresis.
  The official viewer offered the standard `playout-delay` RTP extension. When negotiated
  and a measured low-latency mode has been reached, send a 0–30 ms (healthy), 0–80 ms
  (moderate), or a guarded trial of 0–10 ms after five distinct zero-loss, RTT <=35 ms,
  uncongested reports over at least two seconds. A rise above 60 ms, loss >=0.5%, or
  persistent local queue exits the 10 ms trial; retry is held off for 10 s. If numeric
  viewer telemetry shows substantial render-versus-received FPS loss, the trial is
  held off for two minutes. Send min 0/max 40950 ms to relax the maximum on
  fallback or while sending the synthetic locked-desktop picture. No extension is sent to an
  unsupported viewer or before sufficient evidence.
  The [WebRTC playout-delay specification](https://webrtc.googlesource.com/src/+/main/docs/native-code/rtp-hdrext/playout-delay/README.md)
  describes best-effort receiver behavior, not a guaranteed end-to-end delay.
  `UU_VIDEO_LOW_LATENCY=0` restores fixed 80 ms pacing and no playout extension;
  `UU_VIDEO_PLAYOUT_DELAY=0` disables the latter only.
- On validated legacy Intel native X11 HEVC up to 1080p-class, input already authorized
  for the desktop refreshes a timestamp (no input values are retained). Healthy 30–59 fps
  sessions with cap >=2 Mbps and no congestion cap/FPS reduction may encode new damage
  at up to 60 fps for 650 ms after input, then restore nominal cadence. Rate changes
  use the native hot update, not a new encoder, and leave the bitrate ceiling unchanged.
  The on-wire viewer settings remain nominal; actual output is variable-rate. No extra
  unchanged frames are generated. Capture pacing now counts from the actual capture start rather
  than waiting another frame budget after a slow encode. `UU_VIDEO_INTERACTIVE_FPS=0` disables interaction boosting.
- A rate-only settings update waits until the current access unit finishes before applying,
  so paced fragments are not cancelled merely because the bitrate changed. Codec/source/geometry
  changes and connection closure still interrupt immediately.

### Transport-wide feedback supplement

The official viewer offers the transport-wide congestion-control extension. Add a per-peer
sender interceptor before the NACK responder, with one shared transport sequence across
negotiated audio/video, including retransmissions. The existing receiver interceptor is
unchanged. We retain a bounded history (16,384 short records, at most eight seconds) of
transport sequence, local send time, size and video/audio kind only, not media contents.
Peers without a usable negotiated one-byte extension ID keep the original RTP path.

Decode the [TWCC feedback format](https://datatracker.ietf.org/doc/html/draft-holmer-rmcat-transport-wide-cc-extensions-01)
with wrapped transport sequences and reference timestamps, status chunks, negative receive
deltas, missing/overlapping feedback ranges and duplicate reports. Compare lower-quintile
arrival-minus-send time over >=250ms matched windows with a rolling 30s low baseline.
This reports **relative queue growth** and approximate delivered video rate, not absolute
one-way latency, final packet loss, or a full Google congestion-control algorithm.

Two consecutive windows carrying >=65% of the current video cap and a relative queue >=35ms
growing >=5ms permit a 10% early reduction through the same bounded governor. Existing emergency
RTCP loss/RTT response and viewer ceiling remain authoritative. No lower rate is inferred from
an idle sender or missing packets alone. Recovery waits for the queue to settle. The latency
controller holds a conservative mode briefly after a TWCC-driven reduction. Fresh TWCC with
small queue/delay variation and <1% missing statuses can ignore **one** moderate isolated
RTT spike (<151ms); repeated elevated RTT, severe RTT, local backlog, loss and stale feedback
still revert immediately according to the existing policy. Toggle `UU_VIDEO_TWCC=0`
to disable outgoing marking and analysis; `UU_VIDEO_TWCC_CONTROL=0` retains observation only,
and `UU_VIDEO_ADAPTIVE_NETWORK=0` disables the additional control.

Capture-setting fields on the wire are untouched: `net_kbps` is local to the connection, never sent, and the viewer's
own settings keep their meaning (`requested_kbps()` vs `max_kbps()`).

### Persistent delay growth and delivery-aware recovery

The earlier threshold required two fresh windows with at least 35ms
relative queue and 5ms growth. This remains the fast-congestion path. As a
conservative step toward [Google's delay-based congestion control](https://webrtc.googlesource.com/src/+/main/modules/congestion_controller/goog_cc/trendline_estimator.cc)
and [delivery-aware network controller](https://webrtc.googlesource.com/src/+/refs/heads/main/modules/congestion_controller/goog_cc/goog_cc_network_control.cc),
an independent robust slope of the same lower-quintile transit series is
computed on the sender's timeline (not feedback arrival time). Use the
median of pairwise slopes over 4–7 points (0.75–2s), requiring at least three
positive increments and >=2/3 of adjacent steps rising by >=1.5ms. Reset on
feedback gaps, timestamp discontinuities or stale windows. With >=3 busy
windows (video send >=65% of cap), relative queue >=18ms, latest growth
>=1.5ms and slope >=8ms/s, reduce cap by 5% through the existing shared gate.
A route-delay step, reorder spike, or small static-screen traffic cannot
alone cause a cut.

A qualified video-only timestamped delivery estimate requires >=12 video
packets, >=200ms send span, >=100ms arrival span and >=80% timestamped video
statuses. Two busy windows delivering <90% of offered rate corroborate the
delay signal; the cut then aims for 110% of delivery, bounded to 75–90% of
the present cap. It never uses delivery alone as a capacity or severe loss
signal. With fresh reports, recovery waits for low queue, low jitter/missing
status and actual demand; idle application-limited streams hold their
existing cap without opportunistic upward probes. A stale/no-TWCC peer uses
legacy RR recovery. `UU_VIDEO_TWCC_ESTIMATOR=0` disables these new decisions
while keeping existing TWCC measurement/control. This is not full GCC
packet-group estimation, active probing or FEC.

A bounded NACK-repair budget mirrors the official retransmission-rate limit
concept without inventing a new wire format. On a fast TWCC congestion cut
(relative queue >=35ms) or >=8% RTCP loss, arm a five-second token bucket
(35% of current video cap, 8–256 KiB/s bounds, 32–64 KiB initial burst).
Rearming an active bucket does not reset its tokens. Identify repeats using
the existing responder's original RTP SSRC, sequence and timestamp in a
bounded recent history. New RTP packets, audio and healthy periods bypass
the limiter. Skipped repairs never consume a transport sequence; decoder
PLI/FIR and ordinary NACK retries remain available. This is a safety bound
on NACK bursts, not a hard total send-rate limit or an implementation of
RTX/FEC. `UU_VIDEO_REPAIR_BUDGET=0` restores unlimited repairs. The log
`Video repair budget` gives admitted and limited repeat counts.


Intel UHD620's HEVC config exposes EncSlice but not EncSliceLP, so do not
force LowPower (H.264 LowPower only advertises CQP on this driver). The
driver also exposes quality range 7; explicit `UU_VAAPI_TARGET_USAGE=7`
is available for the validated legacy Intel HEVC VBR path. It is **opt-in**:
on identical synthetic 1080p content, it reduces VPP+encode latency, but
SSIM is lower than default. Default driver quality, viewer ceiling, GOP
and format stay unchanged. Other backends retain their previous behavior.

### Media-only active bandwidth probing

The preceding governor estimates delivery under congestion and increases
the capped rate cautiously when fresh TWCC is clean. For a previously
reduced cap, and only after settled RTCP/TWCC observations and actual video
demand, request a bounded active probe for the next recovery step (no more
than the viewer or existing broken-rate recovery ceiling). Inspired by the
[WebRTC probe estimator](https://webrtc.googlesource.com/src/+/main/modules/congestion_controller/goog_cc/probe_bitrate_estimator.cc),
measure a cluster with explicitly tracked send/arrival times rather than
assuming that every low-RTT report means spare capacity.

Use the first 4–12 existing packets of a recent real video access unit,
paced individually at up to the existing 2x-cap burst rate and for at most
20ms. No artificial codec payload, padding, extra RTP stream or bytes are
sent. Only a successful, fully timestamped TWCC cluster may authorize the
requested increase; compare send/arrival rates after accounting for the
first/last packet, require estimate >=105% of the requested rate, reject
compressed, excessively slow or incomplete clusters, and verify the
current cap and clean feedback again before applying it. A genuine failed
probe holds recovery for ten seconds. If no frame has a suitable natural
cluster within two seconds, allow a single conservative 5% recovery step
on otherwise clean/busy feedback and cool down. Fresh congestion, changed
ceiling, stale or duplicate results cannot raise the rate. Healthy streams
already at the viewer ceiling never probe. The old RR recovery remains
available when TWCC is absent/stale; `UU_VIDEO_MEDIA_PROBE=0` disables this
feature. This is a real bandwidth sample using paced media, not artificial
padding or a complete port of GCC probing.

The official viewer offers FlexFEC-03 and RS-FEC. The former uses the
[2016 draft-03 format](https://datatracker.ietf.org/doc/html/draft-ietf-payload-flexible-fec-scheme-03)
([WebRTC FlexFEC-03 header implementation](https://webrtc.googlesource.com/src/+/refs/heads/main/modules/rtp_rtcp/source/flexfec_03_header_reader_writer.cc)),
not the final RFC wire format. [RFC 8627](https://www.rfc-editor.org/rfc/rfc8627.html)
and [RFC 8854](https://www.rfc-editor.org/rfc/rfc8854.html) require an
associated repair stream and supported repair format. The present
webrtc-rs sender has a media SSRC plus a same-media NACK responder; its SDP
parser handles FID rather than a negotiated FEC-FR repair stream. Repair
SSRC, negotiated payload-type routing, packet format and loss recovery
must be verified together before advertising FlexFEC. RS-FEC is a
different negotiated format. Neither is enabled by this probe change.

### Windows-aligned capture and diagnostic refinements

On the native X11 DRI3 VAAPI path, accumulate XDamage until a frame is
actually copied, using an XFixes server region. A persistent GPU snapshot is
updated using at most 32 clipped rectangles. A first frame, lock-state change,
empty/complex region, >=60% coverage, or five seconds since the last full blit
uses the whole frame. If the region extension is unavailable or fails, full
blits remain supported. A copy error discards the capture instead of publishing
a stale partial snapshot. VPP still converts/scales the entire snapshot on
changed frames and reuses NV12 on repeats; the encoder receives complete
pictures. This is not partial video encoding or proof of equivalent DXGI
performance. `UU_DRI3_PARTIAL=0` restores the original full-frame blit.

For native X11 VAAPI sent frames, report a 30-second window separately for
new and repeated pictures: buffer-permit wait, capture and preparation, VPP
plus encode and output collection, encoded-frame queue/slot age, RTP send
(including pacing), capture-start to send-complete; mean and maximum in ms.
Report also the number of partial/full GPU blits and area copied as a percent
of full-frame area on changed DRI3 frames. No desktop pixels or input values
are stored in timing logs. The local total excludes pre-capture wait, network
transit and viewer decode/render; viewer telemetry and TWCC remain separate.
Other capture backends do not claim these native timings. Offline
`desktop-video-probe` additionally reports its capture/encode means.

The official Windows build configures a 600ms minimum keyframe interval.
Apply a 600ms sender-side PLI/FIR request coalescer, combining feedback bursts
and delivering a deferred request when the timer expires, even without
additional feedback. It does not restrict initial/periodic IDRs or codec and
source changes. It bounds feedback-request frequency, not absolute on-wire
keyframe spacing. `UU_VIDEO_KEYFRAME_COALESCE=0` restores prior behavior.
The existing TWCC governor is still a measured queue-based controller, not
the complete official GCC/probing/FEC design. No unverified FEC packet format
or proprietary extension is advertised. A real official viewer offered
`ulpfec`, `flexfec-03` and `rs-fec-cm256` alongside H.264/H.265.
Those offers establish compatibility candidates, not successful negotiation.
Future FEC must be tested with packet-level repair, media SSRC association
and negotiated repair payload types, and dynamically budgeted with
retransmissions and video within the path rate. Do not send FlexFEC packets
to a peer that negotiated only RS-FEC.

### Controller preset interpretation

A live Windows controller was observed selecting fixed **8 Mbps** and
sending CaptureSettingRequest quality=2 (General), while its Auto mode
sent quality=5. The original inherited mapping capped General at 2 Mbps;
this caused visible compression even with healthy RTCP/TWCC. Preserve the
wire enum and all user/custom/network ceilings, but interpret this
observed Windows General preset as 8 Mbps. The current Windows viewer
menu also shows HD 14 Mbps and Bluray 30 Mbps; interpret the existing HD
(3) and Bluray (4) enum values accordingly. These two VIP choices have
not yet been exercised by an actual client. Auto keeps its 8 Mbps
ceiling, custom remains explicit, and the network governor can reduce
any ceiling. The legacy 2/8/20 Mbps mapping remains for other controllers;
`UU_WINDOWS_LEGACY_QUALITY=1` restores it for Windows as well.

## Verification

`cargo test --bin uuremote-server video_governor` covers the halving sequence down to the floor, a
swollen RTT alone, 3.5% and 6% jitter leaving the cap alone, recovery stopping at 90% of the broken
rate, the 60 s probe reaching the viewer ceiling again, and an unlimited viewer choice being capped at
8 Mbit/s.

Field check: with a 1-3 Mbit/s mobile path the log shows `Video bitrate cap` only after real loss
(12-27%) and the picture recovers instead of freezing; at 8 Mbit/s over a good path the governor never
fires. Diagnose a fresh freeze by the two lines above: `Portal frames: new=0` means the compositor
stopped painting (capture side), `new≈30` with `sent` climbing and no frames at the viewer means the
transport.

## Tuning

The thresholds are constants at the top of `src/video_governor.rs`
(`CONGESTION_LOSS_PERCENT`, `CLEAN_LOSS_PERCENT`, `DECREASE_AFTER`, `INCREASE_AFTER`, `PROBE_AFTER`,
`FLOOR_KBPS`, `AUTO_CEILING_KBPS`). Raising the loss threshold means fewer encoder restarts and
longer tolerance of jitter; lowering it reacts earlier at the cost of more changes. Native Intel
rate-only updates avoid restarting. Early-response thresholds additionally live in
`video_governor.rs`; the bounded burst planner is in `video_track.rs`.
