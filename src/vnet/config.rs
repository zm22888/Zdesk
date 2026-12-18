use hbb_common::{
    config::Config,
    password_security::{decrypt_str_or_original, encrypt_str_or_original},
};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr};

pub const ZDESK_DEFAULT_DIRECT_PORT: u16 = 21128;

const SECRET_ENC_VERSION: &str = "00";
const SECRET_ENC_MAX_LEN: usize = 256;

// Config option keys stored in RustDesk's existing Config (Zdesk2.toml)
pub const OPT_VNET_ENABLED: &str = "zdesk-vnet-enabled";
pub const OPT_VNET_NETWORK_NAME: &str = "zdesk-vnet-network-name";
pub const OPT_VNET_NETWORK_SECRET: &str = "zdesk-vnet-network-secret";
pub const OPT_VNET_IPV4: &str = "zdesk-vnet-ipv4";
pub const OPT_VNET_HOSTNAME: &str = "zdesk-vnet-hostname";
pub const OPT_VNET_NODE_MODE: &str = "zdesk-vnet-node-mode";
pub const OPT_VNET_PUBLIC_PEERS: &str = "zdesk-vnet-public-peers";
pub const OPT_VNET_CUSTOM_PEERS: &str = "zdesk-vnet-custom-peers";
pub const OPT_VNET_DIRECT_PORT: &str = "zdesk-vnet-direct-port";
pub const OPT_ENABLE_ID_MODE: &str = "zdesk-enable-id-mode";

/// Relay / bootstrap node selection mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeMode {
    Public,
    Custom,
    Both,
}

impl Default for NodeMode {
    fn default() -> Self {
        NodeMode::Public
    }
}

impl NodeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            NodeMode::Public => "public",
            NodeMode::Custom => "custom",
            NodeMode::Both => "both",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "custom" => NodeMode::Custom,
            "both" => NodeMode::Both,
            _ => NodeMode::Public,
        }
    }
}

/// Persistent user configuration for Zdesk's embedded EasyTier virtual network.
///
/// NOTE: No network name or secret is ever hardcoded into the binary.
/// Until the user fills in `network_name`, `network_secret`, and `ipv4` in the
/// first-run wizard or Settings -> Virtual Network, `is_configured()` returns false
/// and EasyTier does not join any network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VnetConfig {
    pub enabled: bool,
    pub network_name: String,
    pub network_secret: String,
    /// Fixed virtual IPv4 address (e.g. "10.144.0.1" or "10.144.0.1/24").
    pub ipv4: String,
    /// Optional device display hostname; defaults to system hostname when empty.
    pub hostname: String,
    /// Which bootstrap/relay peer list(s) to use.
    pub node_mode: NodeMode,
    /// Public EasyTier relay node URIs (e.g. "tcp://public.example:11010").
    pub public_peers: Vec<String>,
    /// User's own self-hosted EasyTier relay node URIs.
    pub custom_peers: Vec<String>,
    /// Local direct-access port for Zdesk remote desktop (default 21128).
    pub direct_port: u16,
    /// Whether to keep legacy RustDesk ID/rendezvous server registration enabled.
    /// Defaults to false (direct IP over Zdesk mesh only).
    pub enable_id_mode: bool,
}

impl Default for VnetConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            network_name: String::new(),
            network_secret: String::new(),
            ipv4: String::new(),
            hostname: String::new(),
            node_mode: NodeMode::Public,
            public_peers: Vec::new(),
            custom_peers: Vec::new(),
            direct_port: ZDESK_DEFAULT_DIRECT_PORT,
            enable_id_mode: false,
        }
    }
}

impl VnetConfig {
    /// Returns true if the minimum required settings for joining a mesh are present.
    pub fn is_configured(&self) -> bool {
        !self.network_name.trim().is_empty()
            && !self.network_secret.trim().is_empty()
            && self.parsed_ipv4_cidr().is_some()
    }

    /// Parses `self.ipv4` into `(Ipv4Addr, prefix_len)`.
    /// Accepts either "10.144.0.1" (defaults to /24) or "10.144.0.1/24".
    pub fn parsed_ipv4_cidr(&self) -> Option<(Ipv4Addr, u8)> {
        parse_ipv4_cidr(&self.ipv4)
    }

    /// Canonical CIDR string (e.g. "10.144.0.1/24") suitable for EasyTier.
    pub fn canonical_ipv4_cidr(&self) -> Option<String> {
        let (ip, prefix) = self.parsed_ipv4_cidr()?;
        Some(format!("{ip}/{prefix}"))
    }

    /// Checks whether `ip` falls inside this node's configured virtual IPv4 subnet.
    pub fn contains_virtual_ip(&self, ip: IpAddr) -> bool {
        let IpAddr::V4(v4) = ip else {
            return false;
        };
        let Some((my_ip, prefix)) = self.parsed_ipv4_cidr() else {
            return false;
        };
        ipv4_in_subnet(v4, my_ip, prefix)
    }

    /// Returns the active list of bootstrap/relay peer URIs according to `node_mode`.
    pub fn effective_peers(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut push_clean = |list: &[String]| {
            for item in list {
                let s = item.trim();
                if !s.is_empty() && !out.iter().any(|x| x == s) {
                    out.push(s.to_owned());
                }
            }
        };
        match self.node_mode {
            NodeMode::Public => push_clean(&self.public_peers),
            NodeMode::Custom => push_clean(&self.custom_peers),
            NodeMode::Both => {
                push_clean(&self.custom_peers);
                push_clean(&self.public_peers);
            }
        }
        out
    }

    /// Effective hostname sent to EasyTier peers.
    pub fn effective_hostname(&self) -> String {
        let trimmed = self.hostname.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
        let sys = crate::whoami_hostname();
        if sys.is_empty() || sys == "localhost" {
            "Zdesk-Device".to_owned()
        } else {
            sys
        }
    }

    /// Validate user-supplied settings before persisting / starting.
    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if self.network_name.trim().is_empty() {
            return Err("Network name cannot be empty".to_owned());
        }
        if self.network_secret.trim().is_empty() {
            return Err("Network secret cannot be empty".to_owned());
        }
        if self.parsed_ipv4_cidr().is_none() {
            return Err(
                "Invalid virtual IPv4 address (expected e.g. 10.144.0.1 or 10.144.0.1/24)"
                    .to_owned(),
            );
        }
        if self.direct_port == 0 {
            return Err("Direct access port must be between 1 and 65535".to_owned());
        }
        for peer in self.effective_peers() {
            if url::Url::parse(&peer).is_err() {
                return Err(format!(
                    "Invalid peer URI '{peer}' (expected e.g. tcp://host:11010)"
                ));
            }
        }
        Ok(())
    }

    /// Load configuration from RustDesk's persistent `Config`.
    pub fn load() -> Self {
        let mut cfg = Self::default();

        let enabled_str = Config::get_option(OPT_VNET_ENABLED);
        if !enabled_str.is_empty() {
            cfg.enabled = enabled_str == "Y";
        }

        cfg.network_name = Config::get_option(OPT_VNET_NETWORK_NAME);

        let raw_secret = Config::get_option(OPT_VNET_NETWORK_SECRET);
        if !raw_secret.is_empty() {
            let (plain, _, _) = decrypt_str_or_original(&raw_secret, SECRET_ENC_VERSION);
            cfg.network_secret = plain;
        }

        cfg.ipv4 = Config::get_option(OPT_VNET_IPV4);
        cfg.hostname = Config::get_option(OPT_VNET_HOSTNAME);

        let mode_str = Config::get_option(OPT_VNET_NODE_MODE);
        if !mode_str.is_empty() {
            cfg.node_mode = NodeMode::from_str_lossy(&mode_str);
        }

        cfg.public_peers = decode_peer_list(&Config::get_option(OPT_VNET_PUBLIC_PEERS));
        cfg.custom_peers = decode_peer_list(&Config::get_option(OPT_VNET_CUSTOM_PEERS));

        let port_str = Config::get_option(OPT_VNET_DIRECT_PORT);
        if let Ok(p) = port_str.trim().parse::<u16>() {
            if p > 0 {
                cfg.direct_port = p;
            }
        }

        cfg.enable_id_mode = Config::get_option(OPT_ENABLE_ID_MODE) == "Y";

        cfg
    }

    /// Persist configuration into RustDesk's `Config` (secret is encrypted at rest).
    pub fn save(&self) {
        let mut opts = Config::get_options();
        opts.insert(
            OPT_VNET_ENABLED.to_owned(),
            if self.enabled { "Y" } else { "N" }.to_owned(),
        );
        opts.insert(
            OPT_VNET_NETWORK_NAME.to_owned(),
            self.network_name.trim().to_owned(),
        );
        let secret_trimmed = self.network_secret.trim();
        let enc_secret = if secret_trimmed.is_empty() {
            String::new()
        } else {
            encrypt_str_or_original(secret_trimmed, SECRET_ENC_VERSION, SECRET_ENC_MAX_LEN)
        };
        opts.insert(OPT_VNET_NETWORK_SECRET.to_owned(), enc_secret);
        opts.insert(OPT_VNET_IPV4.to_owned(), self.ipv4.trim().to_owned());
        opts.insert(
            OPT_VNET_HOSTNAME.to_owned(),
            self.hostname.trim().to_owned(),
        );
        opts.insert(
            OPT_VNET_NODE_MODE.to_owned(),
            self.node_mode.as_str().to_owned(),
        );
        opts.insert(
            OPT_VNET_PUBLIC_PEERS.to_owned(),
            encode_peer_list(&self.public_peers),
        );
        opts.insert(
            OPT_VNET_CUSTOM_PEERS.to_owned(),
            encode_peer_list(&self.custom_peers),
        );
        let port = if self.direct_port == 0 {
            ZDESK_DEFAULT_DIRECT_PORT
        } else {
            self.direct_port
        };
        opts.insert(OPT_VNET_DIRECT_PORT.to_owned(), port.to_string());
        opts.insert(
            OPT_ENABLE_ID_MODE.to_owned(),
            if self.enable_id_mode { "Y" } else { "N" }.to_owned(),
        );
        // Keep RustDesk's direct-server option aligned so direct IP access is always active.
        opts.insert("direct-server".to_owned(), "Y".to_owned());
        opts.insert("direct-access-port".to_owned(), port.to_string());
        Config::set_options(opts);
    }
}

pub fn parse_ipv4_cidr(input: &str) -> Option<(Ipv4Addr, u8)> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((ip_part, prefix_part)) = s.split_once('/') {
        let ip: Ipv4Addr = ip_part.trim().parse().ok()?;
        let prefix: u8 = prefix_part.trim().parse().ok()?;
        if prefix == 0 || prefix > 32 || ip.is_unspecified() || ip.is_loopback() {
            return None;
        }
        Some((ip, prefix))
    } else {
        let ip: Ipv4Addr = s.parse().ok()?;
        if ip.is_unspecified() || ip.is_loopback() {
            return None;
        }
        Some((ip, 24))
    }
}

pub fn ipv4_in_subnet(target: Ipv4Addr, network_ip: Ipv4Addr, prefix: u8) -> bool {
    if prefix == 0 {
        return true;
    }
    let mask: u32 = if prefix >= 32 {
        u32::MAX
    } else {
        !0u32 << (32 - prefix)
    };
    (u32::from(target) & mask) == (u32::from(network_ip) & mask)
}

fn encode_peer_list(peers: &[String]) -> String {
    peers
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_peer_list(raw: &str) -> Vec<String> {
    raw.split(|c| c == '\n' || c == ',' || c == ';')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

pub fn is_id_mode_enabled() -> bool {
    Config::get_option(OPT_ENABLE_ID_MODE) == "Y"
}

pub fn get_direct_port() -> u16 {
    let p = Config::get_option(OPT_VNET_DIRECT_PORT)
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0);
    if let Some(p) = p {
        return p;
    }
    Config::get_option("direct-access-port")
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0)
        .unwrap_or(ZDESK_DEFAULT_DIRECT_PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ipv4_cidr_handles_plain_and_cidr() {
        assert_eq!(
            parse_ipv4_cidr("10.144.0.1"),
            Some((Ipv4Addr::new(10, 144, 0, 1), 24))
        );
        assert_eq!(
            parse_ipv4_cidr("10.144.0.2/16"),
            Some((Ipv4Addr::new(10, 144, 0, 2), 16))
        );
        assert_eq!(parse_ipv4_cidr("127.0.0.1"), None);
        assert_eq!(parse_ipv4_cidr("0.0.0.0"), None);
        assert_eq!(parse_ipv4_cidr("10.144.0.1/33"), None);
        assert_eq!(parse_ipv4_cidr("not-an-ip"), None);
    }

    #[test]
    fn subnet_membership_matches_correctly() {
        let mut cfg = VnetConfig::default();
        cfg.ipv4 = "10.144.0.5/24".to_owned();
        assert!(cfg.contains_virtual_ip(IpAddr::V4(Ipv4Addr::new(10, 144, 0, 1))));
        assert!(cfg.contains_virtual_ip(IpAddr::V4(Ipv4Addr::new(10, 144, 0, 254))));
        assert!(!cfg.contains_virtual_ip(IpAddr::V4(Ipv4Addr::new(10, 144, 1, 1))));
        assert!(!cfg.contains_virtual_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10))));
    }

    #[test]
    fn node_mode_selects_expected_peers() {
        let cfg = VnetConfig {
            public_peers: vec!["tcp://pub.example:11010".to_owned()],
            custom_peers: vec!["tcp://my.vps:11010".to_owned()],
            node_mode: NodeMode::Public,
            ..Default::default()
        };
        assert_eq!(cfg.effective_peers(), vec!["tcp://pub.example:11010"]);

        let mut cfg_custom = cfg.clone();
        cfg_custom.node_mode = NodeMode::Custom;
        assert_eq!(cfg_custom.effective_peers(), vec!["tcp://my.vps:11010"]);

        let mut cfg_both = cfg;
        cfg_both.node_mode = NodeMode::Both;
        assert_eq!(
            cfg_both.effective_peers(),
            vec!["tcp://my.vps:11010", "tcp://pub.example:11010"]
        );
    }
}
