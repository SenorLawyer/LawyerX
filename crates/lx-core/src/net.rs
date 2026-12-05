//! The proxy every web request goes through (ShareX's ProxyInfo / HelpersOptions.CurrentProxy):
//! set by the app from Application settings > Proxy.

use std::sync::RwLock;

static PROXY: RwLock<Option<String>> = RwLock::new(None);

/// The proxy as a URL ("http://user:password@host:port"), or None for a direct connection.
pub fn set_proxy(url: Option<String>) {
    if let Ok(mut p) = PROXY.write() {
        *p = url;
    }
}

/// For an agent's configuration: on Windows, its own TLS and certificate store (as ShareX, through
/// .NET); elsewhere rustls with the Mozilla roots.
pub fn tls() -> ureq::tls::TlsConfig {
    let b = ureq::tls::TlsConfig::builder();
    #[cfg(windows)]
    let b = b.provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier);
    b.build()
}

/// For an agent's configuration: the proxy, or none (not even one from the environment).
pub fn proxy() -> Option<ureq::Proxy> {
    let url = PROXY.read().ok()?.clone()?;
    match ureq::Proxy::new(&url) {
        Ok(p) => Some(p),
        Err(e) => {
            log::warn!("the proxy setting is not usable: {e}");
            None
        }
    }
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// ProxyInfo.GetWebProxy as a URL: `host` may be "host" or "host:port" (a system proxy);
/// a port of 0 keeps the one in `host`. Credentials only when a user name is given.
pub fn proxy_url(host: &str, port: u16, user: &str, password: &str) -> Option<String> {
    let host = host.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/');
    if host.is_empty() {
        return None;
    }
    let addr = if port > 0 && !host.contains(':') { format!("{host}:{port}") } else { host.to_string() };
    let auth = if user.is_empty() { String::new() } else { format!("{}:{}@", encode(user), encode(password)) };
    Some(format!("http://{auth}{addr}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_urls_carry_the_port_and_escaped_credentials() {
        assert_eq!(proxy_url("proxy.local", 8080, "", "").as_deref(), Some("http://proxy.local:8080"));
        assert_eq!(proxy_url("10.0.0.1:3128", 0, "me", "p@ss:w").as_deref(), Some("http://me:p%40ss%3Aw@10.0.0.1:3128"));
        assert_eq!(proxy_url("  ", 80, "", ""), None);
        assert!(ureq::Proxy::new(&proxy_url("proxy.local", 8080, "a b", "c").unwrap()).is_ok());
    }
}
