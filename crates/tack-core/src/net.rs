//! Guarded HTTP: a client that will not be talked into reaching inside the
//! user's network.
//!
//! The `web_fetch` tool fetches whatever URL the model gives it, and the
//! model reads untrusted text all day. Without a guard, a web page could say
//! "now fetch http://192.168.1.1/admin" and the tool would oblige, from
//! inside the user's network. So unless the profile allows it, this client
//! refuses loopback, private, and link-local addresses.
//!
//! The check is made on the address actually connected to, in three places:
//!
//! - a URL that contains an IP address is checked before the request;
//! - a host name is checked when it is resolved, by a resolver that drops the
//!   whole answer if any address in it is not public (this is what defeats a
//!   name that resolves to `127.0.0.1`);
//! - every redirect is checked the same way before it is followed.

use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;
use reqwest::{Client, Url};

/// The most redirects one fetch follows.
const MAX_REDIRECTS: usize = 5;

/// True if `address` is on the public internet: not loopback, private,
/// link-local, or otherwise special.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            // `::ffff:a.b.c.d` reaches the IPv4 address inside it.
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(v6),
        },
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    !(address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || address.is_multicast()
        || address.is_documentation()
        // 0.0.0.0/8 ("this network").
        || first == 0
        // 100.64.0.0/10, shared between a provider and its customers.
        || (first == 100 && (64..128).contains(&second)))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    !(address.is_loopback()
        || address.is_unspecified()
        || address.is_multicast()
        // fc00::/7, the IPv6 private range.
        || address.is_unique_local()
        // fe80::/10.
        || address.is_unicast_link_local())
}

/// Checks a URL before it is requested: it must be http or https, and if its
/// host is an IP address, that address must be allowed. A host *name* passes
/// here and is checked when it is resolved.
pub fn check_url(url: &Url, allow_private: bool) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!(
            "only http and https URLs can be fetched, not `{}:`",
            url.scheme()
        ));
    }
    let Some(host) = url.host_str() else {
        return Err("the URL has no host".to_string());
    };
    // The URL parser has already put every way of writing an IPv4 address
    // (decimal, hexadecimal, octal) into the usual form. IPv6 addresses are
    // in square brackets.
    let literal = host.trim_start_matches('[').trim_end_matches(']');
    let Ok(address) = literal.parse::<IpAddr>() else {
        return Ok(());
    };
    if allow_private || is_public(address) {
        Ok(())
    } else {
        Err(not_public(&address.to_string(), address))
    }
}

fn not_public(host: &str, address: IpAddr) -> String {
    let leads_to = if host == address.to_string() {
        String::new()
    } else {
        format!(" (it resolves to {address})")
    };
    format!(
        "`{host}`{leads_to} is not a public internet address. Loopback, private, and \
         link-local addresses are refused unless the profile sets \
         `web.allow_private_addresses = true`"
    )
}

/// Resolves host names with the system resolver, and refuses an answer that
/// contains an address that is not public.
struct GuardedResolver {
    allow_private: bool,
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        Box::pin(async move {
            let host = name.as_str().to_string();
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if !allow_private
                && let Some(private) = found.iter().find(|address| !is_public(address.ip()))
            {
                return Err(not_public(&host, private.ip()).into());
            }
            let addresses: Addrs = Box::new(found.into_iter());
            Ok(addresses)
        })
    }
}

/// An HTTP client for fetching URLs the model chose.
pub fn guarded_client(allow_private: bool, timeout: Duration) -> reqwest::Result<Client> {
    let redirects = Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(format!("more than {MAX_REDIRECTS} redirects"));
        }
        match check_url(attempt.url(), allow_private) {
            Ok(()) => attempt.follow(),
            Err(reason) => attempt.error(format!("a redirect was refused: {reason}")),
        }
    });
    Client::builder()
        .timeout(timeout)
        .redirect(redirects)
        .dns_resolver(Arc::new(GuardedResolver { allow_private }))
        .user_agent(concat!("tack/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// An error and everything that caused it, as one line. An HTTP client error
/// alone often says only "error sending request"; the cause is what matters.
pub fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:192.168.0.1",
        ] {
            let address: IpAddr = private.parse().unwrap();
            assert!(!is_public(address), "{private} should not be public");
        }
        for public in [
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700:4700::1111",
            "100.128.0.1",
        ] {
            let address: IpAddr = public.parse().unwrap();
            assert!(is_public(address), "{public} should be public");
        }
    }

    #[test]
    fn checks_urls() {
        let check = |url: &str, allow_private| check_url(&Url::parse(url).unwrap(), allow_private);

        assert!(check("https://example.com/page", false).is_ok());
        assert!(check("http://1.1.1.1/", false).is_ok());
        assert!(check("http://127.0.0.1:8080/", true).is_ok());

        for refused in [
            "http://127.0.0.1:8080/",
            "http://[::1]/",
            "http://192.168.1.1/admin",
            "http://169.254.169.254/latest/meta-data/",
            // Other ways of writing 127.0.0.1, which the URL parser decodes.
            "http://2130706433/",
            "http://0x7f.0.0.1/",
        ] {
            let reason = check(refused, false).unwrap_err();
            assert!(
                reason.contains("not a public internet address"),
                "{refused}: {reason}"
            );
        }
        let reason = check("file:///etc/passwd", false).unwrap_err();
        assert!(reason.contains("only http and https"), "{reason}");
    }
}
