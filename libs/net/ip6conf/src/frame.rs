//! The Ethernet frames of router discovery and DHCPv6.

use alloc::vec::Vec;
use core::net::Ipv6Addr;

use super::MOST_DNS;

const ICMP: u8 = 58;
const UDP: u8 = 17;
/// Router and neighbor discovery is not forwarded: a frame with less came from elsewhere.
const HOPS: u8 = 255;
const CLIENT: u16 = 546;
const SERVER: u16 = 547;
const ALL_NODES: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1);
const ALL_ROUTERS: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 2);
const ALL_SERVERS: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 1, 2);
/// Most prefixes that are read of one advertisement.
const MOST_READ: usize = 16;

pub(crate) struct PrefixInfo {
    pub addr: Ipv6Addr,
    pub len: u8,
    pub on_link: bool,
    /// Addresses can be made from it.
    pub auto: bool,
    pub preferred: u32,
    pub valid: u32,
}

/// A router advertisement.
pub(crate) struct Advert {
    pub from: Ipv6Addr,
    pub managed: bool,
    pub other: bool,
    pub preference: i8,
    pub lifetime: u16,
    pub prefixes: Vec<PrefixInfo>,
    pub dns: Vec<(Ipv6Addr, u32)>,
}

pub(crate) enum Input<'a> {
    Advert(Advert),
    /// A message from a DHCPv6 server.
    Dhcp(&'a [u8]),
    /// One of these, but damaged or not from where it should be.
    Bad,
    Other,
}

pub(crate) fn addr(b: &[u8]) -> Option<Ipv6Addr> {
    Some(Ipv6Addr::from(<[u8; 16]>::try_from(b.get(..16)?).ok()?))
}

pub(crate) fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The internet checksum over the addresses and the data; 0 if the one in it is right.
fn checksum(from: Ipv6Addr, to: Ipv6Addr, kind: u8, data: &[u8]) -> u16 {
    let words = |b: &[u8]| b.chunks(2).map(|c| u32::from(c[0]) << 8 | u32::from(c.get(1).copied().unwrap_or(0))).sum::<u32>();
    let mut sum = words(&from.octets()) + words(&to.octets()) + data.len() as u32 + u32::from(kind) + words(data);
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

pub(crate) fn read(frame: &[u8], own: Ipv6Addr) -> Input<'_> {
    let parts = || {
        let ip = frame.get(14..).filter(|_| frame[12..14] == [0x86, 0xdd])?;
        let head = ip.get(..40).filter(|h| h[0] >> 4 == 6)?;
        // Short frames are filled up on the cable.
        let data = ip[40..].get(..usize::from(u16_at(head, 4)?))?;
        Some((head[6], head[7], addr(&head[8..])?, addr(&head[24..])?, data))
    };
    let Some((kind, hops, from, to, data)) = parts() else { return Input::Other };
    let good = || checksum(from, to, kind, data) == 0;
    match (kind, data) {
        (ICMP, [134, ..]) => {
            let ok = hops == HOPS && good() && from.is_unicast_link_local() && (to == ALL_NODES || to == own);
            advert(from, data).filter(|_| ok).map_or(Input::Bad, Input::Advert)
        }
        (UDP, &[_, _, p, q, ..]) if to == own && u16::from_be_bytes([p, q]) == CLIENT => {
            // Nobody beyond this cable can send to a link-local address.
            let len = u16_at(data, 4).map_or(0, usize::from);
            let ok = len == data.len() && u16_at(data, 6) != Some(0) && good();
            data.get(8..).filter(|_| ok).map_or(Input::Bad, Input::Dhcp)
        }
        _ => Input::Other,
    }
}

fn advert(from: Ipv6Addr, m: &[u8]) -> Option<Advert> {
    if m.len() < 16 || m[1] != 0 {
        return None;
    }
    let preference = match m[5] >> 3 & 3 {
        1 => 1,
        3 => -1,
        _ => 0,
    };
    let lifetime = u16_at(m, 6)?;
    let mut a = Advert { from, managed: m[5] & 0x80 != 0, other: m[5] & 0x40 != 0, preference, lifetime, prefixes: Vec::new(), dns: Vec::new() };
    let mut rest = &m[16..];
    while !rest.is_empty() {
        let len = usize::from(*rest.get(1)?) * 8;
        let o = rest.get(..len).filter(|o| !o.is_empty())?;
        rest = &rest[len..];
        match o[0] {
            3 if len == 32 && a.prefixes.len() < MOST_READ => a.prefixes.push(PrefixInfo {
                len: o[2],
                on_link: o[3] & 0x80 != 0,
                auto: o[3] & 0x40 != 0,
                valid: u32_at(o, 4)?,
                preferred: u32_at(o, 8)?,
                addr: addr(&o[16..])?,
            }),
            25 if len >= 24 => {
                let secs = u32_at(o, 4)?;
                let servers = o[8..].as_chunks::<16>().0.iter().map(|a| Ipv6Addr::from(*a)).filter(|d| is_server(*d));
                let room = MOST_DNS.saturating_sub(a.dns.len());
                a.dns.extend(servers.take(room).map(|d| (d, secs)));
            }
            _ => {}
        }
    }
    Some(a)
}

/// Whether a name server can have this address.
pub(crate) fn is_server(a: Ipv6Addr) -> bool {
    a.is_unicast_link_local() || super::usable(a)
}

/// A frame to a group, with the checksum at `sum` of the data.
fn write(mac: [u8; 6], from: Ipv6Addr, to: Ipv6Addr, kind: u8, hops: u8, mut data: Vec<u8>, sum: usize) -> Vec<u8> {
    let c = checksum(from, to, kind, &data);
    // Zero would mean that there is none.
    data[sum..sum + 2].copy_from_slice(&(if c == 0 { 0xffff } else { c }).to_be_bytes());
    let mut f = Vec::with_capacity(54 + data.len());
    f.extend([0x33, 0x33]);
    f.extend(&to.octets()[12..]);
    f.extend(mac);
    f.extend([0x86, 0xdd, 0x60, 0, 0, 0]);
    f.extend((data.len() as u16).to_be_bytes());
    f.extend([kind, hops]);
    f.extend(from.octets());
    f.extend(to.octets());
    f.extend(data);
    f
}

/// Asks the routers to advertise themselves now.
pub(crate) fn solicitation(mac: [u8; 6], from: Ipv6Addr) -> Vec<u8> {
    let mut m = Vec::from([133, 0, 0, 0, 0, 0, 0, 0, 1, 1]);
    m.extend(mac);
    write(mac, from, ALL_ROUTERS, ICMP, HOPS, m, 2)
}

pub(crate) fn to_dhcp_servers(mac: [u8; 6], from: Ipv6Addr, message: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(8 + message.len());
    m.extend(CLIENT.to_be_bytes());
    m.extend(SERVER.to_be_bytes());
    m.extend((8 + message.len() as u16).to_be_bytes());
    m.extend([0, 0]);
    m.extend(message);
    write(mac, from, ALL_SERVERS, UDP, 64, m, 6)
}
