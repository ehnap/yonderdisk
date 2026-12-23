//! NIC addresses for the "发给对方" card.
//!
//! A public address is a global unicast actually bound to this machine.
//! Private and link-local addresses are listed as 局域网. Carrier-grade NAT
//! (`100.64/10`) is neither: it is not a public address, and it is not a
//! LAN address the other computer can rely on.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Public,
    Lan,
}

pub fn classify(ip: IpAddr) -> Option<Class> {
    match ip {
        IpAddr::V4(ip) => classify_v4(ip),
        IpAddr::V6(ip) => classify_v6(ip),
    }
}

fn classify_v4(ip: Ipv4Addr) -> Option<Class> {
    let [a, b, _, _] = ip.octets();
    if ip.is_unspecified() || ip.is_loopback() || ip.is_broadcast() || ip.is_multicast() {
        return None;
    }
    if a == 0 || a == 127 {
        return None;
    }
    // Link-local, RFC1918, and only those, are LAN. CGNAT is excluded.
    if a == 169 && b == 254 {
        return Some(Class::Lan);
    }
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return Some(Class::Lan);
    }
    if a == 100 && (64..=127).contains(&b) {
        return None;
    }
    Some(Class::Public)
}

fn classify_v6(ip: Ipv6Addr) -> Option<Class> {
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return None;
    }
    // IPv4-mapped addresses are already represented by their IPv4 form.
    if ip.to_ipv4_mapped().is_some() {
        return None;
    }
    if ip.is_unicast_link_local() {
        return Some(Class::Lan);
    }
    let [a, b, _, _, _, _, _, _] = ip.segments();
    // Unique local fc00::/7, and the deprecated site-local fec0::/10.
    if (a & 0xfe00) == 0xfc00 || (a & 0xffc0) == 0xfec0 {
        return Some(Class::Lan);
    }
    // Documentation prefix 2001:db8::/32 is not a usable public address.
    if a == 0x2001 && b == 0x0db8 {
        return None;
    }
    Some(Class::Public)
}

pub fn format_endpoint(ip: IpAddr, scope: u32, port: u16) -> String {
    match ip {
        IpAddr::V4(ip) => format!("{ip}:{port}"),
        IpAddr::V6(ip) if ip.is_unicast_link_local() && scope != 0 => {
            format!("[{ip}%{scope}]:{port}")
        }
        IpAddr::V6(ip) => format!("[{ip}]:{port}"),
    }
}

pub struct AddressLists {
    pub public: Vec<String>,
    pub lan: Vec<String>,
}

pub fn local_addresses(port: u16) -> AddressLists {
    let mut public = Vec::new();
    let mut lan = Vec::new();
    for (ip, scope) in nic_addresses() {
        let line = format_endpoint(ip, scope, port);
        match classify(ip) {
            Some(Class::Public) => public.push(line),
            Some(Class::Lan) => lan.push(line),
            None => {}
        }
    }
    public.sort_by_key(|line| line.starts_with('['));
    lan.sort_by_key(|line| line.starts_with('['));
    public.dedup();
    lan.dedup();
    AddressLists { public, lan }
}

fn nic_addresses() -> Vec<(IpAddr, u32)> {
    use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_UNICAST_ADDRESS_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, TUNNEL_TYPE_NONE};
    use windows::Win32::Networking::WinSock::{
        IpDadStateDeprecated, IpDadStatePreferred, AF_INET, AF_INET6,
    };

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    let mut buf = vec![0u8; size as usize];
    let rc = loop {
        let rc = unsafe {
            GetAdaptersAddresses(0, flags, None, Some(buf.as_mut_ptr().cast()), &mut size)
        };
        if rc == ERROR_BUFFER_OVERFLOW.0 {
            buf.resize(size as usize, 0);
            continue;
        }
        break rc;
    };
    if rc != 0 {
        return Vec::new();
    }

    let mut found = Vec::new();
    let mut cursor = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !cursor.is_null() {
        let adapter = unsafe { &*cursor };
        let usable = adapter.OperStatus == IfOperStatusUp
            && adapter.IfType != 24
            && adapter.TunnelType == TUNNEL_TYPE_NONE;
        if usable {
            let mut unicast = adapter.FirstUnicastAddress as *const IP_ADAPTER_UNICAST_ADDRESS_LH;
            while !unicast.is_null() {
                let row = unsafe { &*unicast };
                let dad_ok =
                    row.DadState == IpDadStatePreferred || row.DadState == IpDadStateDeprecated;
                if dad_ok {
                    if let Some(ip) = read_sockaddr(row, AF_INET, AF_INET6) {
                        let scope = if ip.is_ipv6() { adapter.Ipv6IfIndex } else { 0 };
                        found.push((ip, scope));
                    }
                }
                unicast = row.Next;
            }
        }
        cursor = adapter.Next;
    }
    found
}

fn read_sockaddr(
    row: &windows::Win32::NetworkManagement::IpHelper::IP_ADAPTER_UNICAST_ADDRESS_LH,
    v4: windows::Win32::Networking::WinSock::ADDRESS_FAMILY,
    v6: windows::Win32::Networking::WinSock::ADDRESS_FAMILY,
) -> Option<IpAddr> {
    use windows::Win32::Networking::WinSock::{SOCKADDR_IN, SOCKADDR_IN6};

    let address = row.Address;
    if address.lpSockaddr.is_null() {
        return None;
    }
    let family = unsafe { (*address.lpSockaddr).sa_family };
    if family == v4 {
        let sock = unsafe { &*(address.lpSockaddr as *const SOCKADDR_IN) };
        let bytes = unsafe { sock.sin_addr.S_un.S_un_b };
        return Some(IpAddr::V4(Ipv4Addr::new(
            bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4,
        )));
    }
    if family == v6 {
        let sock = unsafe { &*(address.lpSockaddr as *const SOCKADDR_IN6) };
        let bytes = unsafe { sock.sin6_addr.u.Byte };
        return Some(IpAddr::V6(Ipv6Addr::from(bytes)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_and_lan_follow_the_window_rules() {
        assert_eq!(classify("8.8.8.8".parse().unwrap()), Some(Class::Public));
        assert_eq!(classify("172.32.0.1".parse().unwrap()), Some(Class::Public));
        assert_eq!(classify("192.168.1.20".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("10.1.2.3".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("172.16.5.5".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("172.31.255.1".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("169.254.1.1".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("100.64.1.1".parse().unwrap()), None);
        assert_eq!(classify("100.127.0.1".parse().unwrap()), None);
        assert_eq!(classify("127.0.0.1".parse().unwrap()), None);
        assert_eq!(classify("0.0.0.0".parse().unwrap()), None);

        assert_eq!(
            classify("2001:4860:4860::8888".parse().unwrap()),
            Some(Class::Public)
        );
        assert_eq!(classify("fe80::1".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("fd12::1".parse().unwrap()), Some(Class::Lan));
        assert_eq!(classify("::1".parse().unwrap()), None);
        assert_eq!(classify("2001:db8::1".parse().unwrap()), None);
    }

    #[test]
    fn endpoints_include_the_port() {
        let v4: IpAddr = "192.168.1.20".parse().unwrap();
        assert_eq!(format_endpoint(v4, 0, 18765), "192.168.1.20:18765");
        let v6: IpAddr = "2001:4860:4860::8888".parse().unwrap();
        assert_eq!(
            format_endpoint(v6, 0, 18765),
            "[2001:4860:4860::8888]:18765"
        );
        let link: IpAddr = "fe80::1".parse().unwrap();
        assert_eq!(format_endpoint(link, 12, 18765), "[fe80::1%12]:18765");
    }
}
