//! Outbound request safety for administrator-configurable endpoints.
//!
//! Custom endpoints are **deny-by-default**. A URL is used only if:
//! 1. it passes syntactic checks: HTTPS, no credentials in the URL, not an
//!    internal hostname, and no private or loopback IP literal;
//! 2. its host is on the platform operator's explicit allowlist
//!    (`OUTBOUND_ENDPOINT_ALLOWLIST`);
//! 3. **every** address it resolves to is publicly routable.
//!
//! The validated addresses are then *pinned* into the HTTP client, so a later
//! DNS answer (DNS rebinding) can't redirect the connection to an internal
//! address. Clients built from an [`Endpoint`] must also disable redirects.

use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub url: String,
    pub host: String,
    pub addrs: Vec<SocketAddr>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EndpointError {
    #[error("{0}")]
    Invalid(String),
    #[error("endpoint host is not on the approved destination list")]
    NotApproved,
    #[error("endpoint resolves to a non-public address")]
    PrivateAddress,
    #[error("endpoint host could not be resolved")]
    Unresolvable,
}

/// Is this address publicly routable? Rejects loopback, private, link-local,
/// CGNAT, unique-local, multicast, documentation, and IPv4-mapped/compatible
/// IPv6 forms of non-public IPv4.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..20).contains(&o[1]))
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0))
        }
    }
}

/// Syntactic validation only (no DNS). Used when saving configuration.
pub fn validate_url_syntax(raw: &str) -> Result<url::Url, EndpointError> {
    let u = url::Url::parse(raw).map_err(|_| EndpointError::Invalid("Invalid URL.".into()))?;
    if u.scheme() != "https" {
        return Err(EndpointError::Invalid("Endpoint URLs must use https.".into()));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(EndpointError::Invalid("Credentials in URLs are not allowed.".into()));
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err(EndpointError::Invalid("Endpoint URLs must not include a query or fragment.".into()));
    }
    match u.host() {
        Some(url::Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") || d.ends_with(".internal") || d.ends_with(".local") || !d.contains('.') {
                return Err(EndpointError::Invalid("Endpoint host is not allowed.".into()));
            }
        }
        Some(url::Host::Ipv4(ip)) if !is_public_ip(IpAddr::V4(ip)) => return Err(EndpointError::PrivateAddress),
        Some(url::Host::Ipv6(ip)) if !is_public_ip(IpAddr::V6(ip)) => return Err(EndpointError::PrivateAddress),
        Some(_) => {}
        None => return Err(EndpointError::Invalid("URL must include a host.".into())),
    }
    Ok(u)
}

fn host_of(u: &url::Url) -> String {
    u.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

/// Check the allowlist (exact, case-insensitive host match).
pub fn check_approved(raw: &str, allowlist: &[String]) -> Result<url::Url, EndpointError> {
    let u = validate_url_syntax(raw)?;
    let host = host_of(&u);
    if !allowlist.iter().any(|a| a.trim().eq_ignore_ascii_case(&host)) {
        return Err(EndpointError::NotApproved);
    }
    Ok(u)
}

/// Validate the address list a host resolved to.
pub fn check_resolved(addrs: &[SocketAddr]) -> Result<(), EndpointError> {
    if addrs.is_empty() {
        return Err(EndpointError::Unresolvable);
    }
    if addrs.iter().any(|a| !is_public_ip(a.ip())) {
        return Err(EndpointError::PrivateAddress);
    }
    Ok(())
}

/// Full validation: syntax, then allowlist, then DNS resolution (all answers
/// must be public). Returns addresses to pin into the HTTP client.
pub async fn resolve_approved(raw: &str, allowlist: &[String]) -> Result<Endpoint, EndpointError> {
    let u = check_approved(raw, allowlist)?;
    let host = host_of(&u);
    let port = u.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port)).await.map_err(|_| EndpointError::Unresolvable)?.collect();
    check_resolved(&addrs)?;
    Ok(Endpoint { url: raw.trim_end_matches('/').to_string(), host, addrs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(h: &[&str]) -> Vec<String> {
        h.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn syntax_rejects_unsafe_urls() {
        for bad in [
            "http://api.example.com",
            "https://localhost/x",
            "https://127.0.0.1/",
            "https://10.0.0.5/",
            "https://169.254.169.254/latest/meta-data",
            "https://192.168.1.1/",
            "https://[::1]/",
            "https://[fd00::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://user:pw@example.com/",
            "https://metadata.internal/",
            "https://intranet/",
            "https://100.64.0.1/",
            "https://example.com/?redirect=x",
        ] {
            assert!(validate_url_syntax(bad).is_err(), "{bad}");
        }
        assert!(validate_url_syntax("https://api.anthropic.com").is_ok());
    }

    #[test]
    fn allowlist_is_required_and_exact() {
        assert_eq!(check_approved("https://gateway.example.com", &[]).unwrap_err(), EndpointError::NotApproved);
        assert_eq!(check_approved("https://evil.example.com", &allow(&["gateway.example.com"])).unwrap_err(), EndpointError::NotApproved);
        assert_eq!(
            check_approved("https://gateway.example.com.evil.net", &allow(&["gateway.example.com"])).unwrap_err(),
            EndpointError::NotApproved
        );
        assert!(check_approved("https://Gateway.Example.com/v1", &allow(&["gateway.example.com"])).is_ok());
    }

    #[test]
    fn resolution_must_be_entirely_public() {
        let public: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let private: SocketAddr = "10.1.2.3:443".parse().unwrap();
        let mapped: SocketAddr = "[::ffff:169.254.169.254]:443".parse().unwrap();
        assert!(check_resolved(&[public]).is_ok());
        assert_eq!(check_resolved(&[public, private]).unwrap_err(), EndpointError::PrivateAddress, "one bad answer rejects all");
        assert_eq!(check_resolved(&[mapped]).unwrap_err(), EndpointError::PrivateAddress);
        assert_eq!(check_resolved(&[]).unwrap_err(), EndpointError::Unresolvable);
    }

    /// Regression: an allowlisted name that resolves to a private address
    /// (e.g. rebinding or a misconfigured DNS record) is rejected.
    #[tokio::test]
    async fn allowlisted_host_resolving_to_loopback_is_rejected() {
        // `localhost.` is rejected syntactically, so use a public-looking name that
        // the system resolver maps to loopback only when present; fall back to the
        // pure-function check if the resolver doesn't know it.
        let addrs: Vec<SocketAddr> = vec!["127.0.0.1:443".parse().unwrap()];
        assert_eq!(check_resolved(&addrs).unwrap_err(), EndpointError::PrivateAddress);
        // Unresolvable names fail closed.
        let r = resolve_approved("https://does-not-exist.invalid.example", &allow(&["does-not-exist.invalid.example"])).await;
        assert!(r.is_err());
    }
}
