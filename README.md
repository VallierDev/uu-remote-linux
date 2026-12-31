# uu-remote-linux · UU 远程 Linux 被控端 + 控制端（非官方）

**简体中文** | [English](README.en.md)

> **写在前面**
>
> 这个项目开始时，网易 UU 远程官网还没有发布 Linux 版本。于是我借助 Claude 和 Codex，写了这个开源的 Linux 被控端：
> 装上之后，就能用官方的 Mac / Windows / 手机客户端远程控制你的 Linux 电脑。
> 现在还附带一个**实验性 Linux 控制端** `uuremote-viewer`：在 Linux 上用 UU 账号远控官方 Windows / Mac 被控端或本项目主机
> （桌面、文件传输、终端、端口映射、远程协助，详见[下文](#实验性原生控制端uuremote-viewer)）。
> 控制端也支持连接官方 Linux 被控端的桌面。
> 没有桌面的**群晖 / NAS** 也能用 Docker 部署：[部署指南](docs/deploy-nas-docker.md)，镜像 [`ghcr.io/vallierdev/uu-remote-linux`](https://github.com/VallierDev/uu-remote-linux/pkgs/container/uu-remote-linux)。
>
> 这是个人兴趣项目，**与网易无关，也不是官方客户端**。如果网易认为本项目侵权或有不妥，
> 请在推特私信我 **[@ai_fengshou](https://x.com/ai_fengshou)**，我会第一时间自行下架。

<p align="center"><img src="docs/images/viewer-window.png" width="720" alt="Linux 控制端启动窗口：设备列表（设备名已打码）"></p>
<p align="center"><sub>Linux 控制端：设备列表（设备名已打码）</sub></p>

<p align="center"><img src="docs/images/main-window.png" width="620" alt="Linux 主机主窗口：远程协助与账号"></p>
<p align="center"><sub>Linux 被控端主窗口：远程协助与账号（设备 ID、验证码和账号已打码）</sub></p>

## 外观 / Appearance

启动器图标使用系统主题的符号图标，避免缺少 emoji 字体时显示方框。

Omarchy 4.6 或更新版本可在解压后的发行包或源码目录中运行以下命令，安装或修复启动图标：

```sh
./contrib/omarchy/install-icons.sh
```

脚本会补齐 Papercraft、Arcade 和 Original 的启动图标，保留已有的自定义模板。若启动项已有自定义图标，脚本只补齐缺少的变体。通过 `./install.sh` 升级旧版前，可先运行图标脚本来备份现有的发行包图标。备份保存在 `~/.local/state/uu-remote-linux/icon-backups/`（如设置了 `XDG_STATE_HOME`，则使用该目录），渲染失败时会还原。如果当前图标集没有这个应用的图标，可切换至 Papercraft、Arcade 或 Original 后重试。

已登录的图形主机会上报系统壁纸，供官方客户端的设备卡片在未连接时显示背景图（不是桌面窗口截图）。支持 GNOME/Cinnamon、KDE、Xfce 和 Hyprland 下的 Omarchy（自动跟随当前壁纸）；每 60 秒检查一次，内容不变则不重复上传。WebP 壁纸在上传前用 FFmpeg 转成 JPEG。其他桌面可用 `UU_WALLPAPER=/绝对路径/图片.png` 指定 PNG/JPEG/WebP；`UU_WALLPAPER_UPLOAD=0` 关闭。访客和无桌面模式跳过上报。协议依据与限制见 [设备壁纸上报](docs/wallpaper-protocol.md)。

在控制端的 **设置 → 常规 → 外观**，或主机 / 工具窗口的齿轮设置按钮中选择 **跟随系统 / 浅色 / 深色**（默认跟随系统）。
选择保存在 `$XDG_CONFIG_HOME/uuremote/theme`（默认 `~/.config/uuremote/theme`）。

<p align="center"><img src="docs/images/appearance-light.png" width="360" alt="浅色界面（虚构设备）"> <img src="docs/images/appearance-dark.png" width="360" alt="深色界面（虚构设备）"></p>

## 语言 / Language

启动时按以下顺序确定界面语言：

1. `UU_LANG=zh` 或 `UU_LANG=en`；
2. 控制端 **设置 → 常规 → 语言 / Language** 或主机主窗口底部「语言 / Language」中保存的选择（保存在 `~/.config/uuremote/language`，重启后生效）；
3. 系统区域设置：`LC_ALL` / `LC_MESSAGES` / `LANG` 以 `zh` 开头为中文，其余为英文。

```sh
UU_LANG=zh uuremote-viewer ui
UU_LANG=en uuremote-server
```

协议字段以及 UU 服务器返回的提示按服务器原文显示。

<!-- 截图占位：在官方客户端里远控 Linux 桌面的效果图。请自行截图并去掉账号、设备名等信息后放到
     docs/images/remote-desktop.png，再取消下面这行的注释。注意不要截入网易的图标和品牌素材。 -->
<!-- <p align="center"><img src="docs/images/remote-desktop.png" width="720" alt="用官方 Mac 客户端远控 Linux 桌面"></p> -->

## 它是什么

- 一个纯 Rust 写的 Linux 原生程序（不需要 Wine，也不需要任何 Windows/macOS 组件）。
- 用你自己的 UU 远程账号扫码登录后，这台 Linux 会出现在官方客户端的设备列表里，用法和 Windows 被控端一样。
- 只做**被控端**：用来控制别人的客户端，仍然是官方的 Mac / Windows / 手机 App。

## 已实现的功能

| 功能 | 说明 |
|---|---|
| 主窗口与扫码登录 | 一个窗口包含「本设备」（远程协助）和「账号」两部分：未登录时显示扫码二维码，登录后显示账号并可退出登录；也可用 `login --no-gui` 在终端扫码 |
| 远程协助（实验性） | 像官方客户端一样，把**设备 ID + 验证码**发给别人，对方在 UU「开始协助」里输入即可连接；登录前（访客身份）和登录后都能用，见下文 |
| 远程桌面 | H.264 视频，NVIDIA 显卡用 NVENC 硬件编码，否则用 libx264；查看端绘制本地鼠标，不会出现双光标 |
| 鼠标 / 键盘 | 绝对/相对移动、点击、滚轮、按键；修复了网络延迟导致的按键连发；Wayland 下可用 uinput 虚拟键鼠（不依赖键盘布局，见下文） |
| 手机按键映射 | 安卓 UU「按键映射」中的单键、组合键和鼠标按键通过现有桌面输入后端注入 |
| Mac 快捷键 | **推荐**：在 Mac 远控窗口菜单里关闭「使用 macOS 快捷键」，之后和在 Mac 上一样：Cmd+C/V/A/F/X/Z 是复制、粘贴、全选、查找、剪切、撤销（终端里 Cmd+C/V 自动变成 Ctrl+Shift+C/V），Ctrl+C 在终端里始终是中断。保持开启时，客户端会把 Cmd 和 Ctrl 都当成 Ctrl 发送：终端里 Ctrl+V / Cmd+V 自动转成粘贴，Ctrl+C 是中断，复制用 Cmd+Shift+C（X11） |
| 鼠标指针样式 | 远端指针形状实时同步（X11） |
| 剪贴板 | 双向文本同步；Wayland（`wl-clipboard`）额外支持图片双向同步（PNG / `CF_DIB` / `CF_DIBV5`），X11 与 Portal 暂仅支持文本；Wayland 手机输入法输入通过剪贴板兜底粘贴，见下文 |
| 观看模式批注 | 控制端观看模式下开启「批注」后画的笔迹显示在 Linux 屏幕上，并随画面传回控制端（X11，需要合成器；覆盖层不拦截鼠标）；关闭批注或断开连接时清除。已用 Mac 控制端 4.42.0 实测，手机控制端未测 |
| 画质 / 帧率 / 分辨率 | 自动、原画 20M、超清 8M、高清 2M、自定义；30/60/90/144 帧；X11 下切换分辨率会像官方 Windows 被控端一样真正修改桌面分辨率（xrandr，缺少该模式时自动添加；选「原始」或断开后恢复），`UU_DESKTOP_RESIZE=0` 改为仅由编码器缩放；Wayland 仍由编码器缩放 |
| 声音 | 采集系统声音（PulseAudio / PipeWire），Opus 编码传到控制端 |
| 文件传输 | 上传、下载（含文件夹）、新建文件夹、重命名、删除；iOS 直接上传使用默认接收目录（当前用户的主目录） |
| 终端 | 官方「终端」工具，PTY 会话，支持多会话、重命名、结束会话和列表自动刷新；重连后旧连接的输入和断开消息不会影响当前会话 |
| 锁屏与自动解锁 | 向控制端上报锁屏状态；开启「自动解锁被控端」后，通过 PAM 校验密码并解锁当前会话；Windows 控制端没有该入口，可开启主机侧兜底解锁（默认关，见「锁屏与自动解锁」） |
| 远程结束后自动锁屏 | 设置保存在本机，重连后依然生效 |
| 被控端静音运行 | 主机扬声器静音，控制端照常能听到声音；结束后恢复原来的音量设置 |
| 系统操作 | 锁屏、显示桌面、任务管理器（系统监视器）、重启、关机（既支持远控连接内的控制通道，也支持账号模式下通过信令推送响应设备列表「更多工具 → 重启/关机」；通过 `systemctl --no-ask-password reboot|poweroff` 执行，需要当前用户有 polkit 权限，通常本机有活动的图形会话即可，无权限时直接失败并记日志，不会在被控端弹出密码框；访客远程协助模式不响应信令电源推送） |
| 端口映射 | 官方「端口映射」工具：把控制端本地端口转发到 Linux 能访问到的地址（如 127.0.0.1:22）；`UU_PORT_MAPPING=0` 可关闭 |
| 多次重连 | 每个工具窗口独立连接，互不影响 |
| 无头服务器 | 没有显示器也能上线，提供终端、文件传输和端口映射；也可以用 Xvfb 虚拟桌面提供完整远程桌面（见下文） |
| 虚拟手柄（实验性） | 官方手机端「虚拟手柄」与 SDL 控制端转发的实体手柄，注入为内核级 Xbox 360 手柄（uinput，最多 4 个，X11/Wayland 通用）；游戏震动经 `gpd_vibration` 回传控制端（见下文） |

桌面连接建立、结束及服务启动时会清理遗留输入状态；旧连接的迟到事件不能影响新的桌面连接。
X11 清理当前已认证显示上的按下状态（包括无法区分来源的实际按键）；uinput 仅清理本服务虚拟设备，
Portal 仅作用于本服务获授权的会话。文件传输、终端等独立工具连接不触发桌面松键。

## 支持的 Linux 桌面

| 桌面环境 | 显示协议 | 状态 | 编译方式 |
|---|---|---|---|
| GNOME（Ubuntu 24.04） | X11 / Xorg | ✅ 实机长期使用，以上功能全部验收 | 默认 |
| KDE Plasma | X11 | ✅ 虚拟机测试通过 | 默认 |
| Xfce | X11 | ✅ 虚拟机测试通过 | 默认 |
| Cinnamon / MATE | X11 | ✅ 虚拟机测试通过 | 默认 |
| Hyprland | Wayland（wlroots 原生协议） | 🧪 实验性，虚拟机测试（部分功能受限，见下） | `--features wayland` |
| niri | Wayland（wlroots 原生协议） | 🧪 实验性，采集、文字输入及竖屏切换已实机验收，其余待验证（#55） | `--features wayland` |
| GNOME / KDE Plasma | Wayland（xdg-desktop-portal） | 🧪 实验性，验证范围与限制见下 | `--features wayland,portal` |

最后一列是源码编译方式；Release 预编译包已包含全部后端，直接使用即可（见[安装](#0-直接用-release-预编译包推荐x86_64)）。

GNOME Wayland 的 Portal/EIS 路径已在 Ubuntu 26.04、GNOME 50、单屏 4K/200% 缩放下验证画面和键鼠；锁屏冷连接自动解锁已用 Mac 和 iPhone 4.42.0 客户端实机验证，其余锁屏恢复及重连仍待验收。除 GNOME 的上述路径和 X11 外，其余桌面目前主要在虚拟机里测试。如果你在真机上遇到问题，欢迎[提交 issue](../../issues)，
请附上 `uuremote-server doctor` 的输出（v0.2.17 起；只含会话、后端、插件、权限、编码器等状态，不含账号、令牌或地址，可直接粘贴）和 `journalctl --user -u uuremote-native.service` 里的相关日志。

Wayland 下的限制：默认采集单屏，Hyprland 可按上文启用切屏；分辨率固定；Hyprland 原生后端默认使用双缓冲流水线 shm screencopy，控制端帧率设置会同步到采集节拍和编码器，但实际帧率仍受合成器、渲染和读回速度限制（旧串行路径在 2560x1600 曾测得约 16～22 帧；流水线只在虚拟机里测量过，不代表实机保证）；portal 后端暂不支持动态分辨率；GNOME 的屏幕唤醒与锁屏恢复见下；剪贴板只在控制端的远控窗口处于前台时同步。

官方 Mac UU 连接已解锁的 Portal 桌面时，主机会保留最新的握手请求（等授权期间总上限约 60 秒，Portal 就绪后再等原生剪贴板桥最多约 8 秒），等剪贴板桥可读写后再回复，避免客户端锁存无剪贴板能力；连接时若处于锁屏状态，为不阻塞自动解锁，主机会立即回复握手——若该桌面此前已获授 Portal 剪贴板权限（进程内会话或 `~/.config/uuremote/portal-permissions/` 中的能力标记），会直接声明剪贴板能力并在解锁后自动启用同步，否则先按无剪贴板降级回复；锁状态未知、剪贴板不可用或等待超时时也会降级按无剪贴板回复（此类降级连接如需剪贴板同步，解锁并授权后重新连接一次即可）。

**手机控制端触控（GNOME）**：Android/iOS 控制端在触控模式下把手指当作左键拖动发送，在桌面上会选中文字。Portal 后端下被控端按每次按下判断：0.45 秒内移动超过几个像素即平滑滚动（`NotifyPointerAxis`，内容跟随手指，终端里同样有效，最后一个事件让客户端可以惯性滑动）；按住不动则像鼠标拖动一样选中；短按为点击。此模式无需触摸屏授权。`UU_TOUCH_INPUT=touch` 改为把拖动按单指触控在 Portal 触摸屏上重放，门户提供触摸屏设备类型时被控端会一并申请；此前保存的授权只恢复键盘和指针，因此第一次拖动时会在后台再申请一次（GNOME 共享对话框，手机画面中也能看到，授权超时后自动关闭），同意同一显示器后无需重连即切换为触控。不会预先删除已保存的授权，每次运行最多申请一次。`UU_TOUCH_INPUT=0` 保持鼠标拖动。

**GNOME PBP 多屏**：若同一面板的两个输入在 GNOME 中报告相同的显示器身份，切到无法单独恢复授权的半屏时，首次需在本机选中该半屏。只要 GNOME 保留授权，会话可挂起供切回或重连复用。锁屏使该会话关闭后，会恢复到可用已保存授权的同组屏幕；若帧尺寸不同，需重新连接。为避免自动弹出授权窗口，这个半屏保留获准时的光标模式。

**Wayland 手机输入法打字与剪贴板**：Wayland 下手机端输入法提交的文字（`text_input`）优先通过虚拟键盘空闲键码上屏；GNOME（Portal）下，当前输入源为拉丁 xkb 布局且本机输入法未激活时，可打印 ASCII 直接以 keysym/uinput 输入（由 Mutter 选择按键和 Shift 层级）；当检测到 `fcitx5` 处于激活态（session D-Bus `org.fcitx.Fcitx.Controller1.State() == 2`）时，未锁屏桌面上的 ASCII 也会自动改走剪贴板粘贴，避免英文标点或字母被输入法拦截；其他文字、KDE 以及键码耗尽的环境自动通过「写系统剪贴板 + 触发 `Shift+Insert`（或 `UU_WAYLAND_PASTE_KEY=ctrl_v`）」兜底粘贴。VTE 终端的 `Shift+Insert` 粘贴的是 PRIMARY 选区，因此未激活输入法时 ASCII 改为直接输入。**注意**：此兜底过程会覆盖被控端原有的剪贴板内容，且会被双向同步回传到控制端剪贴板；设置 `UU_WAYLAND_TEXT=paste` 可强制未锁屏桌面上的手机端文字统一走剪贴板粘贴（兼容其他输入法框架或希望忽略输入法状态的场景，锁屏时仍保留按键输入），设置 `UU_WAYLAND_TEXT=0` 可完全关闭 Wayland 文字输入及该粘贴兜底。

GNOME 缩放桌面在使用 Portal 原生键鼠时，若支持 `ConnectToEIS` 和屏幕 `mapping_id`，通过同一授权会话的 EIS 接口注入输入，按匹配的区域与实际帧尺寸分别映射横纵坐标，没有固定分辨率或缩放倍率，可避免 `NotifyPointerMotionAbsolute` 在缩放时拒绝坐标。Portal 构建需要 libei ≥ 1.1。缺少 EIS 支持时保留旧输入路径及其既有缩放限制；其他初始化错误会明确报告并触发会话恢复。EIS 连接成功后全部输入统一使用 EIS。只采集画面或使用 uinput 时不会初始化 EIS；缺少可选的逻辑尺寸也不阻断采集。键盘沿用项目现有的 Windows VK → evdev 映射。恢复时保持编码器的采集帧尺寸不变，允许缩放后的逻辑尺寸变化。GNOME 显示配置变化后，已推流的 Portal 采集若持续「暂停且无有效格式」，会在关联通知后的 200 毫秒宽限结束后提前进入现有恢复流程；正常重协商恢复会取消提前判定，连续通知不会推迟同次异常的判定。未收到相关通知时保留五秒兜底；静态画面或有效格式下的暂停不会触发恢复。Ubuntu 26.04、GNOME Wayland 单屏 3840×2160 已实测保持连接切换 200%→166.67%→200%，恢复后画面持续更新且鼠标可控制全屏；切换期间会短暂停顿、黑屏后恢复，五秒是兜底判定阈值，并非总恢复时间。提前恢复的测量结果和验证范围见 [#35](../../pull/35)。此路径仍需实机验证锁屏恢复；多屏、连接中改变分辨率及旋转/镜像变换不属于本次修复范围。 捕获设置协议仍为版本 4：对客户端上报的分辨率统一使用像素坐标、DPR 为 1；Portal 逻辑尺寸仅用于本地输入映射。

GNOME Portal 的控制通道不再等待授权窗口或第一帧画面：先通知客户端当前选择桌面，再上报锁屏状态、接收官方客户端的「自动解锁被控端」请求。官方 Android 客户端需要桌面目标通知才会进入自动解锁流程，因此该通知不能等待采集就绪；真实屏幕尺寸、编码信息及采集权限仍按实际就绪状态上报。请在客户端启用自动解锁，使用当前 Linux 用户的登录密码；主机通过 PAM 验证后解锁当前 GNOME 会话、请求点亮屏幕，并恢复同一 Portal 会话中的画面、键鼠和剪贴板。首次授权或权限被撤销时仍需本机确认。物理或逻辑分辨率变化后需要重连。

桌面锁屏且尚未建立 Portal 时（冷连接），主机也会建立控制通道：上报锁屏状态并接受自动解锁，解锁后再恢复画面、键鼠和剪贴板。Portal 等待就绪期间，主机默认通过已协商的视频轨每秒发送一帧生成的纯黑画面，让官方 iPhone 客户端进入自动解锁流程，无需额外配置。Ubuntu GNOME Wayland 上已用官方 Mac 客户端验证；iPhone 4.42.0 的 H.265 冷连接完成了同一实验二进制「开启黑帧成功 → 关闭失败 → 再开成功」对照（[#29](../../issues/29)）。**局限**：黑帧不是真实 GNOME 锁屏画面，也不支持在锁屏界面操作原生键鼠；需要在 UU 客户端 控制中心 → 安全 → 自动解锁被控端 中启用自动解锁并输入密码。若本机没有已保存的 Portal 授权，解锁后仍需本机确认授权才能显示真实桌面。

**Windows 控制端的兜底解锁**：官方「自动解锁被控端」仅在 macOS / iOS / Android 控制端发起时生效，Windows 控制端不会发送解锁请求，桌面锁屏时只能停在黑帧。`uuremote-server set-unlock on` 开启主机侧兜底：每次桌面连接建立后延时 4 秒复查锁状态（安卓 / Mac 自己的自动解锁先跑，已解锁、状态未知、或本次连接已经发过解锁请求的都跳过——发过就说明控制端在走密码校验，密码被错时兜底也不会去绕过它），仍锁屏就以内置的 `loginctl unlock-session` 直接解除当前会话的锁屏，不做密码校验，随后恢复同一会话的画面、键鼠和剪贴板；日志只记结果（`Local unlock on connect: result=…`）。`host_settings.json` 里的 `local_unlock` 在每次桌面连接时读盘，写完下一条连接即生效，无需重启服务；`set-unlock off`（默认）恢复原行为。官方帮助文档口径：自动密码功能不支持 Windows 主控端发起（uuyc.163.com 被控端锁屏验证说明）。**安全提示**：开启后任何登录同一 UU 账号的设备连入桌面都会直接无密码解锁屏幕，是否开启由你决定（见「安全与隐私」）。

KDE Plasma（KWin）的 Portal 采集在锁屏后仍会继续。主机默认在锁屏时也打开采集，冷连接可以直接看到真实锁屏界面，并用远程键盘输入密码，不再只发黑帧（[#227](../../issues/227)、[#229](../../pull/229)）。`UU_LOCKED_CAPTURE=0` 关闭这一行为，回到黑帧和自动解锁的路径。KDE 判断依赖 systemd 用户环境里的 `XDG_CURRENT_DESKTOP` 或 `XDG_SESSION_DESKTOP`，两者都没有时回落到黑帧行为，可以手动设 `UU_LOCKED_CAPTURE=1` 开启。锁屏时 Portal 指针输入仍会被拦截，键盘通过 uinput 注入，可以输入密码。GNOME 不适用这一段，Mutter 在锁屏时关闭 Portal 会话，仍走上面的黑帧和自动解锁。

**前提**：锁屏冷连接能出图，要求已保存的 Portal 授权仍有效，或该调用方在 KDE 里已被永久授权；否则 Portal 会弹出授权框，而授权框在锁屏界面之后无人可点，只能收到黑帧（[#266](../../issues/266)）。xdg-desktop-portal 只从 `app-<id>.service` 形式的单元名推出调用方 app_id，默认的 `uuremote-native.service` 得到的是空串。已验证的做法：把服务以 `app-uu\x2dremote\x2dlinux.service` 单元名运行（app_id 为 `uu-remote-linux`），再执行 `flatpak permission-set kde-authorized remote-desktop uu-remote-linux yes`。也可以试设 `UU_PORTAL_APP_ID=uu-remote-linux`，主机通过 Portal Registry（xdg-desktop-portal ≥ 1.19）注册这个 app_id，尚未实机验证。改变 app_id 后，之前保存的 Portal 授权会失效，需要在本机重新授权一次。

**无人值守 / SSH 主机的首次 Portal 授权**：Portal 授权框必须由桌面会话本机确认，之后才会写入恢复令牌（可用 `uuremote-server doctor` 的 `portal consent cache` 确认是否已有缓存，仅统计数量、不读取令牌内容）。KDE Plasma 上主机在发起授权/恢复前会尝试调用 `kscreen-doctor --dpms on` 点亮已熄灭的屏幕，防止授权框弹在黑屏上；等待默认 120 秒（可通过 `UU_PORTAL_CONSENT_TIMEOUT_SECONDS`，30–900 秒调整），超时后主机通过 `SystemMetrics` 上报拒绝并在日志中提示确认本机弹窗或唤醒显示器。终端 / 文件传输 / 端口映射等工具连接开着时，也可以直接响应客户端的「进入桌面」（`SimpleAction 4`）升级启动同一 Portal 桌面会话，不再需要关闭工具窗口重连；若升级时 Portal 授权超时或被拒，仅退回工具模式，不影响当前终端或文件传输。

无需修改现有熄屏和锁屏设置。桌面会话存活期间，主机全程持有 GNOME 的 idle 抑制：空闲熄屏锁屏会终止 Portal 会话、掐断画面和输入，所以抑制随会话一直持有，锁屏、断开、初始化失败，或画面中断且重开失败时释放（健康判定看帧是否真的在送达，不只看 Portal 会话对象是否存活）。没有桌面会话时仍按原策略熄屏和锁屏，手动锁屏也继续生效。锁屏时停止 Portal 输入。KDE 下继续传输真实锁屏画面，GNOME 下隐藏真实画面并发黑帧。独立终端、文件传输和端口映射连接不依赖画面初始化，也不会因桌面重连被关闭。这一恢复路径已覆盖自动化协议与生命周期回归测试，锁屏冷连接后的自动解锁与采集恢复已用官方 Mac 和 iPhone 4.42.0 客户端在 GNOME 实机验证，熄屏等其余场景仍待验收；不支持从整机挂起或休眠状态通过现有控制通道唤醒。

锁屏状态优先通过系统 D-Bus 读取 logind 的 `LockedHint` 并监听变化，正常监测不按秒启动 `loginctl`。尚无图形会话时保持未知并继续监听，登录后由信号触发重新读取。每 30 秒通过 D-Bus 校验会话；D-Bus 异常时每 30 秒重试并使用带超时的 `loginctl` 回退查询，命令路径只解析一次。回退期间状态通知可能延迟；无法读取时保持未知。锁屏程序仍需正确上报 logind 状态，这不改变睡眠、锁屏或远程连接策略。

锁屏黑帧使用 FFmpeg 的 libx264/libx265 编码器（按已协商的 H.264/H.265 选择），硬件编码器可用并不代表这些软件编码器已安装。编码失败会明确记录日志。黑帧不改变采集权限或上报的真实屏幕尺寸；解锁或锁状态未知时暂停，采集就绪、拒绝或连接关闭时结束，再由真实视频接续同一条视频轨。对照实验与验证范围见 [#29](../../issues/29)、[#34](../../pull/34)。

原生 Wayland 后端需要合成器提供 `wlr-output-power-management` 才能唤醒已关闭的屏幕；缺少该协议不影响采集和编码。视频启动及运行期间，屏幕保活失败仅记录警告并在下轮重试，不终止视频；实际采集、编码或发送错误仍按原逻辑处理。

原生 Wayland 实验选项：`UU_WAYLAND_PIPELINE=0` 可关闭流水线做对照。`UU_WAYLAND_DMABUF=1` 启用可选的 DMA-BUF 采集，需要运行时 libgbm。`UU_WAYLAND_DMABUF_DEVICE` 可指定渲染节点，默认 `/dev/dri/renderD128`。仅支持显式线性修饰符、单平面 8-bit RGB，失败回退 SHM。FFmpeg 管线通过 GBM 映射读取采集帧，另可启用[进程内 VAAPI](docs/wayland-vaapi.md)直接导入 DMA-BUF。Radeon 680M 已用 Sway 和 Hyprland 虚拟输出验证 H.264 编码及回退。
首次连接时，桌面会弹窗请求「远程桌面 / 屏幕共享」授权，同意后会记住授权。

### 多显示器切换（实验性）

原生 Wayland 的绝对鼠标定位默认绑定正在采集的输出，修复双屏桌面下的点击偏移。uinput 可继续用于键盘、按键和相对移动。

设置 `UU_WAYLAND_MULTISCREEN=1` 后，手机端可选择并切换物理显示器；`UU_WAYLAND_OUTPUT` 指定默认屏幕。画面与绝对鼠标定位同步切换，支持不同分辨率、缩放和桌面位置。

X11 会话默认把所有显示器拼成一张画面。设置 `UU_X11_MULTISCREEN=1` 后，主机按 `xrandr --listmonitors` 列出各个显示器，控制端可选择其中一块，只采集该区域，绝对鼠标坐标加上该屏幕在桌面中的偏移；默认屏幕为主显示器，`UU_X11_OUTPUT` 可指定其他屏幕（如 `HDMI-1`）。显示器布局在主机启动时读取，改动后需重启服务。此模式下控制端的「分辨率」改为缩放画面，不再修改显示模式。实验性：目前只有单元测试与 Xvfb 虚拟显示器实测，尚未经官方客户端实机验收。

切屏复用同一条视频轨道，过渡期间暂停输入，发送新屏首帧后恢复；采集或编码失败、等待首帧超时会请求恢复原屏。Hyprland 在每次建立桌面连接时读取显示器清单，连接中也会检查插拔和分辨率、缩放、位置及方向变化。当前显示器拔出时会切到可用屏幕；没有可用屏幕时暂停画面和输入，直到有屏幕恢复。90°/270° 的非正方形竖屏会按旋转后的尺寸采集，绝对鼠标定位与画面对齐。180°、翻转和镜像屏幕暂未支持。已在 Omarchy / Hyprland 上用官方手机客户端实测 2560×1440（125%）与 1920×1080（133.33%）双屏切换及点击。

niri 会话在 `NIRI_SOCKET` 存在时直接通过 IPC 套接字查询已启用的显示器，并在每次建立桌面连接时与连接中检查显示器插拔、分辨率、缩放、位置及 0°/90°/180°/270° 旋转变化（当前显示器拔出时自动切到可用屏幕，没有可用屏幕时暂停画面与输入直到恢复）；镜像变换暂不支持。三屏切换、90° 竖屏画面与点击，以及手机向 Codex 输入中文已在 CachyOS + niri 实测。

## 尚未实现 / 不支持

| 功能 | 状态 |
|---|---|
| 多显示器切换 | niri / Hyprland 原生 Wayland 后端与 X11（`UU_X11_MULTISCREEN=1`）实验性支持，见上文 |
| 真彩（4:4:4） | 支持（v0.1.15）：NVENC / libx264 的默认 FFmpeg 管线输出 H.264 High 4:4:4；`inproc-av` 原生 NVENC 输出 H.264 High 4:4:4 / HEVC FRExt；VAAPI 管线仍为 4:2:0，并如实回报给客户端 |
| HDR | 未实现 |
| 超级屏 / 虚拟显示器 | 未实现 |
| 被控端防窥模式 | 实验性：KDE Plasma Wayland（portal）支持隐私屏保和关屏，Mac 4.43.0 已验证不启用、隐私屏保、关闭显示屏三种状态回显；`UU_PRIVACY_AUTO=picture` / `screen-off` 可在桌面连接时自动开启。GNOME Wayland（portal）仅支持通过 Mutter 关屏，被本机或远程输入点亮时主机会再次关屏，完整远控尚未验收。X11 会话支持关屏（`xrandr` 把每个输出的 gamma/亮度归零，物理屏变黑而采集画面不变），只支持关屏、不支持壁纸，会覆盖夜间模式等自定义 gamma，本地键鼠不会被禁用。主机会记住控制端上次的选择，设 `UU_PRIVACY_REMEMBER=1` 后才在下次桌面连接时自动套用；见 [docs/privacy-screen.md](docs/privacy-screen.md) |
| 麦克风（控制端声音传到被控端） | 实验性：Opus → 虚拟麦克风，需 `UU_MICROPHONE=1`；支持 PulseAudio / PipeWire-pulse，见 [说明](docs/remote-microphone.md) |
| 魔兽世界排队提醒等插件 | 不支持，会明确告诉客户端「无插件」 |
| Linux 系统登录界面 | 还不支持控制开机后的系统登录界面（还没有人登录 Linux 桌面时）；这种情况可以用无头模式或虚拟桌面（见下文）。注意：这里说的是 Linux 系统登录，**不登录 UU 账号**现在可以通过「远程协助」使用 |
| 跨运营商 / 受限网络的中继连接 | 已接入官方下发的 ICE 服务器，但复杂网络环境未充分测试 |
| 作为控制端（在 Linux 上控制别的电脑） | 🧪 实验性 `uuremote-viewer`，见[下文](#实验性原生控制端uuremote-viewer) |

## 安装

### 0. 直接用 Release 预编译包（推荐，x86_64 / aarch64 / loongarch64）

**Ubuntu / Debian（v0.2.18 起）**：下载 `uu-remote-linux_<版本>_amd64.deb`（ARM64 选 `arm64`，龙芯选 `loong64`）后：

```sh
sudo apt install ./uu-remote-linux_<版本>_amd64.deb
uuremote-server login                                   # 用 UU 远程 App 扫码
systemctl --user enable --now uuremote-native.service   # 随图形会话启动
```

deb 会安装程序、插件、用户级 systemd 服务和应用菜单图标，并通过依赖自动装上 FFmpeg；uinput 权限不会自动开启（见第 5 步）。
GNOME / KDE 会把显示环境自动传给服务；Xfce 等不传的桌面需按第 4 步补 `DISPLAY`。

**其他发行版**：从 [Releases](../../releases/latest) 下载 `uu-remote-linux-<版本>-x86_64-linux.tar.gz`（ARM64 选 `aarch64-linux`，龙芯选 `loongarch64-linux`），解压后用普通桌面用户（不要 root）运行：

```sh
cd uu-remote-linux-<版本>-x86_64-linux
./install.sh          # 加 --yes 不询问；--no-ffmpeg 只检查不安装
```

脚本把程序和插件装到 `~/.local`，写入用户级 systemd 服务（已有则保留），并检查 FFmpeg（需带 libx264，否则客户端会一直停在「正在传输画面」）。
安装器会报告磁盘上的版本、默认用户服务中运行的版本（可识别时）和「本机」窗口的进程匹配状态。若提示服务仍在运行升级前的程序，
请等远控会话结束后执行 `systemctl --user restart uuremote-native.service`。可随时用 `uuremote-server doctor --upgrade-status` 复查。
在 Omarchy 上升级时，脚本会保留已有的主题图标链接。
在 Omarchy 上安装或升级同时包含主机和控制端的 tarball 时，应用菜单默认只显示控制端。要打开主机窗口，
可点控制端的「本机 → 打开主机窗口」，或运行 `uuremote-server show`。安装或升级时加 `--show-host-launcher` 可同时显示两个入口。
仅含主机的包和其他桌面按原规则显示。
缺 FFmpeg 时经 sudo 用 apt / pacman 安装；Fedora 需先启用 RPM Fusion，openSUSE 需 Packman 源，脚本只提示命令、不替你添加第三方源。
服务启动时和每次有人连接桌面时都会检查 FFmpeg：不可用就记 error，并弹桌面通知（没有通知服务时打开主窗口，顶部红字提示安装方法，最多每 5 分钟一次）；装好后重新连接即可，不用重启服务。

同一个包支持 X11、Hyprland 等 wlroots 合成器和 GNOME/KDE Wayland：程序启动时按当前会话自动选择后端，只在 Wayland 会话里
才加载对应的 `libuu-*.so`，X11 用户不需要任何 Wayland 库。系统要求：

| 会话 | 要求 |
|---|---|
| X11 | glibc ≥ 2.35（Ubuntu 22.04、Debian 12 及更新） |
| Hyprland / Sway / niri 等 wlroots | 同上，另需 `libwayland-client`、`libxkbcommon`（Wayland 桌面自带） |
| GNOME / KDE Wayland | glibc ≥ 2.39（Ubuntu 24.04、Fedora 40、Debian 13 及更新），以及 libei ≥ 1.1、PipeWire |

**老系统兼容包（glibc ≥ 2.28）**：深度/UOS V20、Debian 10 等 glibc 低于 2.35 的系统，请下载 `uu-remote-linux-<版本>-<x86_64|aarch64>-linux-glibc2.28.tar.gz`，
解压后同样运行 `./install.sh`。它在 Debian 10 上构建，只含 X11 被控端（无 Wayland 插件和实验控制端），发版后约半小时附到 Release。

**龙芯（LoongArch64）**：每次发版都会构建 `uu-remote-linux_<版本>_loong64.deb` 和 `uu-remote-linux-<版本>-loongarch64-linux.tar.gz`，
用法和上面完全一样。产物按 glibc 2.38 链接，已在 Deepin 23.1 的 3A6000 上实测可用。
注意两点：

- **架构名不通用**：Debian 系用 `loong64`，AOSC 等发行版用 `loongarch64`；本项目的 deb 固定为 `loong64`，非 Debian 系发行版请用 tar.gz。
- **GNOME/KDE portal 不可用**：`libuu-portal.so` 能编出来（编译期用的是 Deepin 25 的 libei-dev），但 Deepin 23 的软件源里没有
  `libei1`，插件加载失败，因此 GNOME/KDE Wayland 会话在这个系统上只能退到 X11 会话。X11 和 wlroots（Hyprland 等）路径完整可用。

插件放在 `uuremote-server` 同目录、`../lib/uu-remote-linux/`、`~/.local/lib/uu-remote-linux/` 或 `/usr/lib/uu-remote-linux/` 都能找到
（`UU_ENGINE_DIR` 可指定）。缺库或版本太旧时日志会写明原因。之后从第 3 步「登录」继续；其他架构请按下面源码编译。

### NixOS / Nix（Flake）

仓库根目录提供了 `flake.nix`（包 `uu-remote-linux` 与 NixOS 模块 `nixosModules.default`），包装脚本会为 `uuremote-server` 与 `uuremote-viewer` 自动附带可用的 `ffmpeg`。

**NixOS（推荐）**：在系统 flake 中引入本仓库并导入模块（模块已自带 overlay，无需手动配置 `nixpkgs.overlays`）：

```nix
# flake.nix
{
  inputs.uu-remote-linux.url = "github:VallierDev/uu-remote-linux";

  outputs = { nixpkgs, uu-remote-linux, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      modules = [
        uu-remote-linux.nixosModules.default
        {
          services.uu-remote-linux = {
            enable = true;
            # 可选（大多数 Wayland 桌面建议开启）：授予当前座位用户 /dev/uinput 权限。
            # 注意：该权限允许向整个 seat 注入输入（含锁屏与登录界面）。
            uinput.enable = true;
            # 可选：需要进程内 NVENC / VAAPI 时启用 inproc-av
            # package = pkgs.uu-remote-linux.override { withInprocAv = true; };
            # 可选：写入 systemd 用户服务的环境变量
            # settings.UU_DESKTOP_BACKEND = "wayland";
          };
        }
      ];
    };
  };
}
```

重建系统后，在图形会话里运行 `uuremote-server login` 扫码，再确认用户服务状态与诊断输出：

```sh
uuremote-server login
systemctl --user status uuremote-native.service
uuremote-server doctor
```

**独立包（非 NixOS 模块）**：可直接 `nix run github:VallierDev/uu-remote-linux` 试跑，或 `nix profile install github:VallierDev/uu-remote-linux` 安装。安装后在图形会话里登录，并按第 4 步模板创建 `~/.config/systemd/user/uuremote-native.service`（将 `ExecStart` 改为 `%h/.nix-profile/bin/uuremote-server`）：

```sh
uuremote-server login
systemctl --user daemon-reload
systemctl --user enable --now uuremote-native.service
```

### 1. 依赖（Ubuntu / Debian）

```sh
sudo apt install build-essential pkg-config \
    libx11-dev libxext-dev libxtst-dev libxfixes-dev \
    libgtk-3-dev ffmpeg
# 可选：Wayland 后端
sudo apt install libwayland-dev libxkbcommon-dev wl-clipboard
# 可选：GNOME/KDE portal 后端
sudo apt install libglib2.0-dev libpipewire-0.3-dev libei-dev
# 可选：inproc-av 的 VAAPI/DRI3 引擎编译所需（libva 本体运行时加载）
sudo apt install libva-dev libgbm-dev libx11-xcb-dev libxcb-dri3-dev libxcb-damage0-dev libx264-dev
# inproc-av 的进程内音频采集与 Opus 编码
sudo apt install libpulse-dev libopus-dev
```

- 需要 Rust 工具链（<https://rustup.rs>）。
- `libgtk-3-dev` 是可选的：没有 GTK 时只能在终端里扫码登录（也可以设置 `UU_NO_GTK=1` 主动关闭登录窗口）。
- NVIDIA 显卡用户需要使用带 `h264_nvenc` 的 FFmpeg，否则自动回落到 CPU 编码（libx264）。
- FFmpeg 要求的 NVENC API 版本由编译时的 nv-codec-headers 决定。例如 Arch 的 FFmpeg 9 对着 nv-codec-headers 13.1 编译，需要 610 及以上驱动；Pascal（GTX 10 系）驱动最高 580，只有 NVENC API 13.0，日志会出现 `Driver does not support the required nvenc API version`，于是回落 CPU。可对着 nv-codec-headers 13.0 另编一份 FFmpeg 装到独立目录，在 `config.json` 里用 `ffmpeg_root` 指向它（#230）。

### 2. 编译

```sh
cargo build --release                         # X11
cargo build --release --features wayland      # + Hyprland
cargo build --release --features wayland,portal   # + GNOME/KDE Wayland
```

控制端的 `viewer-ffmpeg` 只支持 **FFmpeg 6.x**（`pkg-config --modversion libavcodec` 为 60.x）；FFmpeg 7 及以上会在依赖 `ffmpeg-sys-next` 里报 `avfft.h file not found`（#63）。
服务端可选的 `--features inproc-av` 在 X11 下提供进程内编码：不链接 FFmpeg 开发库，NVENC 运行时加载 NVIDIA 驱动库（`libcuda.so.1`、`libnvidia-encode.so.1`，需要支持 NVENC API 12.1 的驱动，530 及以上），VAAPI 运行时加载 `libva.so.2`/`libva-drm.so.2`。截屏与编码尺寸一致时 NVENC 直接读取 XShm 缓冲，省去一次主机到显存的拷贝；VAAPI 在同一特性下也进程内运行（DRI3 DMA-BUF 零拷贝，无 DRI3 时 XShm 上传，VPP 转 NV12 后送 VCN，支持 H.264/H.265）。CPU H.264 编码（非 4:4:4，且未设置 `UU_CAPTURE=grab`）也使用进程内 libx264：编译需要 `libx264-dev`，运行时通过 dlopen 加载 libx264，初始化失败时回退到外部 FFmpeg 进程。其他 CPU 编码及 `UU_CAPTURE=grab` 仍走外部 FFmpeg 进程；进程内硬件编码启动失败时先回退到对应的 FFmpeg 进程管线，再回退到 CPU。默认构建和预编译包都不需要该特性。

CPU H.264 默认 GOP 为 0.5 秒；`UU_VIDEO_GOP_SECONDS=2` 可选择 2 秒以减少关键帧开销，但可能延长丢包恢复等待。该变量覆盖所有编码路径，接受大于 0 且不超过 10 的有限秒数，非法值使用各路径默认值。

GNOME/KDE Wayland 的进程内编码用 `cargo build --release --features wayland,portal,inproc-av` 配合 `set-encoder vaapi` 启用，目前仅支持 Portal + VAAPI。
`UU_PORTAL_DMABUF=0` 禁用 DMA-BUF、改用进程内上传；`UU_VIDEO_PIPELINE=process` 恢复外部 FFmpeg 管线。

### 3. 登录

在图形桌面里运行：

```sh
./target/release/uuremote-server login
```

用手机上的 **网易 UU 远程 App** 扫码并确认即可。登录信息只保存在本机的
`~/.config/uuremote/config.json`（权限 0600）里。

登录状态查询失败或达到 60 秒请求超时不代表二维码已过期，也不代表手机已经确认。程序保留官方客户端的刷新策略：查询出错后点击「刷新二维码」（终端按回车；无窗口且无终端时 60 秒后刷新）。二维码请求诊断只包含请求阶段、错误类别、耗时、HTTP/API 状态及最后已知扫码状态，不输出票据、URL 或响应内容；`connect` 类别本身不能确定是 DNS、TLS 还是代理问题。

这个文件里还有本机的设备身份（`device_id`、`client_id`、`system_id`），重装软件和重新扫码登录都会沿用它。**不要在机器之间拷贝 `config.json`，也不要从带着家目录的快照/数据盘克隆出第二台主机**：同一身份的两个主机实例（不论在同一台还是不同机器上）会互相把对方踢出房间，日志表现为每隔几秒出现 `Cloud room leave without peer identifier` 并反复重连，控制端一连就断。克隆或拷贝出来的机器先停掉服务，删掉配置里这三个键和 `token`、`csrf`、`user_id`，再运行 `uuremote-server login` 注册为新设备。同一台机器上残留的旧实例（例如以前手动启动的 `~/.local/bin/uuremote-server`）也会这样，`uuremote-server doctor` 发现多个主机实例时会提示。

### 4. 作为用户服务常驻

`~/.config/systemd/user/uuremote-native.service`：

```ini
[Unit]
Description=UU Remote Linux host (unofficial)
After=graphical-session.target
PartOf=graphical-session.target

[Service]
Environment=RUST_LOG=info
# GNOME/KDE 等桌面会把 DISPLAY / WAYLAND_DISPLAY 导入用户管理器，并启动 graphical-session.target
ExecStart=%h/.local/bin/uuremote-server
Restart=always
RestartSec=5

[Install]
WantedBy=graphical-session.target
```

```sh
install -Dm755 target/release/uuremote-server ~/.local/bin/uuremote-server
systemctl --user daemon-reload
systemctl --user enable --now uuremote-native.service
journalctl --user -u uuremote-native.service -f   # 看到 availability=Some("ready") 即上线
```

如果还没有登录，服务会自动在桌面上弹出扫码窗口。

Xfce、i3 等不启动 `graphical-session.target` 的桌面，按上面的写法开机不会自启：把 `[Install]` 改成 `WantedBy=default.target`，
并加上 `Environment=DISPLAY=:0`（按实际显示器填写），再重新 `enable`。下文的无头模式、虚拟桌面也要用 `default.target`。

### 5. Wayland 下使用 uinput 虚拟键鼠（推荐）

Wayland（尤其是 GNOME/KDE portal）下，默认的键鼠注入要经过 portal 授权，部分键盘布局下还会丢符号（比如下划线）。
允许当前登录用户访问 `/dev/uinput` 后，服务会自动改用内核级虚拟键盘和鼠标，发送物理按键码：

```sh
echo 'KERNEL=="uinput", SUBSYSTEM=="misc", OPTIONS+="static_node=uinput", TAG+="uaccess"' | \
    sudo tee /etc/udev/rules.d/60-uu-remote-linux-uinput.rules
sudo udevadm control --reload && sudo udevadm trigger --name-match=uinput
```

`uaccess` 只把权限给当前坐在这台机器前的登录用户。`UU_INPUT_BACKEND=uinput|native` 可以强制指定后端。
X11 默认继续用 XTest，因为它能正确处理网络延迟下按住不放的按键。

uinput 的 ASCII 文本映射依赖 X11/XWayland XKB；不可映射的文字保留原有文字输入/剪贴板路径。

### 虚拟手柄（实验性）

官方手机端的「虚拟手柄」，以及 SDL 控制端转发的实体手柄（`UU_VIEWER_NATIVE_GAMEPAD=1`），都通过现有桌面 CONTROL 通道发送 `gpd_*` 消息；被控端把它们注入为内核级 Xbox 360 手柄（udev 里显示为 "Microsoft X-Box 360 pad"，SDL2/Steam 按内置 xpad 映射识别）。最多 4 个手柄；X11 与 Wayland 桌面同样可用——键鼠后端不变，手柄独立走内核注入。游戏的双马达震动按官方 `gpd_vibration` 回传控制端。需要上文第 5 步的 /dev/uinput 权限；`UU_GAMEPAD=0` 整体关闭，`UU_GAMEPAD_RUMBLE=0` 只关震动。协议证据见 [docs/deckpad-native-gamepad.md](docs/deckpad-native-gamepad.md)。

## 远程协助与主窗口（实验性）

和官方客户端的「远程协助」一样：本机显示**设备 ID** 和**验证码**，把它们发给信任的人，对方在 UU 远程的「开始协助」里输入即可控制本机。

- **未登录**：启动后直接显示主窗口，用访客身份提供远程协助，同时显示扫码登录二维码。扫码登录后自动切换到账号模式。
- **已登录**：本机出现在你的设备列表里，可以直接连；远程协助也照常可用（同一设备 ID）。服务在后台运行时窗口默认隐藏，用 `uuremote-server show` 或应用菜单里的「UU 远程 Linux 主机」打开。关闭窗口只是隐藏，不会停止服务。
- **托盘图标**：后台运行时顶栏/任务栏有托盘图标，菜单里可以「打开主窗口」、切换「允许他人远程协助」、「退出」。GNOME 需要 AppIndicator 扩展（Ubuntu 自带），Xfce / Cinnamon / KDE 直接可用。从托盘退出会停止 `uuremote-native.service`，之后从应用菜单打开会重新启动服务。
- **设置**（与官方一致）：「允许他人远程协助」开关（默认关闭）；验证方式：仅临时验证码 / 仅自定义验证码（8–16 位，需同时包含字母和数字） / 两种都可以；临时验证码自动刷新：每次远控结束 / 每小时 / 每 12 小时 / 每 24 小时 / 不刷新；ID 和验证码旁各有「复制」按钮。设置保存在本机配置文件（0600）。
- **只在本机窗口显示**：验证码不会写进日志。没有图形界面时，单独运行 `uuremote-server assist` 会在终端显示（`allow` / `deny` / `reset` / `mode …` / `refresh …` / `off`）。
- **安全**：拿到 ID 和验证码的人可以完全控制这台电脑（桌面、文件、终端）。只发给信任的人，用完关掉开关或刷新验证码。

安装应用菜单图标（可选）：

```sh
install -Dm644 packaging/common/desktop/uu-remote-linux.svg ~/.local/share/icons/hicolor/scalable/apps/uu-remote-linux.svg
install -Dm644 packaging/common/desktop/uu-remote-linux.desktop ~/.local/share/applications/uu-remote-linux.desktop
install -Dm644 packaging/common/desktop/uu-remote-linux-viewer.desktop ~/.local/share/applications/uu-remote-linux-viewer.desktop
```

验证情况：访客身份下的连接、错误验证码拒绝、用完换码、关闭后不可连接、登录与退出登录的切换，已用官方 Mac 客户端实测通过。
**登录状态下的远程协助尚未用另一个账号实测**（同一账号的设备不能互相发起远程协助，这是官方限制）。

## 没有显示器的服务器

**无头模式**：只要终端、文件传输和端口映射，不需要图形界面。在服务里加 `Environment=UU_DESKTOP_BACKEND=none`，
把 `[Install]` 改成 `WantedBy=default.target`（无人登录时 `graphical-session.target` 不会启动），再执行 `loginctl enable-linger $USER`，这样开机后不用登录，systemd 用户服务（以及 `XDG_RUNTIME_DIR`、用户 D-Bus）也会自动启动。
无头模式下控制端点「远程桌面」会一直显示正在连接，这是正常的。首次登录用 `uuremote-server login --no-gui` 在终端里扫码。

**群晖 / NAS（Docker）**：没有桌面的 NAS 可以用容器运行无头模式（文件传输、终端、端口映射）。
镜像 [`ghcr.io/vallierdev/uu-remote-linux`](https://github.com/VallierDev/uu-remote-linux/pkgs/container/uu-remote-linux)，
**部署步骤见 [群晖 / NAS 部署指南](docs/deploy-nas-docker.md)**。已在群晖 DSM 7.3（x86_64）上实测三项功能。

**Mac 终端粘贴文件**：使用 Ghostty 通过 UU 端口映射连接 SSH 时，可安装
[Mac SSH 粘贴助手](contrib/macos-ssh/README.md)。在 Finder 复制文件后按 Command-V，
助手先通过同一个 SSH 别名上传文件，再插入服务器路径；普通文本和鼠标报告正常透传。
Ghostty 标题栏和进度条显示上传进度、已传大小、速度和耗时。
这是可选的 Mac 端工具，不会改变官方 UU 内置终端；暂不支持文件夹、拖放或原始截图剪贴板。

**虚拟桌面**：需要完整的远程桌面时，用 Xvfb 创建一块虚拟屏幕，再在上面跑一个桌面环境（推荐 Xfce）：

```sh
sudo apt install xvfb xauth x11-utils dbus-x11 dbus-user-session xfce4      # 或其他桌面环境，用 UU_VIRTUAL_SESSION 指定
install -Dm755 contrib/virtual-desktop/uu-virtual-desktop ~/.local/bin/uu-virtual-desktop
install -Dm644 contrib/virtual-desktop/uu-virtual-desktop.service ~/.config/systemd/user/uu-virtual-desktop.service
install -Dm644 contrib/virtual-desktop/virtual-display.conf ~/.config/systemd/user/uuremote-native.service.d/virtual-display.conf
loginctl enable-linger $USER
systemctl --user daemon-reload && systemctl --user enable --now uu-virtual-desktop.service
systemctl --user restart uuremote-native.service
```

虚拟屏幕默认是 `:99`、1920x1080。Xvfb 没有 GPU 加速，流畅度比真实显示器略差；有 NVIDIA 显卡时视频仍然用 NVENC 编码。
脚本会把 `DISPLAY` 导入 systemd 用户会话，这样通过 D-Bus 启动的程序也会显示在虚拟屏幕上；
如果这台机器同时还有真实的桌面会话，请设 `UU_VIRTUAL_BUS=private`，避免影响真实桌面。

想让 NVIDIA/AMD 显卡在不接显示器时也正常输出画面（而不是用 Xvfb），可以用假显示器插头（HDMI 诱骗器），
或者用内核参数 `drm.edid_firmware=` 加载 EDID 文件，再按普通 X11 桌面的方式安装。

## 配置

常用环境变量：

| 变量 | 作用 |
|---|---|
| `UU_CONFIG` | 配置文件路径（默认 `~/.config/uuremote/config.json`） |
| `UU_BASE_URL` | 云端 API 基础地址（默认 `https://api.nrd.nie.163.com`）；配置文件中对应 `base_url`，环境变量优先；已设置但无效（如缺少 `https://`）时报错；扫码登录成功后会把所用地址写入配置文件的 `base_url`，使不带该变量启动的被控端服务把凭据发往同一服务器。长期使用请只写配置文件的 `base_url`，不要在 systemd unit 里设置本变量：它会覆盖配置文件，若与登录时所用地址不同，凭据会被发往另一台服务器 |
| `UU_CLIENT_VERSION` | 上报给网易云端的客户端版本号（`x-param-vn` 与 User-Agent），被控端与控制端共用默认值 `4.50.0.6652`。配置文件中对应 `client_version`，也支持写入 `~/.config/uuremote/env.conf` 持久化，环境变量优先。若控制端提示「被控端版本过低 / 版本较低」或出现版本拒绝，可与 `UU_VERSION_CODE` 同步覆盖为最新公开版。 |
| `UU_VERSION_CODE` | 上报给网易云端的客户端版本代码（`x-param-vc`），被控端与控制端共用默认值 `6652`。配置文件中对应 `version_code`，接受字符串或非负整数，也支持写入 `~/.config/uuremote/env.conf`，环境变量优先。覆盖版本时请使用同一发行版的版本号和版本代码。 |
| `UU_DESKTOP_BACKEND` | `auto` / `x11` / `wayland` / `portal` / `kms`（实验性特性） / `none`（无头模式） |
| `UU_DESKTOP_RESIZE=0` | X11 下控制端切换分辨率时不改桌面分辨率，只缩放编码画面 |
| `UU_NVENC_RGB=0` / `=1` | NVENC 直接编码 BGRA（省 CPU）。显示器接在 NVIDIA 卡上时默认关闭（同卡合成时直吃反而更慢），`0` 强制关，`1` 强制开 |
| `UU_WAYLAND_MULTISCREEN=1` | 启用 Hyprland / niri 物理显示器切换（默认关闭） |
| `UU_WAYLAND_OUTPUT` | 原生 Wayland 默认采集输出名称，例如 `HDMI-A-1` |
| `UU_X11_MULTISCREEN=1` | X11 下按显示器分别选择和采集（实验性，默认关闭，需要 `xrandr`） |
| `UU_X11_OUTPUT` | X11 默认采集的显示器名称（`xrandr --listmonitors`），默认主显示器 |
| `UU_WAYLAND_NO_VIRTUAL_KEYBOARD=1` | 原生 Wayland 不创建虚拟键盘（如 Denial 只把它给自己的输入法），键盘改走 uinput。合成器没有 wlr-virtual-pointer 时鼠标也自动改走 uinput（#72） |
| `UU_INPUT_BACKEND` | `auto`（默认，Wayland 下可用时用 uinput）/ `uinput` / `native` |
| `UU_KEY_REPEAT_DELAY_MS` | Wayland / uinput 高延迟防误连发（默认关闭，正整数毫秒如 `600`，范围 100–5000；#135）：非修饰键按 40 ms 短脉冲释放，避免 RTT 抖动延迟松键时触发合成器自动连发；超过该阈值仍按住则按 `UU_KEY_REPEAT_RATE`（默认 `20` 次/秒，范围 0–60，`0` 仅防误连发不连发）由主机合成短脉冲连发，避免与 `wl_keyboard.repeat_info` 叠加；修饰键不受影响 |
| `UU_GAMEPAD` | 被控端虚拟手柄：默认开启；`=0` 时丢弃 `gpd_*` 输入。需 /dev/uinput 权限（上文 uaccess 规则），X11 桌面同样可用 |
| `UU_GAMEPAD_RUMBLE` | 手柄震动回传：默认开启；`=0` 时虚拟手柄不注册力反馈，游戏显示为无震动 |
| `UU_PORTAL_CURSOR_MODE` | 启动时的光标模式：`embedded` 让合成器把指针画进抓屏流，默认隐藏。运行中按客户端发来的相对/绝对位移自动切换；每次切换重建一次 portal 会话，画面和输入短暂中断 |
| `UU_TERMINAL_SHORTCUTS=0` | 关闭终端窗口里的 Ctrl+V 粘贴转换 |
| `UU_MAC_SHORTCUTS=0` | Mac 控制端：Command 立即作为 Super 透传，不再延迟、不把 Cmd+C/V/A/F/X/Z 转成 Ctrl（niri/Hyprland/Sway 等用 Super 的窗口管理器） |
| `UU_VIDEO_ENCODER` | `cpu` 强制 CPU；`vaapi` 显式启用 Intel/AMD 硬编；`nvenc` 强制 NVENC；未设置或 `auto` 时后台探测（每个候选编码一帧，限时 3 秒）。有 NVIDIA 驱动时顺序是 NVENC → CPU；没有 NVIDIA 时只有 CPU，不探测。探测未完成就建流则沿用旧规则（有 NVIDIA 用 NVENC，否则 CPU）。自行编译的 `--features inproc-av` 上，仅 X11 会先走进程内引擎：外部 FFmpeg 探测失败时记为 `native_unprobed`，沿用旧规则（NVENC）；Wayland、portal、KMS 回退 CPU。只有 CPU 时跳过探测，记为 `not probed (only candidate)`。探测成功和这种只含 CPU 的跳过会缓存到 NVIDIA 是否存在发生变化为止（`/proc/driver/nvidia/version` 或 `/dev/nvidia0`）。之后的桌面连接在后台再探测一次（不挡住这一路，仍用缓存的编码器）。NVENC 探测失败、选用 CPU 时只缓存 10 分钟；到期后下一次桌面连接同样在后台再探测一次，再次失败则重新计 10 分钟。显式 `cpu` / `vaapi` / `nvenc` 不启动探测。`native_unprobed` 不算失败缓存。优先级低于 `host_settings.json` 里非 `auto` 的 `video_encoder`。VAAPI 要等 #33 解决后才会进入 auto |
| `UU_VAAPI_BUFFER_MS` | VAAPI 的 VBV 缓冲（10–1000 ms，仅 `UU_VIDEO_ENCODER=vaapi` 时生效）；高分辨率下关键帧被压糊时用它换稳定画质 |
| `UU_NVENC_BUFFER_MS` | NVENC 的 VBV 缓冲（10–1000 ms，仅 NVENC 生效，含进程内引擎）；默认与 libx264 相同，取 1 秒码率上限并限制在 500–8000 kbit，高分辨率关键帧不再被压糊、按 GOP 周期闪烁（#103）。弱网下想要更小的低延迟缓冲可设小值（如 `50`） |
| `UU_VIDEO_FPS_ADAPT=1` | 弱网自适应帧率（默认关闭）：码率上限已降到 800k 仍持续拥塞时逐级降帧（60→45→30…），恢复后再升回。跨境/丢包链路上升级后仍花屏、发糊时建议开启（#259） |
| `UU_PORTAL_APP_ID=uu-remote-linux` | 通过 Portal Registry 注册调用方 app_id（默认不注册，app_id 为空）。用于在 KDE 给这个 app_id 永久授权，锁屏冷连接时不再弹授权框；改变后需在本机重新授权一次（#266，实验性） |
| `UU_FFMPEG_ROOT` | 使用指定目录下的 FFmpeg |
| `UU_AUDIO=0` | 关闭声音转发；`UU_AUDIO_SOURCE` 指定 PulseAudio 采集源 |
| `UU_LOGIN_WINDOW=0` | 凭证缺失时不自动弹出登录窗口 |
| `UU_REMOTE_ASSIST=0` | 关闭远程协助（未登录时也不再以访客身份提供协助） |
| `UU_ASSIST_ALLOW=1` | 启动时就允许他人远程协助（覆盖窗口里保存的开关状态） |
| `UU_PORT_MAPPING=0` | 关闭端口映射（对应官方被控端的开关） |
| `UU_WOL_HELPER=1` | 实验性：让这台主机像官方 Windows 被控端一样充当「远程开机」辅助设备——登录后向网易上报本机局域网信息，收到云端唤醒请求时向同一局域网发送唤醒包（已在 NAS 上的无头 Linux 主机配合官方 iOS 控制端实测可远程开机） |
| `UU_WOL_TARGET=1` | 实验性：将这台 Linux 主机注册为「远程开机」被唤醒目标（需主板 BIOS 与有线网卡开启 WOL）——登录后调用 `set_support_wol` 开启远程开机开关，并探测默认网关上的 UU 合作路由器插件（`http://<网关>:16363/router`），连同本机局域网信息及路由器信息一并上报网易云端，以便局域网辅助设备或合作路由器（如小米 AX3600）唤醒本机；与仅代发唤醒包的 `UU_WOL_HELPER=1` 独立，可单独或同时开启 |
| `UU_USE_PROXY=1` | REST API 与 host/viewer WebSocket 信令共用环境 HTTP/HTTPS 代理策略；默认忽略代理、直连 |


`UU_USE_PROXY=1` 仅使用当前进程已有的代理配置；`HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`（及小写形式）和 `NO_PROXY` 按 reqwest 的标准规则选择，大写优先。信令拒绝选定变量中的无效/不支持的代理 URL（仅 HTTP/HTTPS；不支持 SOCKS）、带路径/查询/片段的代理 URL，以及会忽略代理的 CGI 环境；此校验比 reqwest 默默忽略坏值更严格。未配置匹配代理或命中 `NO_PROXY` 时仍正常直连，选中代理后连接失败不会改为直连。信令保留 TLS 证书校验，不跟随重定向，也不转发认证头到重定向目标。

开启后主机还会经 TCP/TLS 连接云端 TURN 中继（使用 `HTTPS_PROXY`/`ALL_PROXY` 里的无认证 `http://` 代理做 CONNECT，没有代理则直连），适用于 UDP 到不了 TURN 服务器、只有 TCP/代理能出网的主机；TURN 证书按 CA 链校验，云端下发的 TURN 地址是 IP 时容忍名称不匹配（媒体本身由 DTLS-SRTP 端到端加密）。默认（不开代理）只用 UDP 中继，行为不变。**这不创建任何新的网络出口**：登录、信令和媒体仍需各自有允许使用的网络路径。连接器只返回固定错误类别/HTTP 状态；不要为诊断开启会记录 URL/认证信息的依赖库 TRACE 日志。

「远程结束后自动锁屏」「静音运行」等设置保存在 `~/.config/uuremote/host_settings.json`。同一文件里的 `local_unlock`（Windows 控制端兜底解锁，见「锁屏与自动解锁」）用 `uuremote-server set-unlock on|off` 写入（非法参数退出码 2），默认关闭；每次桌面连接时读盘，下一条连接即生效，无需重启。同一文件里的 `video_encoder`（`auto`/`cpu`/`vaapi`/`nvenc`）和 `video_codec`（`auto`/`h264`/`h265`）用 `uuremote-server set-encoder`、`uuremote-server set-codec` 写入（非法参数退出码 2）。非 `auto` 的值优先于 `UU_VIDEO_ENCODER` / `UU_VIDEO_CODEC`；`auto` 或留空则落到环境变量，再落到 auto（有 NVIDIA 时 NVENC 优先，失败再 CPU；没有 NVIDIA 时就是 CPU，不探测；codec 仍是硬件优先 H.265、CPU 用 H.264）。探测在启动时后台进行，不挡住第一路出图。成功结果缓存到进程退出，但 NVIDIA 是否存在（`/proc/driver/nvidia/version` 或 `/dev/nvidia0`）与报告不一致时，下一次桌面连接会在后台再探测一次（`warm_auto_probe`），这一路仍用缓存的编码器，直到新结果写入。NVENC 失败只缓存 10 分钟，到期后的桌面连接同样在后台再探测一次，这一路仍用当前结果。`set-encoder` 和 `set-codec` 写完后若 `host.pid` 指向正在运行的本程序，都会发 `SIGUSR2`：编码器变化时进行中的桌面流立刻换编码器（不断开，沿用本会话已协商的 codec；新编码器起不来时按进程内 → FFmpeg 进程 → CPU 回退）。手改文件后可 `kill -USR2 $(cat ~/.config/uuremote/host.pid)`。`SIGUSR2` 不重新探测。codec 偏好仍在下次建立桌面连接时生效（运行中的 host 只记日志，不重开编码）。显式 `vaapi` 请求真彩时仍用 VAAPI、编码 4:2:0，并在 CaptureSettingSync 的 field 3 回报 4:2:0。所选编码器在本机不可用时，建流回退 CPU 并记 warning。VAAPI 进入 auto 要等 #33。

上表的环境变量也可以统一写进 `~/.config/uuremote/env.conf`（与 `config.json` 同目录）：每行一条 `KEY=VALUE`，行首 `#` 为整行注释（值里可以含 `#`），只接受 `UU_` 开头的大写设置名（`UU_CONFIG` 除外——它会把配置文件指向别处，只认真实环境）；真实环境里已存在的变量优先（unit 里的 `Environment=` 仍是覆盖层），文件只在启动时读取，改完重启服务生效。账号凭据（`UU_TOKEN` / `UU_CSRF` / `UU_USER_ID` / `UU_SIGN_KEY` / `UU_SYSTEM_ID`）不允许写在这里，凭据仍归 `config.json` 或真实环境，非法行会记日志（只记行号和设置名，不记值）。适合把重装 systemd unit 后会丢的调优项（如 `UU_FT_BLOCK`、`UU_DESKTOP_BACKEND`）固定下来。

自定义码率按客户端选择的 Mbps 生效，例如 1 Mbps 对应 1000 kbit/s 的编码上限。

CPU H.264 的外部 FFmpeg 和进程内 libx264 使用相同的平均码率（ABR）策略：目标为有效编码上限的 3/4，VBV 缓冲为该上限的 500–8000 kbit 范围值。「自动」和无限制自定义档以 8 Mbit/s 为上限，其他档按客户端选择；拥塞治理器可进一步降低该上限，并通过重启编码器应用。

本地编码诊断 `desktop-video-probe [output.h264]` 可设置 `UU_PROBE_FPS`、`UU_PROBE_FRAMES`（默认 5）和 `UU_PROBE_QUALITY`（1–5）；设置 `UU_PROBE_INPUT=clip.y4m`（也支持 `.mp4`、`frames/%05d.png`）可绕过桌面采集，以相同的生产 FFmpeg 编码参数测量固定输入并打印分辨率和编码统计，`UU_PROBE_LOOP=1` 循环到指定帧数，输入无法打开或帧数不足时以非零状态退出（固定输入始终使用外部 FFmpeg 管线）。

## 让 AI 帮你安装或开发

如果你用 Claude Code、Codex、Cursor 等 AI 编程工具，让它先阅读 [AGENTS.md](AGENTS.md)。
这份文档写给大模型看，里面有编译安装步骤、代码地图、协议要点和开发规范，读完就能接手编译安装或继续开发。

### 主机会话命令

将以下 `hooks` 段合并到 `~/.config/uuremote/host_settings.json`（权限 0600）。
例如，在 Omarchy 上用 `notify-send` 提示远控开始和结束：

```json
{
  "hooks": {
    "session_begin": ["notify-send 'UU 远程' '远程桌面已连接'"],
    "session_end": ["notify-send 'UU 远程' '远程桌面已断开'"],
    "lock": []
  }
}
```

- 第一条桌面会话连接时执行 `session_begin`，最后一条结束时在后台执行 `session_end`。文件传输、终端和端口映射只在转为桌面控制后参与计数。首帧等待上一次清理完成，再给本次开始命令最多 5 秒。
- `lock` 非空时替代远程「锁屏」和结束后自动锁屏的 `loginctl lock-session`。自动锁屏先于结束命令执行。
- 命令以运行主机的本机用户身份，按顺序交给 `sh -c`。每条命令最多 3 秒，整个结束或锁屏列表各自最多 10 秒。命令失败或超时只记录索引、退出状态和耗时，标准输出和标准错误均丢弃。时间预算内继续执行后续命令。
- `UU_SESSION_TYPE` 为 `account`、`assist` 或 `unknown`。若已登录主机最近处理过协助请求，但信令里的标识不能与该请求对应，则为 `unknown`。开始、结束及自动锁屏使用这段桌面活动中第一个会话的类型。远程手动锁屏使用发起请求的会话类型。
- 下一段桌面活动开始时载入开始、结束和自动锁屏命令，手动锁屏在执行时读盘。命令创建的虚拟输出能否被选中取决于捕获后端。

## 工作原理

```mermaid
flowchart LR
    App["官方客户端<br/>Mac / Windows / 手机"] <-- "WebRTC：视频 · 音频 · 数据通道" --> Host["uuremote-server<br/>(Linux)"]
    App <-- 信令 --> Cloud["UU 远程云服务"]
    Host <-- "Socket.IO 信令 · 设备登录" --> Cloud
    Host --> X11["X11 / Wayland<br/>采集与输入"]
    Host --> FF["FFmpeg<br/>H.264 / Opus"]
    Host --> Sys["PAM · logind · PipeWire"]
```

- 主机以「Windows PC」类型注册到 UU 远程，官方客户端因此能直接识别它。
- 画面经 FFmpeg 编码成 H.264，声音编码成 Opus，都通过 WebRTC 发送；键鼠、剪贴板、文件和终端走 WebRTC 数据通道。
- 协议细节通过观察官方客户端的通信，以及分析其公开发布的程序得到，仅用于实现互通。
  本仓库**不包含**任何网易的程序、图标或素材。

## 安全与隐私

- 已登录的图形主机默认会将当前壁纸图片上传到 UU 的文件服务，供设备卡片显示背景；可用 `UU_WALLPAPER_UPLOAD=0` 关闭上传。
- 日志不记录键盘输入、终端内容、剪贴板内容、文件内容、密码和令牌。
- 自动解锁的密码保存在**控制端**（官方客户端）里，被控端只拿来做一次 PAM 校验，不落盘、不写日志。
- 主机侧兜底解锁（`uuremote-server set-unlock on`）不做密码校验，直接 `loginctl unlock-session`：信任模型是「已登录同一 UU 账号的设备」，与登录后终端工具可执行任意命令的权限同级。默认关闭，开启即代表你接受同账号设备可无密码解锁屏幕；被锁在门外的正规解法仍是用安卓 / Mac / iPhone 的「自动解锁被控端」输密码。兜底只服务从不发解锁请求的 Windows 控制端：一次连接只要发过解锁请求（哪怕密码被拒），这条连接内就不再兜底，不会拿它绕过密码校验。
- 能连上这台机器的，只有登录了同一个 UU 账号的设备。请保管好你的 UU 账号。

## 许可证

本项目以 [GPL-3.0](LICENSE) 许可证发布：可以自由使用、修改和再发布，但再发布（包括修改后的版本）必须同样以 GPL-3.0 开源。

## 免责声明

- 「网易」「UU 远程」等名称和商标归网易公司所有。本项目与网易公司没有任何关联，未获其授权或认可。
- 本项目基于互操作目的开发，请在遵守 UU 远程用户协议和当地法律的前提下使用，风险自负。
- 网易或权利人如有异议，请通过推特 [@ai_fengshou](https://x.com/ai_fengshou) 联系，我会配合处理或下架。

## 致谢

- 网易 UU 远程团队：做了一个好用的远程工具。
- [webrtc-rs](https://github.com/webrtc-rs/webrtc)、FFmpeg、GTK 等开源项目。
- 本项目的大部分代码在 Claude 和 Codex 的协助下完成。

### H.265 / HEVC

控制端和主机都支持 H.265、且主机使用硬件编码器（NVENC / 显式 VAAPI）时，主机自动使用 H.265（与官方主机一致，由主机按双方能力选择；官方 Mac 客户端在 SDP
中优先列出 H.265）。**只有 CPU 编码时默认用 H.264**：libx265 比 libx264 慢约 10 倍（4 核 ARM 上 1080p 实测约 15 帧对 155 帧，#59），
可用 `UU_VIDEO_CODEC=h265` 强制 H.265。实际帧率由控制端的「画质/帧率」菜单决定；`UU_DISPLAY_FPS` 只改上报的显示器刷新率。首次桌面连接会用合成帧探测实际编码能力，并通过 CodecNegotiation 告知客户端。支持 `hevc_nvenc`、
`libx265`、显式 `UU_VIDEO_ENCODER=vaapi` 的 `hevc_vaapi`；硬件失败先回落软件 HEVC，再回落 H.264。
`UU_VIDEO_CODEC=h264` 强制使用 H.264。8-bit；真彩 4:4:4 使用 hevc_nvenc `rext` / libx265 `main444-8`。
已用官方 Mac 客户端在 RTX 3090（hevc_nvenc，含 4:4:4）实机验收；`hevc_vaapi` 配官方 Android 客户端也已实机验收
（Intel Alder Lake-P / iHD，2560×1440 全程硬件编码，客户端 58 fps 解码、约 10 ms 延迟）；`libx265` 仍未经控制端验收。

HEVC 的访问单元按 RFC 7798 的图片边界切分，不依赖 AUD：`hevc_vaapi` 带 `-aud 1` 时只在 IRAP 处写 AUD，并把其余
画面从码流里丢掉，读取端按 AUD 切分就会把整个 GOP 当成一帧，再被 IRAP 门控全部拒绝——对外表现为连接停在
「正在传输画面」，而主机侧只有约 12 kbit/s。`UU_VIDEO_CODEC=h265` 可显式选中 H.265，便于对照排查。

### VAAPI 硬件编码

Hyprland 原生采集可选启用 **DMA-BUF → 进程内 VAAPI**，并根据画面变化调整编码帧率；静止时低频保活。需构建 `wayland,inproc-av`，设置 `UU_WAYLAND_DMABUF=1 UU_WAYLAND_VAAPI_INPROC=1` 并选择 `vaapi`。它复用现有 VAAPI 引擎，支持范围、回退和验证方式见 [原生 Wayland VAAPI](docs/wayland-vaapi.md)。


`UU_VIDEO_ENCODER=vaapi` 或 `set-encoder vaapi` 显式选择 Intel/AMD H.264 VAAPI。
`UU_VAAPI_DEVICE` 默认 `/dev/dri/renderD128`，运行用户需要 render 节点权限。
`auto` 有 NVIDIA 驱动时是 NVENC → CPU，没有 NVIDIA 时是 CPU。VAAPI 只通过显式选择启用，进入 auto 要等 #33。
设备或驱动初始化失败会明确警告并回退 libx264。外部 FFmpeg 先转 NV12 再上传硬件帧。
VBR 使用控制端码率预设及 CQ 对应的最小 QP，无 B 帧、async depth=1，并保留现有 GOP/VFR 规则。
Intel 核显（UHD 770，iHD 驱动）已实机验收：默认的外部 FFmpeg 管线用官方 Mac 控制端测试了各档画质、帧率、缩放和重连，全程硬件编码、无回退，CPU 占用比 libx264 低约 40%（该数字为 FFmpeg 进程管线时代的测量）。AMD 核显已在**进程内原生引擎**上实机验收（`--features inproc-av`）：官方 Mac 客户端的端到端会话在 HawkPoint（Mesa 26.2.3）与 Cezanne（Mesa 26.2.5）上通过验收（HEVC，含画质档、帧率、缩放）；Cezanne 上另以探测验证了 H.264 与两条采集路径——XShm 上传（码流可解码、画面正确）与 DRI3 DMA-BUF 零拷贝导入。同机实测（1920×1200@60，Cezanne iGPU + RTX 3050 Ti 双显卡）：进程内 VAAPI 每帧编码 CPU 约为 libx264（FFmpeg 管线 superfast）的 **1/12**、进程内 NVENC 的 **1/5**；外部 FFmpeg 进程管线（预编译包使用）在 AMD 上未单独验证。

高分辨率下 VAAPI 的默认 VBV 缓冲（100–500 kbit）会把关键帧压得过狠：2560×1440 H.264 VAAPI、30M
上限、静止画面上实测首个 IDR 只有 59,910 字节，画面每隔一个 GOP 糊一下再慢慢恢复。设
`UU_VAAPI_BUFFER_MS=250`（按 `码率上限 × 毫秒 / 1000` 放大 VBV）后首个 IDR 为 142,397 字节，
最低帧 Y-SSIM 从 0.9492 升到 0.9933，平均码率没有上升。默认不启用，未设置或超出 10–1000 ms
仍用原缓冲；代价是关键帧变大，弱网下可能出现瞬时排队，建议从 250 ms 试起。

### 静音运行与虚拟声卡

控制端开启「静音运行」后，程序创建虚拟输出 `uu-remote-sink`，保存原默认输出，
迁移其播放流并采集 `uu-remote-sink.monitor`。新播放也走虚拟输出；其他输出上的流不迁移。
最后一个桌面连接结束后恢复原默认输出并卸载模块；`mute_permanent` 仍保留原物理静音策略。
恢复记录保存在配置旁，权限 0600；进程锁避免重复实例抢占，异常退出后下次启动会恢复遗留路由。
有 `pactl` 时用它（PulseAudio / PipeWire-pulse）；没有 `pactl` 的纯 PipeWire 系统（如默认的 Ubuntu 桌面）
自动改用 `pw-cli`/`wpctl` 创建同名虚拟输出，正在播放的声音由 WirePlumber 自动迁移。已在 Ubuntu 24.04 实机上用官方 Mac 控制端验收。
路由失败时保留原静音/monitor 方案。开关变化仅重启当前音频编码器，未开启时采集方式保持不变。
本地诊断命令 `virtual-audio-probe` 会临时切换输出五秒并恢复。

### 虚拟桌面的用户总线

默认 `UU_VIRTUAL_BUS=user`：监督脚本将 DISPLAY/XAUTHORITY 导入 linger 用户总线，等待经过认证的
X11 就绪后通知 systemd；退出时清理 Xvfb。示例主机 drop-in 使用 `%t/uu-virtual-99.Xauthority`。
请使用没有真实图形会话的专用账号；参见[设置与官方 Mac 验收清单](contrib/virtual-desktop/ACCEPTANCE.md)。

### Arch Linux / Omarchy

```sh
sudo pacman -S --needed base-devel rust pkgconf clang ffmpeg libx11 libxext libxtst libxfixes gtk3 \
  wayland libxkbcommon wl-clipboard libpipewire glib2 libpulse
cargo test --locked --features wayland
cargo build --release --features wayland
```

Omarchy 使用 Hyprland：在其用户会话中运行，设置 `UU_DESKTOP_BACKEND=wayland`，保留
`WAYLAND_DISPLAY` 和 `XDG_RUNTIME_DIR`。其他合成器可能需要 `--features wayland,portal`。
uinput 需加载内核模块（开机自动加载：`echo uinput | sudo tee /etc/modules-load.d/uinput.conf`）并应用上文 uaccess 规则；无人登录账号需要专用组的受限授权，
例如 `/etc/tmpfiles.d/uinput.conf` 写入 `z /dev/uinput 0660 root uinput`，再 `sudo usermod -aG uinput <用户>`（只加专用账号）。
该权限能向整个 seat（包括锁屏/登录界面）注入输入。设置 `UU_INPUT_BACKEND=uinput` 后，
仍须确认启动日志实际选择了 uinput。

Hyprland / uwsm 等会话中，`default.target` 可能早于合成器导出 `WAYLAND_DISPLAY`。systemd 单元可改为随图形会话启动
（社区在 Omarchy 上验证过开机自启）：

```ini
[Unit]
After=graphical-session.target
PartOf=graphical-session.target
ConditionEnvironment=WAYLAND_DISPLAY

[Service]
Environment=UU_DESKTOP_BACKEND=wayland
# 其余同上文 X11 示例，去掉 DISPLAY

[Install]
WantedBy=graphical-session.target
```

单元名请保持 `uuremote-native.service`，不要写成模板单元 `uuremote-native@.service`：桌面图标和 `uuremote-server show`
固定启动这个名字（`UU_SERVICE_UNIT` 可覆盖），systemd 不会把它解析到模板实例。niri 的 `niri --session` 同样会在就绪前导入
`WAYLAND_DISPLAY`，上面的写法也适用（#55）。

VAAPI 可选包：Intel 新显卡用 `intel-media-driver`，AMD 用 `libva-mesa-driver`，`libva-utils` 提供
`vainfo`。KMS 依赖 `libdrm`。虚拟 Xfce 依赖 `xorg-server-xvfb xorg-xauth xorg-xdpyinfo
xfce4-session xfce4-panel xfdesktop xfwm4 gnome-terminal`。
若编译包含 `viewer-ffmpeg`，滚动 Arch 的 FFmpeg 可能超出其支持的 6.x；请使用独立的 FFmpeg 6 前缀，不要降级系统 FFmpeg（服务端的 `--features inproc-av` 原生 NVENC 不依赖 FFmpeg）。

### 实验性 KMS 截屏

编译 `--features kms` 后显式设置 `UU_DESKTOP_BACKEND=kms`；`UU_KMS_DEVICE` 默认
`/dev/dri/card0`。需要 libdrm、card 节点访问权及主动授予的 `cap_sys_admin+ep`。
程序不会自动启用或授权；此 capability 权限很大，此 capability 权限很大：它作用于整个联网的服务进程，也能看到登录界面/锁屏等原本受授权保护的画面；只在可丢弃的机器上、对审查过的二进制使用，用 `getcap` 检查，`sudo setcap -r <路径>` 撤销。目前在虚拟机里登录界面截图全黑，不支持锁屏/登录界面。
当前仅为线性帧缓冲原型：VM 的 GDM 截图仍是黑屏，**没有通过登录界面视觉验收**，不承诺锁屏可用。
键鼠需 uinput；没有桌面会话时不提供剪贴板。
无头模式下桌面连接没有找到官方的「无桌面」错误码，因此保持原有 offer 行为。

## 实验性原生控制端（uuremote-viewer）

[SDL 控制端视频调度说明](docs/viewer-video-scheduling.md)。

控制端按官方客户端的 30 毫秒周期发送输入心跳，避免 Mac 被控端在长按或拖动时
因 200 毫秒输入保活超时而释放按键；详见[输入心跳说明](docs/viewer-input-heartbeat.md)。

控制端为 UDP 媒体套接字申请 4 MiB 接收缓冲（受系统上限限制），减少大关键帧突发时的内核丢包；视频丢包等待窗口也与 WebRTC 补包周期配合，避免 Mac 首个关键帧的 SPS/PPS 在补包前被清空。补包释放的多帧缓存同时限制帧数和字节数。正常按序视频立即处理，真实丢包时最多等待约 250 毫秒再跳过。`UU_VIEWER_DIAGNOSTICS=1` 可在直接运行 `connect` 时记录各阶段的视频类型计数和丢帧原因，不记录画面内容，详见上面的调度说明。
同账号连接 Mac 时，如果 FFmpeg 明确报告缺少初始化参数，控制握手和视频收包已正常但 8 秒仍未产生画面，会自动重建连接，最多重试 3 次。已显示过画面的会话、普通首帧等待和远程协助不触发此恢复。
另一种情形是 CONTROL 通道自始至终没有打开：此时主机没有完成 echo 握手，也就没有为本次会话建立视频轨道，画面不会出现。上面的恢复依赖「解码器报告缺少初始化参数」，在通道未打开时不会触发，因此单独跟踪这种会话：通道持续关闭超过 `UU_VIEWER_CONTROL_WAIT_MS`（默认 30 秒）即重建连接，最多同样重试 3 次。官方 Mac 主机打开 CONTROL 通道有时需要 10～20 秒，默认值留有余量。

`uuremote-viewer` 是 Linux 上的**控制端**：用你的 UU 账号连接并控制其他设备（官方 Windows / Mac 被控端，或本项目的 Linux 主机），
也可以凭对方的设备 ID 和验证码发起远程协助。它是实验性功能，与主机 `uuremote-server` 相互独立，默认主机构建和行为不变。
连接官方 Linux 被控端的桌面时，控制端使用与 Windows 被控端相同的键码格式。

**获取**：Release 包从本版本起附带 `uuremote-viewer`（x86_64）。运行时需要 GTK3、SDL2（Ubuntu/Debian：`libsdl2-2.0-0`）和
`ffmpeg` 命令；SDL 桌面窗口直接同步文本剪贴板（Wayland/X11），无需额外剪贴板工具；终端功能需要本机终端程序（可用 `TERMINAL` 指定）。
从源码构建：`sudo apt install libsdl2-dev`，然后 `cargo build --release --locked --features native-viewer,viewer-sdl --bin uuremote-viewer`。

组合键使用 SDL 按键事件携带的左右修饰键状态；窗口失焦时释放远端按键，重新聚焦后的下一次普通按键会恢复仍按住的 Shift/Ctrl/Alt/Win（Mac 为 Command）。此行为内置，无需适配库或开关。

控制端会同步远端以 PNG 发送的指针形状（如文本光标和窗口缩放箭头），并保留正确热点。离开远控画面或打开本地菜单时恢复本机箭头。

SDL 剪贴板复用桌面窗口，避免 GNOME Wayland 上临时窗口引起的 Dock 跳动（#37）。niri 改用支持 data-control 的
`wl-clipboard`，不需要桌面窗口保持焦点；其他 SDL 后端仅在桌面窗口获得焦点时同步。
保留 30 KiB 文本上限；跳过不含支持的文本格式的本地选择，空文本的识别取决于 SDL2 后端。不带 SDL 的构建保留命令后端。
SDL2 同步读取选择内容，慢速的剪贴板提供者可能暂时阻塞窗口，桥接超时无法中断该原生调用。
GNOME 与官方 Mac 被控端的双向剪贴板尚未验证通过；此修改不解决被控端兼容问题。

**使用**：
- `uuremote-viewer login`：扫码登录（复用同目录下 `uuremote-server` 的登录窗口；`--no-gui` 为终端二维码）。控制端与主机共用
  `~/.config/uuremote/config.json`（可用 `UU_CONFIG` 另指定），因此**不能用同一身份连接本机上的主机**；控制其他设备不受影响。
- `uuremote-viewer ui`：启动窗口，列出账号下的设备，可进入桌面、只看模式、文件传输、终端、端口映射、重启/关机、远程协助。
  「全部设备」和「远程协助」中的本机卡片可打开正在运行的主机窗口。被控服务停用时，点「前往设置」可在「安全」里主动启用。
  「设置 → 安全」也可打开主机窗口，在那里管理是否允许协助、验证方式和验证码。设置中的「键盘」页可配置键盘处理模式、可视化录入黑白名单快捷键并应用预设模板，同时列出 SDL 远控窗口的固定快捷键。
- 「设置 → 网络」默认直连，也可选择使用代理环境变量。此选项保存在配置文件旁的 `viewer-proxy`，应用于控制端的新连接和扫码登录。
  控制端的命令行与启动窗口都会在启动时读取同一目录的 `env.conf`。实际环境或 `env.conf` 中的 `UU_USE_PROXY` 优先，设置页此时只显示生效的选项。
- 命令行：`connect DEVICE false - echo legacy [--view-only]`（桌面）、`files DEVICE ls|get|put …`、`terminal DEVICE [SESSION]`、
  `terminal-ui DEVICE NAME`、`portmap DEVICE LOCAL_PORT HOST PORT [LOCAL_PORT HOST PORT ...]`（只监听 127.0.0.1；同一连接可转发多个本地端口，避免多个会话互踢）、`power DEVICE reboot|shutdown`、`unbind DEVICE`（从账号删除设备，启动窗口「更多工具」里也有）、
  `assist CONNECT_ID`（验证码从 stdin 读取一行，不能作为参数传入）。`uuremote-viewer --help` 查看全部参数。
- **安全输入 `type`**（向已打开的桌面会话注入键盘，适合锁屏 PIN / 密码；文本永不进 argv）：
  ```sh
  # 推荐：先 ui/connect 打开桌面，再 type（复用会话，不顶掉当前画面）
  UU_INPUT_ENV=UU_SECRET UU_SECRET='……' \
    uuremote-viewer type DEVICE [--delay-ms 40] [--omit-last 1] [--snapshot /path/out.png]
  # 或：printf '%s' '……' | uuremote-viewer type DEVICE
  # 只检查、不连网：uuremote-viewer type DEVICE --dry-run
  # 没有正在运行的桌面会话时必须显式：--new-session（会新开连接，并顶掉已打开的桌面窗口，见上游 #30）
  ```
  特殊键用花括号：`{Enter}` `{Tab}` `{Esc}` `{Backspace}` `{Ctrl+Alt+Del}` 等；`{{` 表示字面 `{`。
  **布局**：字符按 **US QWERTY** 物理键位映射（非美式布局的符号/字母可能对不上）。
  **Windows 数字 PIN**：输满位数后系统常会自动提交，一般不必再发 `{Enter}`；若只想填入、不登录，用 `--omit-last N` 省略最后 N 个字符。
  日志与 `--dry-run` 输出只含长度/事件数，不含明文。复用会话时，发送约 1 秒后会保存一帧 PNG（默认写在 `$XDG_RUNTIME_DIR/uu-viewer-type/`，权限 0600），路径打在日志并打印 `snapshot=…`。
- 桌面窗口中按 Ctrl+Alt+F 打开文件窗口（复用同一连接）。Ctrl+Alt+M 打开控制中心，Ctrl+Alt+G 切换网络状态，Ctrl+Alt+K 在「本地优先 / 远端优先」之间切换键盘处理模式（控制中心 → 外设 → 键盘里也可设置）。可在启动窗口「设置 → 键盘」、远控窗口「控制中心 → 外设 → 配置快捷键黑/白名单…」（或命令行 `uuremote-viewer shortcuts-ui`）中可视化按键录入、手动增删或应用预设模板（如 **Omarchy 远控 Mac 推荐** 黑名单与 **常用远端切窗 / Mac 常用 Cmd** 白名单），保存后对已打开的远控窗口即时生效（配置保存在 `viewer.json`）：
  - **远端优先**（`"grab_keys": true`）：默认抓取键盘并通过 `zwp_keyboard_shortcuts_inhibit_manager_v1` 抑制合成器全局快捷键，把系统快捷键发送到被控端（例如本机 Super+Tab → Mac 的 Cmd+Tab）；黑名单 `"local_shortcuts": ["Super+F", "Super+L"]` 里的快捷键留在本机执行，不发送到被控端。
  - **本地优先**（`"grab_keys": false`）：默认把官方 Linux 固定系统快捷键（Meta/Super 组合、Alt+Tab、Alt+Shift+Tab、Alt+Esc、Alt+F4、Ctrl+Esc、Ctrl+Shift+Esc、PrintScreen）以及 Hyprland 下从 `hyprctl binds` 读取的本地绑定留在本机；白名单 `"remote_shortcuts": ["Super+Tab"]` 里的快捷键改为捕获并发送到被控端。白名单为空时不抓取键盘。
  - 快捷键写法为 `修饰键+按键`，修饰键支持 `Ctrl`/`Alt`/`Shift`/`Super`（`Meta`/`Cmd`/`Win` 同义），按键支持字母、数字、`F1`–`F24`、`Tab`/`Return`/`Escape`/`Space`/方向键等。`Ctrl+Alt+F/M/G/K` 等查看器自身快捷键始终本地处理，不参与列表。命中本地快捷键时通过 Wayland 虚拟键盘（`zwp_virtual_keyboard_v1`）回放，需要合成器支持（Hyprland 已验证）。列表分别只作用于对应模式。
  Wayland 会话中 viewer 默认让 SDL 使用原生 Wayland 驱动（显式设置 `SDL_VIDEODRIVER` 时除外；原生 Wayland 初始化失败时自动回退到自动选择的驱动，如 X11/XWayland）；手动选择 X11 驱动时窗口运行在 XWayland，键盘抓取无法阻止合成器的全局快捷键。`UU_VIEWER_AUDIO=0` 关闭声音，`UU_VIEWER_CLIPBOARD=0` 关闭剪贴板，
  `UU_VIEWER_VIEW_ONLY=1` 只看不控，`UU_VIEWER_FFMPEG` 指定 ffmpeg 路径。
- **走中继还是直连**（`UU_VIEWER_FORCE_RELAY`）：默认跟随云端下发的 `force_relay`。设为 `1` 时改为只走云端的
  TURN 中继，不再让直连候选参与竞争——双方都在 NAT 后时，直连路径可能远慢于中继。实测连官方 macOS 主机，
  直连的往返是 350～1570 ms，走中继只有 18～24 ms。云端没有提供 TURN 服务器时该请求无效，
  会保留云端的 ICE 策略并记一行警告。
- 桌面同时提供 H.264 / H.265，由主机协商选择；`UU_VIEWER_CODEC=h264` 将 SDP 和解码能力限制为 H.264。
  默认请求 4:2:0；`UU_VIEWER_CHROMA=444` 在 CONTROL 打开后请求真彩（4:4:4）。主机可能回落到 4:2:0，
  以 CaptureSettingSync 回报为准。两种色度均由 FFmpeg 转为 RGB24 显示。
- **控制中心 → 更多 → 视频解码**提供「自动（优先硬件）」「硬件解码（VAAPI）」「软件解码（FFmpeg）」，切换立即重建解码器并请求关键帧；「编码格式（下次连接生效）」提供「自动」「H.264」「H.265」，选中的编码格式优先于 `UU_VIEWER_CODEC`（选「自动」时仍读取该变量）。网络状态面板会在帧率和编码后显示「硬解」或「软解」；FFmpeg 报 VAAPI 初始化失败并回退时显示「软解」并重建为软件解码。`UU_VAAPI_DEVICE` 可指定 VAAPI 渲染节点（默认 `/dev/dri/renderD128`）。
- 按被控端原始分辨率解码，窗口缩放使用线性过滤；分辨率变化时按每帧实际尺寸读取，保留解码器的视频参数和参考帧，避免停在首帧。`UU_VIEWER_SIZE=WxH` 可改为固定的留黑边画布。
- 如果远控时触摸板自然滚动与本机方向相反，在远控窗口启用 **控制中心 → 外设 → 跟随本机自然滚动**。
  普通鼠标滚轮方向保持不变；触摸板的纵向、横向及精细自然滚动立即生效。选择记在 `~/.config/uuremote/viewer.json` 的 `follow_natural_scroll` 中（默认 `false`），下次连接自动沿用。
- 当被控端通过 `ScreenSources` 公布多个屏幕时，**控制中心 → 显示屏** 顶部会显示「屏幕」列表（列出被控端报告的屏幕名称，并标出当前屏幕），点选即可切换；切换时保留当前的「跟随被控端 / 跟随当前窗口」设置。单屏时不显示该列表。
- 分辨率在 **控制中心 → 显示屏 → 分辨率** 中选择「跟随被控端」或「跟随当前窗口」。选择「跟随当前窗口」后，全屏、最大化或改大小时会在窗口停止变化约 150 毫秒后自动发送新请求（相同请求去重）；手动再次点选「跟随当前窗口」会立即重发（便于被控端拒绝后重试）。官方 Mac 被控端只接受其公布的屏幕模式：viewer 会解析被控端的 `ScreenSources`，从当前屏幕支持的档位中选择最接近窗口的一档，并带上屏幕 ID、逻辑尺寸和像素尺寸；同时会把画质切换并保存为「原画 20M」（`viewer.json` 的 `quality`，会影响之后的连接），因为自动/高清档会把 Mac 码流分辨率压回 1080p/1440p。非 Mac 被控端（含本项目 Linux 主机）仍直接请求当前窗口尺寸（有屏幕信息时附带当前屏幕 ID，避免调整窗口时切回默认屏幕）；缺少屏幕信息时回退到该行为。

SDL 远程画面窗口关闭本地输入法的文本组合，按物理键转发；输入中文时请使用被控端的输入法及其中英切换键（例如 Shift）。

控制中心按实际字体字号绘制，菜单正文默认 16 像素；中文字体也保持可读大小。需要进一步放大时，可用 `UU_VIEWER_UI_SCALE=1.5 uuremote-viewer ui`，同时放大菜单、控制按钮和点击区域。

Mac 目标使用 macOS 原生键码，Windows / Linux 目标保留 Windows VK。连接 Mac 主机时，长按普通键会跟随本机按键重复重发 `kbd_press`（因为 macOS 合成按键事件不做硬件自动连发；Windows / Linux 主机仍由远端自身处理连发，不会双份连发）。键盘默认按物理键位置转发，不自动把 Ctrl 改成 Command，PC 键盘的 Super / Win 键对应 Command；如需在控制 Mac 时使用 Linux/Windows 习惯的复制粘贴，可在 **控制中心 → 外设 → Mac 主机编辑快捷键（Ctrl → Cmd）**（`viewer.json` 的 `mac_shortcuts`，或 `UU_VIEWER_MAC_SHORTCUTS=1`）开启可选映射，仅把 `Ctrl(+Shift)+A/C/F/V/X/Z` 改写为 `Cmd`，其余 `Ctrl` 组合（如终端中断以外的控制键、`Ctrl+Alt+*`）保持原始 Control。仅接受已验证的目标平台值 1（Windows / 本项目 Linux 主机）和 4（Mac），
未知值会报错，不猜测键码。账号连接缺少平台字段时查询目标设备；远程协助必须由连接响应提供平台。只看模式不需要此识别。
媒体键和部分 JIS 专用键尚未映射；远程协助的 Mac 平台识别及 ISO / JIS 键盘尚未实机验收。

**已实测**（作者环境，非全面验收）：
| 功能 | 官方 Windows 被控端 | 官方 Mac 被控端 | 本项目 Linux 主机 |
|---|---|---|---|
| 桌面画面（H.264） | ✅ | ✅ | ✅ |
| H.265、4:4:4 真彩 | — | — | ✅（虚拟机，libx265） |
| 键盘、鼠标 | ✅ | — | ✅ |
| 文件列表 / 下载 / 上传 | ✅ | — | ✅ |
| 端口映射、终端 | ✅（终端为 PowerShell） | — | ✅ |
| 剪贴板（文本） | 仅被控端 → 控制端；控制端 → Windows 未生效 | — | ✅ 双向（虚拟机） |
| 声音 | 未确认（被控端未播放声音时没有音频包） | — | ✅（虚拟机） |
| 远程协助（ID + 验证码） | — | — | ✅（虚拟机，访客主机） |
| 终端会话列表（新建、双击接回、结束） | — | — | ✅（虚拟机） |
| 重启、关机 | — | — | ✅（虚拟机） |
| Wayland 下的桌面窗口与剪贴板 | — | — | ✅ Hyprland、KDE；GNOME 窗口正常，剪贴板已于 v0.2.3 改为 SDL 直连（#37，最终版本未重新实机验收） |

「—」表示尚未测试。重启/关机只应在可以重启的机器上使用。**未实测**：官方被控端的 H.265 / 4:4:4、多显示器。日志只记录字段号、大小和状态，不记录键盘、剪贴板、文件内容、验证码或凭据。

### 原生手柄与震动（实验性）

SDL 控制端可通过现有桌面 CONTROL 通道向 Windows / 本项目 Linux 被控端转发一个映射手柄，并接收普通双路震动。
默认关闭：`UU_VIEWER_NATIVE_GAMEPAD=1` 启用手柄，`UU_VIEWER_NATIVE_RUMBLE=0` 可独立关闭震动。
不支持 Guide 键、多手柄和自适应扳机；休眠、强制退出及断网恢复尚未全面验证。
一名报告用户在一组 Windows + Steam Deck 上测试了输入、手机热点、重连与震动。
详见[协议证据、设计与限制](docs/deckpad-native-gamepad.md)。
