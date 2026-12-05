# SDL viewer video scheduling

## Problem and cause

The SDL viewer previously consumed at most one compressed access unit per 8 ms
tick: approximately 125 units/s. With one unit per picture, sustained 144 FPS
input can overflow its bounded queue even when decoding keeps up. Lost compressed
units can break reference-frame dependencies, causing repeated decoder resets
and keyframe recovery. Increasing queue capacity alone only delays the overflow.

## Implementation

The viewer requests a 4 MiB receive buffer on native UDP candidate/relay sockets.
This avoids relying on the Linux default 212,992-byte buffer for keyframe bursts.
The vendored ICE opt-in applies only to the viewer process, respects kernel limits
and leaves host and virtual-network behavior unchanged; no sysctl is modified.

Each tick feeds queued compressed units to the existing decoder in FIFO order,
up to 8 units. A 4 ms elapsed-work budget is checked between calls. The viewer
then presents only the newest completed picture, avoiding redundant presentation
of older decoded pictures. It also polls asynchronous decoder output on idle ticks.

The compressed queue holds at most 64 units and 16 MiB to absorb a burst released
by RTP repair; processing starts immediately without waiting for a full batch. Actual
compressed-unit loss still resets the decoder and uses the existing keyframe
gate and PLI requests. Decoder interfaces, counters and opt-in diagnostic dumps
remain available; the presentation counter counts pictures actually presented.

The RTP reorder queue waits up to 250 ms for a missing packet, with hard caps of
1,024 pending packets and 8 MiB of payload. The former 32-packet/40-ms policy could
discard the first IDR and its SPS/PPS before the default WebRTC NACK generator's
100-ms interval elapsed. Complete, ordered frames are delivered immediately.
Each buffered packet retains its arrival time, so several missing ranges do not
each restart the timeout and build up seconds of delay. Truly missing fragments
still invalidate their picture; partial frames are not passed to the decoder.
Every emitted access unit carries a FIFO-ordered reset marker when its reference
chain was interrupted. If one expiry call crosses two gaps with an IDR between
them, the second segment re-arms keyframe gating even after that IDR. A gap that
emits no complete unit retains its marker for the next unit. PLI feedback remains
immediate, separate from the decoder's reset position.

`UU_VIEWER_DIAGNOSTICS=1` adds H.264 NAL-type counts at RTP reception, assembly,
keyframe gating and decoder input, plus bounded receiver-drop and address-free
route statistics. It logs no media payloads. Use a direct `connect` CLI invocation
to capture stderr: the GTK launcher consumes session stderr, and `RUST_LOG` is
intentionally ignored. FFmpeg stderr is consumed separately for size detection.
There are no new settings or protocol fields.

## Resolution changes

A real Mac session on 2026-12-06 switched from 3840x2160 to 1920x1080 after
its first picture. The previous CLI decoder noticed the changed scaler input,
restarted FFmpeg on the next access unit and discarded that unit. The replacement
process had neither the new SPS/PPS nor the recovery picture, which had already
gone to the old process. Video reception continued (3,381 input units), but only
one picture was presented. Startup-only reconnect did not apply after that picture.

The CLI now keeps one decoder across size changes. `-noautoscale` preserves each
picture's native RGB dimensions; the named final `showinfo` filter supplies one
FIFO size record per output picture. The reader pairs those records with exact
RGB byte counts, including across filter reinitialization. Passthrough timing
and a single rawvideo encoder thread keep the metadata and pixel order aligned.
Both metadata and decoded-picture queues are bounded; a full picture queue still
drains and discards complete pictures rather than blocking FFmpeg's stdout.
Only dimensions and missing-parameter booleans are retained from stderr; frame
checksums are disabled and FFmpeg's other metadata is not copied into viewer logs.
A fixed canvas uses a preceding size record to retain the current source aspect.

The small startup probe retains its consumed packets: `-fflags nobuffer` could
discard the only initial IDR even with `-probesize 32 -analyzeduration 0`.
Existing missing-parameter recovery remains for actual startup loss.

Synthetic H.264 and H.265 regressions change 32x32 → 64x48 → 32x32, supplying each
phase's headers and IDR only once, followed by dependent pictures. They check
continued correctly colored output, actual dimensions, fixed-canvas content
aspect and an unchanged decoder process. The previous implementation fails at
the first size change with `remote resolution changed`; the updated decoder
passes in both native and fixed-canvas modes on local FFmpeg n9.1.

Local Mac acceptance (2026-12-06): a 20-second view-only connection began at
3840x2160 and changed to 1920x1080 one second later. The same FFmpeg video process
continued throughout, presenting 233 pictures with zero decode errors,
missing-parameter warnings or reconnects. Full feature tests passed (460 host,
252 viewer); the no-SDL viewer check and release build also passed.

## Verification

The desktop regression tests simulate 8 seconds of 144 units/s input and 125
processing ticks/s. The old one-unit policy drops 150 units with capacity 3 and
145 with capacity 8. Bounded batching delivers all 1,152 units to a mock decoder
in order without compressed-unit loss or resets, presenting at most once per tick.
Other tests cover newest-picture selection, idle asynchronous output, recovery
after real queue overflow, and count/time budgets leaving work for the next tick.
Budget tests inject elapsed time internally rather than depending on CI timing.
Receiver regressions retain SPS/PPS and a fragmented IDR across sequence rollover,
128 later packets and a 120-ms retransmission; enforce byte and packet limits;
and expire multiple old gaps without delaying a fresh gap. A 40-picture repair
burst preserves the complete decoder reference chain.

Local acceptance (2026-12-05): Arch/niri, FFmpeg n9.1, official Mac host, H.264
1920x1080. The original v0.2.74 behavior failed 4 of 7 short connections. In a
failed instrumented session the receiver discarded 50,525 bytes containing
SPS/PPS and an IDR fragment after 12 ms because 32 later packets were queued.
The final patch passed five consecutive 20-second view-only connections over
the normal direct route. First displayed frames appeared 3–7 seconds after
session statistics began; final presentation counts were 387, 496, 437, 773 and
521. Every session delivered SPS/PPS/IDR to FFmpeg with no missing-PPS error and
no compressed queue overflow. Receiver/queue stage tests: 244 passed, 1 existing ignored test.
With startup recovery: 247 passed, 1 existing ignored test.
An additional installed-binary check still lost its startup picture, so buffering
alone is not a complete recovery strategy. A subsequent fault-injection check
deliberately withheld the first recovery picture: repeating SendVideoTrackReq
three times did not produce fresh parameter sets. The final implementation instead
detects FFmpeg's missing-parameter error. On an account-connected Mac desktop only,
eight seconds with that error, an open CONTROL/echo handshake, received video and
no produced picture triggers a fresh join. At most three retries are allowed;
normal slow startup, a session that has displayed a picture, Windows/Linux targets
and assistance sessions are not automatically reconnected. The error is logged
without copying FFmpeg stderr into the viewer log.

Recovery uses exec after closing the old session and its decoder/window: the GTK
launcher keeps the same child PID and pipes while media, clipboard and stdin
reader state are replaced. Retry exhaustion reports a localized error.
Session teardown awaits the audio tasks, reaps their FFmpeg child and awaits the
clipboard task before replacing the process; the logger is flushed before exec.
The video decoder's synchronous Drop kills and waits for its own child.
The startup-parameter integration tests skip when the selected FFmpeg executable
is absent, including builds that enable only `native-viewer`.
A real Mac fault-injection run reconnected once and displayed 841 frames within 45 seconds;
the fault-injection switch is excluded from the installed build. These are
short-session startup checks, not a long-duration or all-network guarantee.

Further installed validation identified kernel drops below the RTP reader:
one viewer socket reported 230 drops with `rb212992`. With the 4 MiB request,
Linux reported `rb8388608` (its accounting doubles SO_RCVBUF), and sampled media
sockets had zero drops. The same final socket build passed three consecutive
20-second checks with 425, 747 and 774 displayed frames, no startup reconnects
and first-picture statistics at 7, 2 and 2 seconds. The second session's video
received and expected packet counters matched. The recovery guard remains for
real loss that buffering cannot prevent.
After installing that exact binary, three further 25-second connections with
extra diagnostics disabled displayed 1,033, 1,019 and 998 frames; each showed its
first picture at the two-second stats sample, with no reconnect or missing-PPS
error. The final build therefore passed six consecutive real Mac connections.

Run the full viewer checks without test filters or skips:

```sh
cargo test --locked --features native-viewer,viewer-sdl --bin uuremote-viewer
cargo build --locked --features native-viewer,viewer-sdl --bin uuremote-viewer
```

## Limits and scope

The 4 ms budget cannot interrupt an already-blocked decoder call and does not
bound the subsequent presentation call. Slow decoding or rendering can still
overflow the queue. This adds no hardware decoding and guarantees neither stable
144 FPS nor 144 distinct displayed pictures on a 90 Hz screen.

General reconnect policy, stream-profile synchronization and gamepad/rumble
changes are outside this patch; startup recovery is limited to the explicit
missing-parameter condition above.
Implementation and regression tests were prepared with Codex assistance.
