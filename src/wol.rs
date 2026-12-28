//! Experimental Wake-on-LAN support (`UU_WOL_HELPER=1` / `UU_WOL_TARGET=1`, both off by default).
//!
//! Protocol basis from the official Windows host (`GameViewerServer.exe`):
//! - `LoginManager::reportLanInfo` / `NrdDevice::reportLanInfo` (`UUBoxData`), `PushMessageHandler::wakeOnLan`,
//!   and `wake_on_lan.cpp` (`host::send_wol`): reports `{mac, inner_ip, ip, subnet_mask}` (and optional
//!   `uu_router: {type, sn, model}`) to `api-ipv4…/api/v1/device/wake_on_lan/info` (live response carries
//!   `data.support_wol`; older log strings mentioned `turn_on_wol`), and on a `wake_on_lan` cloud push with
//!   `target_device` `{mac, ip, subnet_mask}` broadcasts a magic packet to wake another PC on the same LAN.
//! - `NrdDevice::setSupportWol`: `POST /api/v1/device/set_support_wol` with `{"support_wol": true}` enables
//!   remote boot for this host (verified live: HTTP 200, `code=0`).
//! - `router_model.cpp` (`:16363/router`): queries `http://<gateway>:16363/router` for `type:` / `sn:` / `model:`
//!   lines from a cooperative UU router plugin (verified live on stock Xiaomi AX3600: `type:xiaomi-coop`,
//!   `model:R3600`; end-to-end woken over 5G by the official iOS client).
//!
//! - `UU_WOL_HELPER=1`: reports LAN identity and answers `wake_on_lan` cloud pushes for other PCs (does not
//!   probe the gateway router or report router serial numbers).
//! - `UU_WOL_TARGET=1`: additionally enables remote boot on this host (`set_support_wol`) and probes the default
//!   gateway's UU router plugin so cooperative routers can wake this host.
//! Addresses and router serial numbers are sent to NetEase only when enabled and are never logged.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::Duration;

const MAX_UU_ROUTER_BODY: usize = 4096;

pub fn enabled() -> bool { std::env::var("UU_WOL_HELPER").is_ok_and(|v| v == "1") }
pub fn target_enabled() -> bool { std::env::var("UU_WOL_TARGET").is_ok_and(|v| v == "1") }
pub fn should_report() -> bool { enabled() || target_enabled() }

#[derive(Debug, Clone, PartialEq, Eq)]
struct UuRouter {
    kind: String,
    sn: String,
    model: String,
}

/// `aa:bb:cc:dd:ee:ff` / `aa-bb-…` / `aabbcc…` → 6 bytes.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 || text.chars().any(|c| !(c.is_ascii_hexdigit() || matches!(c, ':' | '-' | '.'))) { return None; }
    let mut mac = [0u8; 6];
    for (i, byte) in mac.iter_mut().enumerate() { *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?; }
    (mac != [0; 6] && mac != [0xff; 6]).then_some(mac)
}

/// Six 0xFF bytes followed by the MAC sixteen times.
pub fn magic_packet(mac: [u8; 6]) -> Vec<u8> {
    let mut packet = vec![0xff; 6];
    for _ in 0..16 { packet.extend_from_slice(&mac); }
    packet
}

/// Directed broadcast of `ip`/`mask`, or None when either is missing or invalid.
pub fn subnet_broadcast(ip: &str, mask: &str) -> Option<Ipv4Addr> {
    let (ip, mask): (Ipv4Addr, Ipv4Addr) = (ip.parse().ok()?, mask.parse().ok()?);
    let mask = u32::from(mask);
    if mask == 0 || mask.leading_ones() + mask.trailing_zeros() != 32 { return None; }
    Some(Ipv4Addr::from(u32::from(ip) | !mask))
}

/// Handles a `wake_on_lan` push payload; returns how many datagrams were sent.
pub fn handle_push(data: &serde_json::Value) -> Result<usize, String> {
    let target = data.get("target_device").or_else(|| data.get("data").and_then(|d| d.get("target_device")))
        .ok_or("wake_on_lan push without target_device")?;
    let text = |key: &str| target.get(key).and_then(serde_json::Value::as_str).unwrap_or("");
    let mac = parse_mac(text("mac")).ok_or("wake_on_lan target has no valid mac")?;
    let packet = magic_packet(mac);
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("WOL socket: {}", e.kind()))?;
    socket.set_broadcast(true).map_err(|e| format!("WOL broadcast: {}", e.kind()))?;
    let mut targets = vec![Ipv4Addr::BROADCAST];
    if let Some(directed) = subnet_broadcast(text("ip"), text("subnet_mask")) { targets.insert(0, directed); }
    let mut sent = 0;
    for address in targets { for port in [9, 7] {
        if socket.send_to(&packet, SocketAddrV4::new(address, port)).is_ok() { sent += 1; }
    } }
    if sent == 0 { return Err("WOL packet could not be sent".into()); }
    Ok(sent)
}

/// Parse `/proc/net/route` default IPv4 route entry: `(iface, gateway)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_default_route(routes: &str) -> Option<(String, Option<Ipv4Addr>)> {
    let fields = routes.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|f| f.len() > 2 && f[1] == "00000000")?;
    let gateway = u32::from_str_radix(fields[2], 16).ok().filter(|&raw| raw != 0)
        .map(|raw| Ipv4Addr::from(raw.to_ne_bytes()));
    Some((fields[0].to_string(), gateway))
}

/// Parse key-value response from `http://<gateway>:16363/router` (`type:`, `sn:`, `model:`).
fn parse_uu_router(text: &str) -> Option<UuRouter> {
    let (mut kind, mut sn, mut model) = (String::new(), String::new(), String::new());
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else { continue; };
        let value = v.trim();
        match k.trim() {
            "type" => kind = value.to_owned(),
            "sn" => sn = value.to_owned(),
            "model" => model = value.to_owned(),
            _ => {}
        }
    }
    (!kind.is_empty() && !sn.is_empty() && !model.is_empty()).then_some(UuRouter { kind, sn, model })
}

#[cfg(target_os = "linux")]
fn default_gateway() -> Option<Ipv4Addr> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    parse_default_route(&routes)?.1
}
#[cfg(not(target_os = "linux"))]
fn default_gateway() -> Option<Ipv4Addr> { None }

/// Query a cooperative UU router endpoint with redirects disabled and a bounded response body.
async fn discover_uu_router_at(url: &str) -> Option<UuRouter> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build().ok()?;
    let mut resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() { return None; }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if bytes.len().saturating_add(chunk.len()) > MAX_UU_ROUTER_BODY { return None; }
        bytes.extend_from_slice(&chunk);
    }
    parse_uu_router(&String::from_utf8(bytes).ok()?)
}

/// Query the cooperative UU router plugin on the default gateway (`http://<gw>:16363/router`).
async fn discover_uu_router(gateway: Ipv4Addr) -> Option<UuRouter> {
    discover_uu_router_at(&format!("http://{gateway}:16363/router")).await
}

/// This host's LAN identity on the default IPv4 route: (mac, ip, subnet mask).
#[cfg(target_os = "linux")]
pub fn lan_info() -> Option<(String, String, String)> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    let (iface, _) = parse_default_route(&routes)?;
    let mac = std::fs::read_to_string(format!("/sys/class/net/{iface}/address")).ok()?.trim().to_owned();
    parse_mac(&mac)?;
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 { return None; }
    let mut result = None;
    let mut cursor = addrs;
    while !cursor.is_null() {
        let entry = unsafe { &*cursor };
        cursor = entry.ifa_next;
        if entry.ifa_addr.is_null() || entry.ifa_netmask.is_null() { continue; }
        let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }.to_string_lossy();
        if name != iface.as_str() || i32::from(unsafe { (*entry.ifa_addr).sa_family }) != libc::AF_INET { continue; }
        let v4 = |p: *mut libc::sockaddr| Ipv4Addr::from(u32::from_be(unsafe { (*(p as *const libc::sockaddr_in)).sin_addr.s_addr }));
        result = Some((mac.clone(), v4(entry.ifa_addr).to_string(), v4(entry.ifa_netmask).to_string()));
        break;
    }
    unsafe { libc::freeifaddrs(addrs) };
    result
}
#[cfg(not(target_os = "linux"))]
pub fn lan_info() -> Option<(String, String, String)> { None }

/// Body of the WOL LAN registration request (same address as `inner_ip` and `ip`: this host has one LAN address).
fn report_body(mac: &str, ip: &str, subnet_mask: &str, uu_router: Option<&UuRouter>) -> serde_json::Value {
    let mut body = serde_json::json!({ "mac": mac, "inner_ip": ip, "ip": ip, "subnet_mask": subnet_mask });
    if let Some(router) = uu_router {
        body["uu_router"] = serde_json::json!({ "type": router.kind, "sn": router.sn, "model": router.model });
    }
    body
}

const DEFAULT_WOL_BASE_URL: &str = "https://api-ipv4.nrd.nie.163.com";

/// Report this host's LAN identity (and when `UU_WOL_TARGET=1`, enable `support_wol` and probe the
/// default gateway's cooperative UU router plugin) after sign-in.
/// The server rejects the report (HTTP 422, code 1001) unless `inner_ip` is present; pure helper mode
/// (`UU_WOL_HELPER=1` alone) skips router probing and omits `uu_router`.
pub async fn report(auth: &crate::auth::UUAuthClient) {
    let Some((mac, ip, subnet_mask)) = lan_info() else { log::warn!("WOL: no IPv4 default-route interface"); return; };
    let uu_router = if target_enabled() {
        match auth.post_json("/api/v1/device/set_support_wol", &serde_json::json!({ "support_wol": true })).await {
            Ok((status, value)) => log::info!("WOL target: set_support_wol status={status} code={:?}",
                value.get("code").and_then(serde_json::Value::as_i64)),
            Err(error) => log::warn!("WOL target: set_support_wol failed: {error}"),
        }
        match default_gateway() {
            Some(gw) => discover_uu_router(gw).await,
            None => None,
        }
    } else {
        None
    };
    let body = report_body(&mac, &ip, &subnet_mask, uu_router.as_ref());
    let base = auth.creds.base_url.as_deref().unwrap_or(DEFAULT_WOL_BASE_URL);
    match auth.post_json_url(base, "/api/v1/device/wake_on_lan/info", &body).await {
        Ok((status, value)) => log::info!("WOL: LAN info reported: status={status} code={:?} support_wol={:?} uu_router={}",
            value.get("code").and_then(serde_json::Value::as_i64),
            value.get("data").and_then(|d| d.get("support_wol").or_else(|| d.get("turn_on_wol")))
                .or_else(|| value.get("support_wol").or_else(|| value.get("turn_on_wol"))),
            uu_router.is_some()),
        Err(error) => log::warn!("WOL: LAN info report failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_once(reply: Vec<u8>) -> Option<UuRouter> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut req = [0u8; 1024];
            let _ = socket.read(&mut req).await;
            let _ = socket.write_all(&reply).await;
            let _ = socket.shutdown().await;
        });
        let result = discover_uu_router_at(&format!("http://{addr}/router")).await;
        server.abort();
        result
    }

    #[tokio::test]
    async fn discover_uu_router_parses_ok_and_rejects_redirect_or_oversized_chunked() {
        let ok = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ntype:xiaomi-coop\r\nsn:12345/TESTSN\r\nmodel:R3600\r\n".to_vec();
        assert_eq!(serve_once(ok).await, Some(UuRouter { kind: "xiaomi-coop".into(), sn: "12345/TESTSN".into(), model: "R3600".into() }));

        let redirect = b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/other\r\nContent-Length: 0\r\n\r\n".to_vec();
        assert_eq!(serve_once(redirect).await, None);

        let part = "x".repeat(MAX_UU_ROUTER_BODY / 2 + 64);
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{part}\r\n{:x}\r\n{part}\r\n0\r\n\r\n",
            part.len(), part.len()
        ).into_bytes();
        assert_eq!(serve_once(chunked).await, None);
    }
    #[test]
    fn mac_parsing_and_packet() {
        assert_eq!(parse_mac("AA:bb:cc:dd:ee:01"), Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 1]));
        assert_eq!(parse_mac("aa-bb-cc-dd-ee-01"), parse_mac("aabbccddee01"));
        assert!(parse_mac("aa:bb:cc").is_none() && parse_mac("zz:bb:cc:dd:ee:01").is_none() && parse_mac("00:00:00:00:00:00").is_none());
        let packet = magic_packet([1, 2, 3, 4, 5, 6]);
        assert_eq!(packet.len(), 102);
        assert_eq!(&packet[..6], &[0xff; 6]);
        assert_eq!(&packet[96..], &[1, 2, 3, 4, 5, 6]);
    }
    #[test]
    fn report_body_has_inner_ip() {
        let body = report_body("aa:bb:cc:dd:ee:01", "192.168.2.29", "255.255.255.0", None);
        assert_eq!(body["inner_ip"], "192.168.2.29");
        assert_eq!(body["ip"], "192.168.2.29");
        assert_eq!(body["mac"], "aa:bb:cc:dd:ee:01");
        assert_eq!(body["subnet_mask"], "255.255.255.0");
        assert!(body.get("uu_router").is_none());
    }
    #[test]
    fn report_body_includes_uu_router_when_present() {
        let router = UuRouter { kind: "xiaomi-coop".into(), sn: "12345/TESTSN".into(), model: "R3600".into() };
        let body = report_body("aa:bb:cc:dd:ee:01", "192.168.31.10", "255.255.255.0", Some(&router));
        assert_eq!(body["uu_router"]["type"], "xiaomi-coop");
        assert_eq!(body["uu_router"]["sn"], "12345/TESTSN");
        assert_eq!(body["uu_router"]["model"], "R3600");
    }
    #[test]
    fn parse_uu_router_response() {
        let ok = "type:xiaomi-coop\r\nsn:12345/TESTSN\r\nmodel:R3600\r\n";
        assert_eq!(parse_uu_router(ok), Some(UuRouter { kind: "xiaomi-coop".into(), sn: "12345/TESTSN".into(), model: "R3600".into() }));
        assert_eq!(parse_uu_router("type:xiaomi-coop\nmodel:R3600\n"), None);
        assert_eq!(parse_uu_router(""), None);
    }
    #[test]
    fn parse_proc_net_route_default_gateway() {
        let gw_hex = format!("{:08X}", u32::from_ne_bytes([192, 168, 31, 1]));
        let sample = format!("Iface\tDestination\tGateway\tFlags\neth0\t00000000\t{gw_hex}\t0003\neth0\t001FA8C0\t00000000\t0001\n");
        assert_eq!(parse_default_route(&sample), Some(("eth0".into(), Some(Ipv4Addr::new(192, 168, 31, 1)))));
        let no_gw = "Iface\tDestination\tGateway\tFlags\nppp0\t00000000\t00000000\t0003\n";
        assert_eq!(parse_default_route(no_gw), Some(("ppp0".into(), None)));
    }

    #[test]
    fn directed_broadcast() {
        assert_eq!(subnet_broadcast("192.168.2.29", "255.255.255.0"), Some(Ipv4Addr::new(192, 168, 2, 255)));
        assert_eq!(subnet_broadcast("10.1.2.3", "255.255.0.0"), Some(Ipv4Addr::new(10, 1, 255, 255)));
        assert_eq!(subnet_broadcast("10.1.2.3", "255.0.255.0"), None);
        assert_eq!(subnet_broadcast("", "255.255.255.0"), None);
    }
    #[test]
    fn push_without_target_is_rejected() {
        assert!(handle_push(&serde_json::json!({})).is_err());
        assert!(handle_push(&serde_json::json!({"target_device": {"mac": "nope"}})).is_err());
    }
}
