//! Where a service listens. Outside of a container only this machine reaches it:
//! nobody else should, and Windows would ask for every program that listens on all
//! addresses. The images set `LISTEN_ADDRESS=0.0.0.0`, because a container is
//! reached from outside of itself.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

const SETTING: &str = "LISTEN_ADDRESS";

/// The address for a port of this service, the one for metrics as well.
pub fn listen_address(port: u16) -> Result<SocketAddr, String> {
    listen_address_from(std::env::var(SETTING).ok().as_deref(), port)
}

/// [`listen_address`] for a service that has read `LISTEN_ADDRESS` itself.
pub fn listen_address_from(setting: Option<&str>, port: u16) -> Result<SocketAddr, String> {
    let ip = match setting.map(str::trim) {
        None | Some("") => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(ip) => ip
            .parse()
            .map_err(|_| format!("{SETTING} must be an IP address, such as 127.0.0.1"))?,
    };
    Ok(SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::listen_address_from;

    #[test]
    fn a_service_listens_on_this_machine_unless_told_otherwise() {
        let address = |setting| listen_address_from(setting, 8080).map(|to| to.to_string());
        for nothing in [None, Some(""), Some("  ")] {
            assert_eq!(address(nothing).unwrap(), "127.0.0.1:8080");
        }
        assert_eq!(address(Some(" 10.1.2.3 ")).unwrap(), "10.1.2.3:8080");
        assert_eq!(address(Some("::1")).unwrap(), "[::1]:8080");
        for wrong in ["localhost", "127.0.0.1:80", "*"] {
            assert!(address(Some(wrong)).is_err(), "{wrong}");
        }
    }
}
