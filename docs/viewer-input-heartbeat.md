# Viewer input heartbeat / 控制端输入心跳

Mac UU 4.48.4 releases held keyboard and mouse buttons when its last input
heartbeat is at least 200 ms old, checked by a repeating 100-ms timer. The Linux
viewer previously sent `{"heartbeat":"kbd_heartbeat"}` once per second from
its statistics timer. Local button tracking could therefore remain pressed
while the Mac had already released the drag. Physical mouse-up and another
mouse-down were required to start a new drag.

控制端现在与官方 Mac 客户端一致，每 30 毫秒发送已有的输入心跳；桌面统计仍然
每秒更新。SDL 桌面和无 SDL 的会话使用同一周期。只看模式、失焦释放逻辑和输入
消息格式不变。持续超过被控端 200 毫秒期限的调度或网络停顿仍可能触发其保护；
本改动不取消远端保护，也不会重复发送鼠标按下事件。

## Official binary evidence (2026-12-05)

Inspected the installed official 4.48.4 binaries locally; no vendor executable
or extracted assets are included in this repository. Addresses below are arm64
virtual addresses, without runtime ASLR.

- `UURemoteServer` SHA256:
  `316d7e5018962997b73b6ee27e7de75738935fb2fd6691ea4670ef08d8f95f8f`.
- Heartbeat receive path `0x1000b4058–0x1000b40ac` updates the timestamp used by
  `InputHandler`. If absent, it starts the watchdog at `0x1001cf9a0`.
- Watchdog scheduling `0x1001cfa4c–0x1001cfa64` uses `timerWithTimeInterval:repeats:block:`;
  the double at `0x100830078` is `0.1` seconds.
- Callback `0x1001cfafc` compares the timestamp age at `0x1001cfbb0–0x1001cfbc0`
  with the double `0.2` at `0x100830098`. On expiry it invalidates the timer and
  calls `releaseAllKeyboardKeys()` (`0x1001cedf0`) and
  `releaseAllMouseButtons()` (`0x1001cf5c8`) at `0x1001cfbfc–0x1001cfc00`.
- Official `UURemote` controller timer at `0x1005c0e20–0x1005c0e78` repeats every
  `0x1e` (30) milliseconds. Its handler `0x1005c1870 → 0x1005c0ff8` sends the
  same 29-byte JSON heartbeat from `0x1005c105c–0x1005c1074`.

These are static protocol findings from this installed version. They establish
the incompatible timing; real drag behavior still needs validation after the
replacement viewer is started.
