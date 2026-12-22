//! What the list of sessions says about where a session is (IDN-015): enough to
//! recognise one's own, and no more.

use std::net::IpAddr;

/// "Firefox on Windows". `None` when the header names no browser and no system
/// that is known. Nothing of the header itself is ever in the answer.
pub fn describe_device(user_agent: &str) -> Option<String> {
    let has = |part: &str| user_agent.contains(part);
    let first = |known: &[(&str, &'static str)]| {
        known
            .iter()
            .find(|(part, _)| has(part))
            .map(|(_, name)| *name)
    };
    // The others also call themselves Chrome, and all of them Safari.
    let browser = first(&[
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("SamsungBrowser/", "Samsung Internet"),
        ("Vivaldi/", "Vivaldi"),
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("CriOS/", "Chrome"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let system = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("CrOS", "ChromeOS"),
        ("Macintosh", "Mac"),
        ("Linux", "Linux"),
    ]);
    match (browser, system) {
        (Some(browser), Some(system)) => Some(format!("{browser} on {system}")),
        (known, None) | (None, known) => known.map(str::to_string),
    }
}

/// The network of an address: /24, or /48 for IPv6, which is what a provider
/// gives to one customer or place. Many people share it.
pub fn coarse_address(address: IpAddr) -> String {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        IpAddr::V6(address) => {
            let [a, b, c, ..] = address.segments();
            let network = std::net::Ipv6Addr::new(a, b, c, 0, 0, 0, 0, 0);
            format!("{network}/48")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_have_short_names() {
        for (header, name) in [
            ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Safari/537.36 Edg/138.0.0.0", Some("Edge on Windows")),
            ("Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/138.0.0.0 Mobile Safari/537.36", Some("Chrome on Android")),
            ("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15", Some("Safari on Mac")),
            ("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0", Some("Firefox on Linux")),
            ("Something (Windows)", Some("Windows")),
            ("curl/8.0 <script>", None),
            ("", None),
        ] {
            assert_eq!(describe_device(header).as_deref(), name, "{header}");
        }
    }

    #[test]
    fn addresses_become_networks() {
        for (address, network) in [
            ("203.0.113.77", "203.0.113.0/24"),
            ("::ffff:203.0.113.77", "203.0.113.0/24"),
            ("2001:db8:12:34:56:78:9a:bc", "2001:db8:12::/48"),
            ("::1", "::/48"),
            (
                "2001:1db8:1234:ffff:ffff:ffff:ffff:ffff",
                "2001:1db8:1234::/48",
            ),
        ] {
            assert_eq!(coarse_address(address.parse().unwrap()), network);
        }
    }
}
