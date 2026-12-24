//! Addresses other people chose: the radio directory lets anyone add a station, with any address for its stream, its
//! logo and its website. Those lead to the internet only, never to this computer or the network it's in.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::LazyLock;

/// Asks only computers on the internet. The address is checked where the connection is made, so a name or a redirect that
/// leads inside is refused too.
pub static OUTSIDE: LazyLock<ureq::Agent> = LazyLock::new(|| ureq::AgentBuilder::new().resolver(resolve).build());

/// A web address: ffmpeg would open a file or a device just as well.
pub fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn resolve(host: &str) -> std::io::Result<Vec<SocketAddr>> {
    let found: Vec<_> = std::net::ToSocketAddrs::to_socket_addrs(host)?.filter(|a| is_public(a.ip())).collect();
    if found.is_empty() { Err(std::io::Error::other("not an address on the internet")) } else { Ok(found) }
}

/// Not this computer, its network or a private one. 198.18.0.0/15 is let through: some VPN apps answer every name with it.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            let shared = a == 100 && (64..128).contains(&b);
            !(a == 0 || a >= 224 || shared || v4.is_loopback() || v4.is_private() || v4.is_link_local())
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            let v4 = |high: u16, low: u16| is_public(Ipv4Addr::from((high as u32) << 16 | low as u32).into());
            match s {
                // an IPv4 address in IPv6 clothes: mapped, compatible (with :: and ::1), translated and 6to4
                [0, 0, 0, 0, 0, 0 | 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => v4(high, low),
                [0x2002, high, low, ..] => v4(high, low),
                // of the rest only 2000::/3 is the internet
                _ => s[0] & 0xe000 == 0x2000,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_internet_is_outside() {
        for inside in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.1.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "::ffff:192.168.1.1",
            "64:ff9b::10.0.0.1",
            "2002:c0a8:101::1",
        ] {
            assert!(!is_public(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["1.1.1.1", "172.32.0.1", "100.128.0.1", "198.18.0.5", "2606:4700:4700::1111", "::ffff:1.1.1.1", "64:ff9b::1.1.1.1"] {
            assert!(is_public(outside.parse().unwrap()), "{outside}");
        }
    }

    #[test]
    fn nothing_inside_is_asked() {
        let here = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        here.set_nonblocking(true).unwrap();
        let port = here.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]"] {
            assert!(OUTSIDE.get(&format!("http://{host}:{port}/")).call().is_err());
        }
        assert!(here.accept().is_err(), "nobody came");
    }

    #[test]
    fn web_addresses() {
        assert!(is_web("https://radio.example/live") && is_web("http://radio.example:8000/"));
        for other in ["file:///etc/passwd", "concat:a|b", "data:audio/mp3;base64,", "/etc/passwd", "httpx://a", ""] {
            assert!(!is_web(other), "{other}");
        }
    }
}
