# GDM X11 login screen / GDM X11 登录界面

在 Ubuntu 24.04 的 GDM/Xorg 登录界面，使用已绑定账号的 UU 客户端选「远程桌面」，在 GDM 输入 Linux 密码。登录后保持 UU 连接，桌面初始化期间可能短暂黑屏，画面随后自动切换。开机网络必须在用户登录前可用。该功能需要单独安装，不包含在 0.2.76 软件包中。

The Rust helper runs on both sides of the GDM/user boundary. GDM starts the publisher with its own X11 authorization. It checks logind for an active, local GDM X11 greeter on seat0. The publisher exports that display over a TigerVNC Unix socket. The socket directory permits only GDM and the designated private user group. Members of this group can view and operate the greeter locally. Use a group exclusive to the intended account.

One UU host runs on a persistent private Xvfb display under the selected user's lingering systemd manager. A local viewer follows logind seat0. When the user logs in, the graphical-session service publishes that user's Xorg desktop on a private Unix socket. The viewer switches sources while the network host, encoder and input display stay alive. During the switch the viewer can briefly show a blank screen. Other users' desktop sessions are ineligible.

The bridge uses a fixed capture resolution (the initial source size, or 1920×1080 after a ten-second startup wait). Desktop frames pass through an extra local capture hop capped at 60 fps. The login screen disables clipboard exchange. Features tied directly to the physical X server such as monitor switching, display resizing and hardware gamepads are limited in this mode.

## Install on Ubuntu 24.04

Use this directory as the current working directory. The instructions assume an existing paired UU installation under /usr/bin, a working desktop user unit, GDM configured for Xorg, and a primary group private to the intended account. Run the user commands as that account.

```sh
sudo apt-get install --no-install-recommends rustc xvfb xauth x11-utils tigervnc-scraping-server tigervnc-viewer
build_dir=$(mktemp -d)
rustc --edition=2021 -O main.rs -o "$build_dir/uuremote-gdm"
sudo install -Dm755 "$build_dir/uuremote-gdm" /usr/local/libexec/uuremote-gdm
printf 'd /run/uuremote-gdm 2750 gdm %s -\n' "$(id -gn)" | sudo tee /etc/tmpfiles.d/uuremote-gdm.conf >/dev/null
sudo systemd-tmpfiles --create /etc/tmpfiles.d/uuremote-gdm.conf
sudo install -Dm644 uuremote-gdm.desktop /usr/share/gdm/greeter/autostart/uuremote-gdm.desktop
install -Dm644 -t ~/.config/systemd/user uuremote-gdm-host.service
install -Dm644 desktop-source.conf ~/.config/systemd/user/uuremote-native.service.d/95-gdm-desktop-source.conf
# Migration from the previous adapter, if installed:
if systemctl --user is-enabled --quiet uuremote-gdm-watch.service; then systemctl --user disable --now uuremote-gdm-watch.service; fi
if systemctl --user is-enabled --quiet uuremote-prelogin.service; then systemctl --user disable --now uuremote-prelogin.service; fi
loginctl enable-linger "$(id -un)"
systemctl --user daemon-reload
systemctl --user enable uuremote-native.service
systemctl --user enable --now uuremote-gdm-host.service
```

The helper launches with the next greeter session. For a live acceptance check, connect from an official UU client before anyone logs in, enter the system password in GDM, and check that the same viewer window displays the user's desktop without another connection request. Logging out should return that window to GDM. A reboot also tests that the network and user manager are available at boot.

## TURN over TCP/TLS / ??????????

Ubuntu ????????????????????????????????????????????? TCP/TLS ?? TURN ??????? `uuremote-gdm-host.service` ??? `UU_USE_PROXY=1`?????????????????????????????????????

The persistent host unit already enables this option. For the packaged desktop host, install the same setting as a user service override. Restarting the host disconnects its viewers.

```sh
install -Dm644 90-turn-tcp.conf ~/.config/systemd/user/uuremote-native.service.d/90-turn-tcp.conf
systemctl --user daemon-reload
systemctl --user restart uuremote-native.service
```

In a Windows-to-Ubuntu test behind transparent gateways, the host returned to ready after restart and ICE reached Connected. The session later reported relay candidates at both ends. Enabling TCP/TLS adds a transport option. The selected ICE candidate labels alone do not identify the transport between the host and its TURN server. The host logged `via_http_proxy=false` because no explicit HTTP proxy was configured. If the service inherits proxy environment variables, this setting also enables their use for signaling.

To roll back the packaged host override, remove only `90-turn-tcp.conf` from the user unit's drop-in directory, then repeat the daemon reload and restart above.

## Windows ??????? / Reported host version

Windows ??????????????????????????? `controller_newer=true`???????????? UU ??? Windows ???????????????? Windows ??? 4.50.0.6652??????????????????????????

For the persistent GDM host run `systemctl --user edit uuremote-gdm-host.service`. For the packaged desktop host use `systemctl --user edit uuremote-native.service`. Match the version to the Windows controller's Product version and use its build number for the version code.

```ini
[Service]
Environment=UU_CLIENT_VERSION=4.50.0.6652
Environment=UU_VERSION_CODE=6652
```

Restart the edited service when it is convenient to disconnect, refresh the Windows device list and reconnect. Check the upgrade prompt in the viewer. These settings change the reported version and API headers. Feature support still depends on the installed Linux binary. To undo the override, remove these two environment assignments and restart the service.

## Local regression check

The test opens three disposable X11 displays, draws synthetic pixels, injects a test key and click, and runs the installed UU capture and video probes. A single UU H.264 probe spans the greeter, a source gap and the desktop. The test decodes all three states in order. It uses Ubuntu's python3-pil and x11-utils packages.

```sh
build_dir=$(mktemp -d)
rustc --edition=2021 --test main.rs -o "$build_dir/test"
"$build_dir/test"
UU_TEST_BINARY="$build_dir/test" UU_TEST_PRIVATE_X11=1 xvfb-run -a -s '-screen 0 800x600x24 -noreset' /usr/bin/python3 test-bridge.py
```

## Remove

Stopping the persistent host disconnects its viewers. To return to the packaged desktop host, disable the persistent service, remove the desktop-source drop-in and restart the original desktop service:

```sh
systemctl --user disable --now uuremote-gdm-host.service
rm ~/.config/systemd/user/uuremote-native.service.d/95-gdm-desktop-source.conf
systemctl --user daemon-reload
systemctl --user restart uuremote-native.service
```

For full removal also remove the GDM autostart entry, tmpfiles rule, local host unit and helper binary. If the headless pre-login service was previously enabled, re-enable it for the next boot.
