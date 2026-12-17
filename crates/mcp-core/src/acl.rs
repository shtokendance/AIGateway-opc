use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use ipnet::IpNet;
use url::Url;

use crate::error::CoreError;

/// SSRF protection matching `unla/internal/core/internal_network.go`.
/// Supports IP literals, hostnames, and CIDR prefixes in `allowlist`,
/// and performs DNS resolution to block DNS-rebinding into internal networks.
#[derive(Debug, Clone, Default)]
pub struct InternalNetworkAcl {
    pub enabled: bool,
    pub allowlist: Vec<String>,
}

impl InternalNetworkAcl {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            allowlist: Vec::new(),
        }
    }

    fn allows_host(&self, host: &str) -> bool {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        self.allowlist.iter().any(|entry| {
            entry
                .trim()
                .trim_end_matches('.')
                .eq_ignore_ascii_case(&normalized)
        })
    }

    fn allows_ip(&self, ip: IpAddr) -> bool {
        let canonical = canonical_ip(ip);
        for entry in &self.allowlist {
            let trimmed = entry.trim();
            if let Ok(net) = trimmed.parse::<IpNet>() {
                if net.contains(&canonical) {
                    return true;
                }
            } else if let Ok(allowed_ip) = trimmed.parse::<IpAddr>()
                && canonical_ip(allowed_ip) == canonical
            {
                return true;
            }
        }
        false
    }

    pub fn check_url(&self, raw_url: &str) -> Result<(), CoreError> {
        if !self.enabled {
            return Ok(());
        }
        let parsed = Url::parse(raw_url).map_err(|e| CoreError::BadRequest(format!("invalid url: {e}")))?;
        let Some(host) = parsed.host_str() else {
            return Err(CoreError::BadRequest("url missing host".into()));
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if self.allows_host(host) {
            return Ok(());
        }
        if host.eq_ignore_ascii_case("localhost") || host.ends_with(".local") {
            return Err(CoreError::ForbiddenAcl(format!("host '{host}' is internal")));
        }
        if let Ok(ip) = host.parse::<IpAddr>()
            && !self.allows_ip(ip)
            && is_internal_ip(ip)
        {
            return Err(CoreError::ForbiddenAcl(format!("ip '{ip}' is internal")));
        }
        Ok(())
    }

    /// Async check that resolves DNS, rejects any resolved internal IP not in allowlist,
    /// and returns `Some((host, first_validated_addr))` when DNS resolution was performed
    /// so callers can pin the connection against DNS-rebinding TOCTOU attacks
    /// (aligned with `unla/internal/core/internal_network.go:validateToolEndpoint`).
    pub async fn resolve_and_check_async(
        &self,
        raw_url: &str,
    ) -> Result<Option<(String, SocketAddr)>, CoreError> {
        self.check_url(raw_url)?;
        if !self.enabled {
            return Ok(None);
        }
        let parsed = Url::parse(raw_url).map_err(|e| CoreError::BadRequest(format!("invalid url: {e}")))?;
        let Some(raw_host) = parsed.host_str() else {
            return Err(CoreError::BadRequest("url missing host".into()));
        };
        let host = raw_host.trim_start_matches('[').trim_end_matches(']');
        if self.allows_host(host) || host.parse::<IpAddr>().is_ok() {
            return Ok(None);
        }
        let port = parsed.port_or_known_default().unwrap_or(80);
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| CoreError::Upstream(format!("dns lookup failed for '{host}': {e}")))?
            .collect();
        if addrs.is_empty() {
            return Err(CoreError::Upstream(format!(
                "dns lookup returned no addresses for '{host}'"
            )));
        }
        for addr in &addrs {
            let ip = addr.ip();
            if !self.allows_ip(ip) && is_internal_ip(ip) {
                return Err(CoreError::ForbiddenAcl(format!(
                    "host '{host}' resolved to internal ip '{ip}'"
                )));
            }
        }
        Ok(Some((host.to_string(), addrs[0])))
    }

    /// Async check that also resolves DNS and rejects any resolved internal IP not in allowlist.
    pub async fn check_url_async(&self, raw_url: &str) -> Result<(), CoreError> {
        let _ = self.resolve_and_check_async(raw_url).await?;
        Ok(())
    }
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

fn is_internal_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => is_internal_v4(v4),
        IpAddr::V6(v6) => is_internal_v6(v6),
    }
}

fn is_internal_v4(ip: Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
}

fn is_internal_v6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        || (ip.segments()[0] & 0xffc0) == 0xfe80
}
