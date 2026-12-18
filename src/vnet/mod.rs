pub mod config;

pub use config::{NodeMode, VnetConfig, ZDESK_DEFAULT_DIRECT_PORT};

use easytier::{
    common::config::{
        ConfigFileControl, ConfigLoader, NetworkIdentity, PeerConfig, TomlConfigLoader,
    },
    instance::factory::{native_instance_manager_with_runtime, NativeInstanceManager},
};
use hbb_common::{
    anyhow::{anyhow, bail},
    log, tokio, ResultType,
};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    sync::{Arc, OnceLock, RwLock},
};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VnetPeer {
    pub peer_id: u32,
    pub hostname: String,
    pub ipv4: String,
    pub latency_ms: f64,
    pub is_p2p: bool,
    pub tunnel_proto: String,
    pub loss_rate: f64,
    pub version: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VnetStatus {
    pub enabled: bool,
    pub configured: bool,
    pub running: bool,
    pub my_ipv4: String,
    pub hostname: String,
    pub nat_type: String,
    pub socks5_addr: Option<String>,
    pub direct_port: u16,
    pub peers_count: usize,
    pub error: Option<String>,
}

struct ActiveInstance {
    manager: Arc<NativeInstanceManager>,
    instance_id: Uuid,
    socks5_addr: SocketAddr,
    config: VnetConfig,
}

struct VnetRuntimeState {
    active: Option<ActiveInstance>,
    last_error: Option<String>,
    cached_socks5: Option<SocketAddr>,
    cached_config: VnetConfig,
    cached_peer_ips: Vec<Ipv4Addr>,
}

impl Default for VnetRuntimeState {
    fn default() -> Self {
        Self {
            active: None,
            last_error: None,
            cached_socks5: None,
            cached_config: VnetConfig::default(),
            cached_peer_ips: Vec::new(),
        }
    }
}

struct VnetManager {
    op_lock: AsyncMutex<()>,
    state: RwLock<VnetRuntimeState>,
}

static GLOBAL_VNET: OnceLock<VnetManager> = OnceLock::new();
static VNET_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn global() -> &'static VnetManager {
    GLOBAL_VNET.get_or_init(|| VnetManager {
        op_lock: AsyncMutex::new(()),
        state: RwLock::new(VnetRuntimeState::default()),
    })
}

/// Long-lived Tokio runtime dedicated to the embedded EasyTier instance so FFI
/// worker threads using temporary `block_on` runtimes never drop EasyTier tasks.
pub fn vnet_runtime_handle() -> tokio::runtime::Handle {
    VNET_RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("zdesk-vnet")
                .enable_all()
                .build()
                .expect("Failed to create Zdesk vnet Tokio runtime")
        })
        .handle()
        .clone()
}

/// Reserve an unused ephemeral TCP port on 127.0.0.1 for EasyTier's local SOCKS5 portal.
fn allocate_local_port() -> ResultType<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

/// Build an EasyTier ACL that:
/// 1. Statefully allows all outbound TCP connections from this Zdesk node (so return
///    packets from remote peers' direct-access ports are accepted).
/// 2. Allows inbound TCP connections ONLY to this node's Zdesk direct-access port.
/// 3. Drops all other unsolicited inbound TCP traffic to prevent other localhost ports
///    from being reached via EasyTier's `no_tun` TCP proxy.
fn build_zdesk_acl(direct_port: u16) -> easytier::proto::acl::Acl {
    use easytier::proto::acl::{Acl, AclV1, Action, Chain, ChainType, Protocol, Rule};

    Acl {
        acl_v1: Some(AclV1 {
            chains: vec![
                Chain {
                    name: "zdesk_outbound".to_owned(),
                    chain_type: ChainType::Outbound as i32,
                    description: "Allow stateful outbound Zdesk connections".to_owned(),
                    enabled: true,
                    rules: vec![Rule {
                        name: "allow_outbound_tcp_stateful".to_owned(),
                        description: "Track outbound TCP for return packets".to_owned(),
                        priority: 1000,
                        enabled: true,
                        protocol: Protocol::Tcp as i32,
                        ports: vec!["0-65535".to_owned()],
                        source_ips: vec![],
                        destination_ips: vec![],
                        source_ports: vec![],
                        action: Action::Allow as i32,
                        rate_limit: 0,
                        burst_limit: 0,
                        stateful: true,
                        source_groups: vec![],
                        destination_groups: vec![],
                    }],
                    default_action: Action::Allow as i32,
                },
                Chain {
                    name: "zdesk_inbound".to_owned(),
                    chain_type: ChainType::Inbound as i32,
                    description: "Allow inbound TCP only to Zdesk direct-access port".to_owned(),
                    enabled: true,
                    rules: vec![
                        Rule {
                            name: "allow_zdesk_direct_port".to_owned(),
                            description: "Allow inbound Zdesk direct desktop port".to_owned(),
                            priority: 1000,
                            enabled: true,
                            protocol: Protocol::Tcp as i32,
                            ports: vec![direct_port.to_string()],
                            source_ips: vec![],
                            destination_ips: vec![],
                            source_ports: vec![],
                            action: Action::Allow as i32,
                            rate_limit: 0,
                            burst_limit: 0,
                            stateful: true,
                            source_groups: vec![],
                            destination_groups: vec![],
                        },
                        Rule {
                            name: "deny_other_inbound_tcp".to_owned(),
                            description: "Drop all other unsolicited inbound TCP".to_owned(),
                            priority: 0,
                            enabled: true,
                            protocol: Protocol::Tcp as i32,
                            ports: vec!["0-65535".to_owned()],
                            source_ips: vec![],
                            destination_ips: vec![],
                            source_ports: vec![],
                            action: Action::Drop as i32,
                            rate_limit: 0,
                            burst_limit: 0,
                            stateful: false,
                            source_groups: vec![],
                            destination_groups: vec![],
                        },
                    ],
                    default_action: Action::Allow as i32,
                },
            ],
            group: None,
        }),
    }
}

/// Build an EasyTier `TomlConfigLoader` for pure userspace (`no_tun` + `smoltcp` + SOCKS5) operation.
pub(crate) fn build_easytier_config(
    cfg: &VnetConfig,
    socks5_port: u16,
    explicit_listeners: Option<Vec<url::Url>>,
) -> ResultType<TomlConfigLoader> {
    let ipv4_cidr = cfg
        .canonical_ipv4_cidr()
        .ok_or_else(|| anyhow!("Invalid virtual IPv4 address: {}", cfg.ipv4))?;

    let toml_cfg = TomlConfigLoader::new_from_str(&format!("ipv4 = \"{ipv4_cidr}\"\n"))
        .map_err(|e| anyhow!("Failed to initialize EasyTier config: {e}"))?;

    toml_cfg.set_inst_name("zdesk".to_owned());
    toml_cfg.set_hostname(Some(cfg.effective_hostname()));
    toml_cfg.set_dhcp(false);
    toml_cfg.set_network_identity(NetworkIdentity::new(
        cfg.network_name.trim().to_owned(),
        cfg.network_secret.trim().to_owned(),
    ));

    let peers: Vec<PeerConfig> = cfg
        .effective_peers()
        .into_iter()
        .filter_map(|raw| match url::Url::parse(&raw) {
            Ok(uri) => Some(PeerConfig {
                uri,
                peer_public_key: None,
            }),
            Err(err) => {
                log::warn!("Ignoring invalid EasyTier peer URI '{}': {}", raw, err);
                None
            }
        })
        .collect();
    toml_cfg.set_peers(peers);

    // Use ephemeral listener ports by default so Zdesk never collides with a standalone
    // EasyTier instance already bound to port 11010.
    let listeners = explicit_listeners.unwrap_or_else(|| {
        vec![
            url::Url::parse("udp://0.0.0.0:0").expect("valid udp listener"),
            url::Url::parse("tcp://0.0.0.0:0").expect("valid tcp listener"),
        ]
    });
    toml_cfg.set_listeners(listeners);

    let socks_url = url::Url::parse(&format!("socks5://127.0.0.1:{socks5_port}"))
        .map_err(|e| anyhow!("Invalid SOCKS5 portal URL: {e}"))?;
    toml_cfg.set_socks5_portal(Some(socks_url));

    // Only allow inbound mesh TCP connections to reach Zdesk's direct-access port on 127.0.0.1,
    // while tracking outbound TCP connections statefully so return SYN-ACK/data packets pass.
    let direct_port = if cfg.direct_port == 0 {
        ZDESK_DEFAULT_DIRECT_PORT
    } else {
        cfg.direct_port
    };
    toml_cfg.set_acl(Some(build_zdesk_acl(direct_port)));

    let mut flags = toml_cfg.get_flags();
    flags.no_tun = true;
    flags.use_smoltcp = true;
    flags.bind_device = false;
    flags.enable_encryption = true;
    flags.enable_ipv6 = false;
    toml_cfg.set_flags(flags);

    Ok(toml_cfg)
}

/// Start (or restart) the global embedded EasyTier network using the given configuration.
pub async fn start_with_config(cfg: VnetConfig) -> ResultType<()> {
    let mgr = global();
    let _guard = mgr.op_lock.lock().await;

    // Stop any previously running instance first.
    stop_inner(mgr).await;

    {
        let mut st = mgr.state.write().unwrap();
        st.cached_config = cfg.clone();
        st.last_error = None;
        st.cached_socks5 = None;
        st.cached_peer_ips.clear();
    }

    if !cfg.enabled || !cfg.is_configured() {
        log::info!(
            "Zdesk vnet not started (enabled={}, configured={})",
            cfg.enabled,
            cfg.is_configured()
        );
        return Ok(());
    }

    if let Err(msg) = cfg.validate() {
        mgr.state.write().unwrap().last_error = Some(msg.clone());
        bail!("{msg}");
    }

    let socks5_port = allocate_local_port()?;
    let socks5_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), socks5_port);
    let toml_cfg = match build_easytier_config(&cfg, socks5_port, None) {
        Ok(c) => c,
        Err(err) => {
            mgr.state.write().unwrap().last_error = Some(err.to_string());
            return Err(err);
        }
    };

    let rt_handle = vnet_runtime_handle();
    let et_manager = Arc::new(native_instance_manager_with_runtime(rt_handle));
    let instance_id = match et_manager
        .run_network_instance(toml_cfg, ConfigFileControl::STATIC_CONFIG)
    {
        Ok(id) => id,
        Err(err) => {
            let msg = format!("Failed to start EasyTier instance: {err}");
            log::error!("{msg}");
            mgr.state.write().unwrap().last_error = Some(msg.clone());
            bail!("{msg}");
        }
    };

    log::info!(
        "Zdesk EasyTier started: id={}, vip={}, socks5={}, direct_port={}, peers={:?}",
        instance_id,
        cfg.ipv4,
        socks5_addr,
        cfg.direct_port,
        cfg.effective_peers()
    );

    {
        let mut st = mgr.state.write().unwrap();
        st.cached_socks5 = Some(socks5_addr);
        st.active = Some(ActiveInstance {
            manager: et_manager,
            instance_id,
            socks5_addr,
            config: cfg,
        });
    }

    Ok(())
}

/// Start (or restart) EasyTier from the persisted `Config`.
pub async fn start_from_saved_config() -> ResultType<()> {
    let cfg = VnetConfig::load();
    start_with_config(cfg).await
}

/// Stop the embedded EasyTier instance cleanly.
pub async fn stop() {
    let mgr = global();
    let _guard = mgr.op_lock.lock().await;
    stop_inner(mgr).await;
}

async fn stop_inner(mgr: &VnetManager) {
    let prev = {
        let mut st = mgr.state.write().unwrap();
        st.cached_socks5 = None;
        st.cached_peer_ips.clear();
        st.active.take()
    };
    if let Some(active) = prev {
        if let Err(err) = active
            .manager
            .delete_network_instances(vec![active.instance_id])
            .await
        {
            log::warn!("Error stopping previous EasyTier instance: {err}");
        }
    }
}

/// Returns the local SOCKS5 address if EasyTier is running in this process.
pub fn local_socks5_addr() -> Option<SocketAddr> {
    global().state.read().unwrap().cached_socks5
}

/// Synchronously check whether `target_ip` belongs to the Zdesk virtual network.
/// Works in both server and client processes (reads saved config + cached peers).
pub fn is_virtual_ip(target_ip: IpAddr) -> bool {
    let IpAddr::V4(v4) = target_ip else {
        return false;
    };
    {
        let st = global().state.read().unwrap();
        if st.cached_peer_ips.contains(&v4) {
            return true;
        }
        if st.cached_config.is_configured() && st.cached_config.contains_virtual_ip(target_ip) {
            return true;
        }
    }
    let cfg = VnetConfig::load();
    cfg.is_configured() && cfg.contains_virtual_ip(target_ip)
}

/// Returns true if an inbound TCP connection on `direct_server` is allowed.
///
/// In Zdesk's pure `no_tun` design:
/// - Inbound traffic from EasyTier peers arrives via EasyTier's userspace TCP proxy
///   from `127.0.0.1` (loopback).
/// - If a TUN device is also ever used, traffic arrives from the virtual subnet.
/// - All other LAN/WAN source IPs are rejected to prevent unauthorized direct access.
pub fn is_allowed_direct_source(peer_addr: SocketAddr, cfg: &VnetConfig) -> bool {
    let ip = peer_addr.ip();
    if ip.is_loopback() {
        return true;
    }
    if cfg.is_configured() && cfg.contains_virtual_ip(ip) {
        return true;
    }
    false
}

/// Query live peers from the running EasyTier instance in this process.
pub async fn get_local_peers() -> Vec<VnetPeer> {
    let snapshot = {
        let st = global().state.read().unwrap();
        st.active
            .as_ref()
            .map(|a| (a.manager.clone(), a.instance_id))
    };
    let Some((manager, instance_id)) = snapshot else {
        return Vec::new();
    };
    let Some(info) = manager.network_info(instance_id).await else {
        return Vec::new();
    };
    let peers = extract_peers_from_info(&info);
    {
        let mut st = global().state.write().unwrap();
        st.cached_peer_ips = peers
            .iter()
            .filter_map(|p| p.ipv4.parse::<Ipv4Addr>().ok())
            .collect();
    }
    peers
}

/// Query live status from the running EasyTier instance in this process.
pub async fn get_local_status() -> VnetStatus {
    let (active_snap, last_error, cfg) = {
        let st = global().state.read().unwrap();
        let snap = st
            .active
            .as_ref()
            .map(|a| (a.manager.clone(), a.instance_id, a.socks5_addr, a.config.clone()));
        (snap, st.last_error.clone(), st.cached_config.clone())
    };

    let cfg = if let Some((_, _, _, ref c)) = active_snap {
        c.clone()
    } else if cfg.is_configured() {
        cfg
    } else {
        VnetConfig::load()
    };

    let mut status = VnetStatus {
        enabled: cfg.enabled,
        configured: cfg.is_configured(),
        running: false,
        my_ipv4: cfg
            .parsed_ipv4_cidr()
            .map(|(ip, _)| ip.to_string())
            .unwrap_or_default(),
        hostname: cfg.effective_hostname(),
        nat_type: "Unknown".to_owned(),
        socks5_addr: None,
        direct_port: cfg.direct_port,
        peers_count: 0,
        error: last_error,
    };

    if let Some((manager, instance_id, socks5_addr, _)) = active_snap {
        status.socks5_addr = Some(socks5_addr.to_string());
        if let Some(info) = manager.network_info(instance_id).await {
            status.running = info.running;
            if let Some(err) = info.error_msg.as_ref().filter(|e| !e.is_empty()) {
                status.error = Some(err.clone());
            }
            if let Some(my) = info.my_node_info.as_ref() {
                if let Some(vip) = my
                    .virtual_ipv4
                    .as_ref()
                    .and_then(|v| v.address.as_ref())
                    .map(|a| Ipv4Addr::from(a.addr))
                {
                    status.my_ipv4 = vip.to_string();
                }
                if !my.hostname.is_empty() {
                    status.hostname = my.hostname.clone();
                }
                if let Some(stun) = my.stun_info.as_ref() {
                    if let Ok(nt) = easytier::proto::common::NatType::try_from(stun.udp_nat_type) {
                        status.nat_type = format!("{nt:?}");
                    }
                }
            }
            let peers = extract_peers_from_info(&info);
            status.peers_count = peers.len();
        }
    }

    status
}

fn extract_peers_from_info(
    info: &easytier::proto::api::manage::NetworkInstanceRunningInfo,
) -> Vec<VnetPeer> {
    let my_peer_id = info.my_node_info.as_ref().map(|m| m.peer_id).unwrap_or(0);
    let mut out = Vec::new();
    for pair in &info.peer_route_pairs {
        let Some(route) = pair.route.as_ref() else {
            continue;
        };
        // Skip self
        if route.peer_id == my_peer_id && my_peer_id != 0 {
            continue;
        }
        // Skip EasyTier public relay / shared bootstrap servers
        if route
            .feature_flag
            .as_ref()
            .is_some_and(|f| f.is_public_server)
        {
            continue;
        }
        let Some(ipv4) = route
            .ipv4_addr
            .as_ref()
            .and_then(|v| v.address.as_ref())
            .map(|a| Ipv4Addr::from(a.addr))
        else {
            continue;
        };

        let is_p2p = route.cost == 1;
        let latency_ms = pair
            .get_latency_ms()
            .unwrap_or_else(|| (route.path_latency.max(0)) as f64);
        let tunnel_proto = if is_p2p {
            pair.get_conn_protos()
                .map(|v| v.join("/").to_uppercase())
                .unwrap_or_else(|| "P2P".to_owned())
        } else {
            "RELAY".to_owned()
        };
        let loss_rate = pair.get_loss_rate().unwrap_or(0.0);

        out.push(VnetPeer {
            peer_id: route.peer_id,
            hostname: if route.hostname.is_empty() {
                ipv4.to_string()
            } else {
                route.hostname.clone()
            },
            ipv4: ipv4.to_string(),
            latency_ms: (latency_ms * 10.0).round() / 10.0,
            is_p2p,
            tunnel_proto,
            loss_rate,
            version: route.version.clone(),
        });
    }
    out.sort_by(|a, b| a.hostname.cmp(&b.hostname).then(a.ipv4.cmp(&b.ipv4)));
    out
}

/// If `target` (`"ip:port"`) points to an IP in the Zdesk virtual network, connect to it
/// through the local EasyTier SOCKS5 portal without altering RustDesk's global proxy settings.
///
/// Returns:
/// - `Ok(Some(Stream::Tcp(..)))` when connected via the embedded EasyTier mesh.
/// - `Ok(None)` when `target` is NOT in the virtual network (caller should proceed normally).
/// - `Err(..)` when `target` IS in the virtual network, but EasyTier is not running or failed.
pub async fn try_connect_via_vnet(
    target: &str,
    ms_timeout: u64,
) -> ResultType<Option<hbb_common::Stream>> {
    let target_ip = match target.parse::<SocketAddr>() {
        Ok(sa) => sa.ip(),
        Err(_) => match target.parse::<IpAddr>() {
            Ok(ip) => ip,
            Err(_) => return Ok(None),
        },
    };

    if !is_virtual_ip(target_ip) {
        return Ok(None);
    }

    let Some(socks_addr) = resolve_socks5_addr().await else {
        bail!(
            "Zdesk virtual network is not running. Please configure and enable it in Settings -> Virtual Network."
        );
    };

    log::info!(
        "Routing Zdesk virtual IP connection {} via embedded EasyTier SOCKS5 {}",
        target,
        socks_addr
    );
    let socks = hbb_common::config::Socks5Server {
        proxy: socks_addr,
        username: String::new(),
        password: String::new(),
    };
    let framed = hbb_common::tcp::FramedStream::connect(target, None, &socks, ms_timeout).await?;
    Ok(Some(hbb_common::Stream::Tcp(framed)))
}

/// Resolve the active SOCKS5 portal address: checks this process first,
/// then queries the running background service over IPC (multi-process mode).
pub async fn resolve_socks5_addr() -> Option<String> {
    if let Some(addr) = local_socks5_addr() {
        return Some(addr.to_string());
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Ok(status) = query_status_via_ipc().await {
            if status.running {
                return status.socks5_addr;
            }
        }
    }
    None
}

/// Query status from the local process if running, otherwise over IPC from the service process.
pub async fn query_status() -> VnetStatus {
    if local_socks5_addr().is_some() {
        return get_local_status().await;
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Ok(status) = query_status_via_ipc().await {
            return status;
        }
    }
    get_local_status().await
}

/// Query peers from the local process if running, otherwise over IPC from the service process.
pub async fn query_peers() -> Vec<VnetPeer> {
    if local_socks5_addr().is_some() {
        return get_local_peers().await;
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if let Ok(peers) = query_peers_via_ipc().await {
            return peers;
        }
    }
    Vec::new()
}

/// Save config and notify the active vnet owner (local process or service via IPC) to reload.
pub async fn apply_config(cfg: VnetConfig) -> ResultType<()> {
    cfg.validate().map_err(|e| anyhow!(e))?;
    cfg.save();

    if local_socks5_addr().is_some() {
        return start_with_config(cfg).await;
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if notify_reload_via_ipc(cfg.clone()).await.is_ok() {
            return Ok(());
        }
    }

    // Fallback (portable / standalone UI process without a background service):
    // run EasyTier directly inside this process.
    start_with_config(cfg).await
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn query_status_via_ipc() -> ResultType<VnetStatus> {
    use crate::ipc::{connect, Data};
    let mut conn = connect(1000, "").await?;
    conn.send(&Data::VnetStatus(None)).await?;
    match conn.next_timeout(1500).await? {
        Some(Data::VnetStatus(Some(json))) => Ok(serde_json::from_str(&json)?),
        _ => bail!("No VnetStatus response from IPC"),
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn query_peers_via_ipc() -> ResultType<Vec<VnetPeer>> {
    use crate::ipc::{connect, Data};
    let mut conn = connect(1000, "").await?;
    conn.send(&Data::VnetPeers(None)).await?;
    match conn.next_timeout(1500).await? {
        Some(Data::VnetPeers(Some(json))) => Ok(serde_json::from_str(&json)?),
        _ => bail!("No VnetPeers response from IPC"),
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
async fn notify_reload_via_ipc(cfg: VnetConfig) -> ResultType<()> {
    use crate::ipc::{connect, Data};
    let mut conn = connect(1000, "").await?;
    let json = serde_json::to_string(&cfg)?;
    conn.send(&Data::VnetSetConfig(Some(json))).await?;
    match conn.next_timeout(3000).await? {
        Some(Data::VnetSetConfig(None)) => Ok(()),
        Some(Data::VnetSetConfig(Some(err))) if !err.is_empty() => bail!("{err}"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbb_common::{config::Socks5Server, tcp::FramedStream};
    use tokio::{
        net::TcpListener as TokioTcpListener,
        time::{sleep, Duration},
    };

    #[test]
    fn direct_source_whitelist_allows_loopback_and_virtual_subnet_only() {
        let mut cfg = VnetConfig::default();
        cfg.network_name = "test-net".to_owned();
        cfg.network_secret = "test-secret".to_owned();
        cfg.ipv4 = "10.144.0.1/24".to_owned();

        assert!(is_allowed_direct_source("127.0.0.1:54321".parse().unwrap(), &cfg));
        assert!(is_allowed_direct_source("[::1]:54321".parse().unwrap(), &cfg));
        assert!(is_allowed_direct_source("10.144.0.99:54321".parse().unwrap(), &cfg));
        assert!(!is_allowed_direct_source("192.168.1.50:54321".parse().unwrap(), &cfg));
        assert!(!is_allowed_direct_source("8.8.8.8:54321".parse().unwrap(), &cfg));
    }

    #[tokio::test]
    async fn non_virtual_ip_bypasses_vnet_routing() {
        let res = try_connect_via_vnet("192.168.1.50:21128", 1000).await.unwrap();
        assert!(res.is_none());
        let res_invalid = try_connect_via_vnet("not-an-ip", 1000).await.unwrap();
        assert!(res_invalid.is_none());
    }

    /// End-to-end verification of Zdesk's pure userspace `no_tun` architecture:
    /// - Spins up Node A (10.144.88.1/24) and Node B (10.144.88.2/24) in-process with `no_tun = true`.
    /// - Starts a mock Zdesk direct-access echo server on `127.0.0.1:<allowed_port>`
    ///   and a non-whitelisted echo server on `127.0.0.1:<blocked_port>`.
    /// - Connects from Node A through Node A's EasyTier SOCKS5 portal using RustDesk's own
    ///   `hbb_common::tcp::FramedStream::connect` to `10.144.88.2:<allowed_port>`.
    /// - Verifies peer discovery, round-trip data through the encrypted mesh, AND that
    ///   `tcp_whitelist` blocks connections to `<blocked_port>`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_no_tun_nodes_discover_and_connect_via_rustdesk_socks5() {
        let allowed_listener = TokioTcpListener::bind("127.0.0.1:0").await.unwrap();
        let allowed_port = allowed_listener.local_addr().unwrap().port();
        let blocked_listener = TokioTcpListener::bind("127.0.0.1:0").await.unwrap();
        let blocked_port = blocked_listener.local_addr().unwrap().port();

        // Mock Zdesk direct-access server on 127.0.0.1:<allowed_port> using RustDesk's FramedStream
        let allowed_task = tokio::spawn(async move {
            let (sock, peer) = allowed_listener.accept().await.unwrap();
            assert!(
                peer.ip().is_loopback(),
                "Expected no_tun TCP proxy inbound connection from loopback, got {peer}"
            );
            let local_addr = sock.local_addr().unwrap();
            let mut srv_stream = FramedStream::from(sock, local_addr);
            let incoming = srv_stream
                .next_timeout(5000)
                .await
                .expect("Server timed out waiting for frame")
                .expect("Server read error");
            srv_stream.send_raw(incoming.to_vec()).await.unwrap();
            // Keep stream open briefly so client receives flush cleanly
            sleep(Duration::from_millis(200)).await;
        });

        let blocked_task = tokio::spawn(async move {
            if let Ok((sock, _)) = blocked_listener.accept().await {
                let local_addr = sock.local_addr().unwrap();
                let mut srv_stream = FramedStream::from(sock, local_addr);
                if let Some(Ok(incoming)) = srv_stream.next_timeout(2000).await {
                    let _ = srv_stream.send_raw(incoming.to_vec()).await;
                }
            }
        });

        let node_b_et_port = allocate_local_port().unwrap();
        let node_b_socks_port = allocate_local_port().unwrap();
        let node_a_socks_port = allocate_local_port().unwrap();

        let cfg_b = VnetConfig {
            enabled: true,
            network_name: "zdesk-e2e-test".to_owned(),
            network_secret: "zdesk-e2e-secret".to_owned(),
            ipv4: "10.144.88.2/24".to_owned(),
            hostname: "zdesk-node-b".to_owned(),
            node_mode: NodeMode::Custom,
            public_peers: vec![],
            custom_peers: vec![],
            direct_port: allowed_port,
            enable_id_mode: false,
        };

        let cfg_a = VnetConfig {
            enabled: true,
            network_name: "zdesk-e2e-test".to_owned(),
            network_secret: "zdesk-e2e-secret".to_owned(),
            ipv4: "10.144.88.1/24".to_owned(),
            hostname: "zdesk-node-a".to_owned(),
            node_mode: NodeMode::Custom,
            public_peers: vec![],
            custom_peers: vec![format!("tcp://127.0.0.1:{node_b_et_port}")],
            direct_port: allowed_port,
            enable_id_mode: false,
        };

        let toml_b = build_easytier_config(
            &cfg_b,
            node_b_socks_port,
            Some(vec![
                url::Url::parse(&format!("tcp://127.0.0.1:{node_b_et_port}")).unwrap(),
            ]),
        )
        .unwrap();
        let toml_a = build_easytier_config(&cfg_a, node_a_socks_port, Some(vec![])).unwrap();

        let rt = tokio::runtime::Handle::current();
        let mgr_b = Arc::new(native_instance_manager_with_runtime(rt.clone()));
        let mgr_a = Arc::new(native_instance_manager_with_runtime(rt));

        let id_b = mgr_b
            .run_network_instance(toml_b, ConfigFileControl::STATIC_CONFIG)
            .unwrap();
        // Wait for Node B's listener to be ready before starting Node A (matters on slower 2-core CI VMs)
        for _ in 0..50 {
            if let Some(info) = mgr_b.network_info(id_b).await {
                if info.running {
                    break;
                }
            }
            sleep(Duration::from_millis(200)).await;
        }
        sleep(Duration::from_millis(300)).await;
        let id_a = mgr_a
            .run_network_instance(toml_a, ConfigFileControl::STATIC_CONFIG)
            .unwrap();

        // Wait up to 30s for Node A to discover Node B in its route table
        let mut discovered = None;
        for _ in 0..150 {
            if let Some(info) = mgr_a.network_info(id_a).await {
                let peers = extract_peers_from_info(&info);
                if let Some(p) = peers.into_iter().find(|p| p.ipv4 == "10.144.88.2") {
                    discovered = Some(p);
                    break;
                }
            }
            sleep(Duration::from_millis(200)).await;
        }
        let peer_b = discovered.expect("Node A did not discover Node B within 30s");
        assert_eq!(peer_b.hostname, "zdesk-node-b");
        assert!(peer_b.is_p2p, "Expected direct P2P route, got {:?}", peer_b);

        // Connect from Node A -> 10.144.88.2:<allowed_port> via RustDesk's FramedStream + SOCKS5
        let socks = Socks5Server {
            proxy: format!("127.0.0.1:{node_a_socks_port}"),
            username: String::new(),
            password: String::new(),
        };
        let target = format!("10.144.88.2:{allowed_port}");
        let mut stream = FramedStream::connect(target, None, &socks, 5000)
            .await
            .expect("Failed to connect to Node B via EasyTier SOCKS5");

        let payload = b"hello-zdesk-mesh";
        stream.send_raw(payload.to_vec()).await.unwrap();
        let reply = stream
            .next_timeout(5000)
            .await
            .expect("Timed out waiting for echoed payload over EasyTier mesh")
            .expect("Read error over EasyTier mesh");
        assert_eq!(reply.as_ref(), payload);
        drop(stream);
        allowed_task.await.unwrap();

        // Verify tcp_whitelist blocks connecting to a non-whitelisted localhost port on Node B
        let blocked_target = format!("10.144.88.2:{blocked_port}");
        let blocked_result = async {
            let mut s = FramedStream::connect(blocked_target, None, &socks, 2000).await?;
            s.send_raw(b"should-be-blocked".to_vec()).await?;
            match s.next_timeout(1500).await {
                Some(Ok(bytes)) if bytes.as_ref() == b"should-be-blocked" => Ok(()),
                _ => bail!("blocked as expected"),
            }
        }
        .await;
        assert!(
            blocked_result.is_err(),
            "Non-whitelisted port {blocked_port} should be blocked by EasyTier tcp_whitelist"
        );

        let _ = mgr_a.delete_network_instances(vec![id_a]).await;
        let _ = mgr_b.delete_network_instances(vec![id_b]).await;
        blocked_task.abort();
    }
}
