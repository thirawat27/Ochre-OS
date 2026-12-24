//! What a machine learns about IPv6 from its network.
//!
//! Routers advertise themselves, prefixes and name servers (RFC 4861, 4191, 8106). A prefix can be
//! one to make an address from (SLAAC, RFC 4862); with the M flag a DHCPv6 server gives one, and
//! with the O flag it only knows the name servers ([`dhcp`], RFC 8415). Everything has a lifetime.
//!
//! [`Conf`] has no socket, clock or thread: it is given the frames that come from the card and the
//! time in milliseconds, and gives back the frames to send. All that comes from the network can be
//! wrong or made to harm: a message is taken as a whole or not at all, and every table is bounded.
//!
//! Not here: looking whether somebody else has an address already (RFC 4862, 5.4).
#![no_std]

extern crate alloc;

mod dhcp;
mod frame;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;
use core::net::Ipv6Addr;

use frame::{Advert, Input, PrefixInfo};

/// Most addresses besides the link-local one: four from prefixes and one from DHCPv6.
pub const MOST_ADDRS: usize = MOST_SLAAC + 1;
const MOST_SLAAC: usize = 4;
const MOST_PREFIXES: usize = 8;
const MOST_ROUTERS: usize = 4;
/// Most name servers of one kind.
const MOST_DNS: usize = 3;

/// "Two hours": nobody can end an address sooner by a forged advertisement (RFC 4862, 5.5.3).
const SHORTEST_S: u32 = 7200;
/// Waits between solicitations: they double (RFC 7559).
const SOLICIT_FIRST_MS: u64 = 4_000;
const SOLICIT_MOST_MS: u64 = 3_600_000;

/// The time `secs` from `now`; the largest number means for ever.
fn after(now: u64, secs: u32) -> u64 {
    if secs == u32::MAX { u64::MAX } else { now.saturating_add(u64::from(secs) * 1000) }
}

/// Whether a machine can have this address, or one with this prefix, from the network.
fn usable(a: Ipv6Addr) -> bool {
    a.segments()[0] != 0 && !a.is_multicast() && !a.is_unicast_link_local()
}

fn mask(len: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(len.min(128))).unwrap_or(0)
}

/// The label of RFC 6724, 2.1. An address and its destination should have the same.
fn label(a: Ipv6Addr) -> u8 {
    match a.segments() {
        [0x2002, ..] => 2,
        [0x2001, 0, ..] => 5,
        [s, ..] if s & 0xfe00 == 0xfc00 => 13,
        [s, ..] if s & 0xffc0 == 0xfec0 => 11,
        _ => 1,
    }
}

struct Router {
    addr: Ipv6Addr,
    until: u64,
    preference: i8,
}

struct Prefix {
    addr: Ipv6Addr,
    len: u8,
    /// Until when machines with this prefix are on the same cable (0: they are not).
    on_link: u64,
    /// The address made from it.
    own: Option<Own>,
    /// Who advertises it.
    from: Vec<Ipv6Addr>,
}

struct Own {
    addr: Ipv6Addr,
    preferred: u64,
    valid: u64,
}

/// An address of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Address {
    pub addr: Ipv6Addr,
    /// How much of it all machines on the cable share; 128 if nobody said.
    pub prefix_len: u8,
    /// From a DHCPv6 server rather than from a prefix.
    pub dhcp: bool,
}

/// See the crate's description.
pub struct Conf {
    mac: [u8; 6],
    link_local: Ipv6Addr,
    /// When to ask for routers, and how long to wait then. None: one has answered.
    solicit: Option<(u64, u64)>,
    routers: Vec<Router>,
    /// The router in use.
    router: Option<Ipv6Addr>,
    prefixes: Vec<Prefix>,
    /// Name servers from routers, and until when.
    dns: Vec<(Ipv6Addr, u64)>,
    dhcp: dhcp::Client,
    changed: bool,
}

impl Conf {
    /// For a card with this address; `rand` gives numbers that nobody can guess.
    pub fn new(mac: [u8; 6], rand: fn() -> u64, now: u64) -> Conf {
        let [a, b, c, d, e, f] = mac;
        let id = u64::from_be_bytes([a ^ 2, b, c, 0xff, 0xfe, d, e, f]);
        Conf {
            mac,
            link_local: Ipv6Addr::from_bits((0xfe80 << 112) | u128::from(id)),
            solicit: Some((now, SOLICIT_FIRST_MS)),
            routers: Vec::new(),
            router: None,
            prefixes: Vec::new(),
            dns: Vec::new(),
            dhcp: dhcp::Client::new(mac, rand),
            changed: false,
        }
    }

    /// The address that a card has without any network, made from its hardware address (EUI-64).
    pub fn link_local(&self) -> Ipv6Addr {
        self.link_local
    }

    /// The card has a cable again, perhaps another one: asks for routers.
    pub fn link_up(&mut self, now: u64) {
        self.solicit = Some((now, SOLICIT_FIRST_MS));
    }

    /// A frame from the card. True if it was meant for this, and nobody else needs to see it.
    pub fn receive(&mut self, now: u64, frame: &[u8]) -> bool {
        match frame::read(frame, self.link_local) {
            Input::Other => return false,
            Input::Bad => {}
            Input::Advert(a) => self.advert(now, &a),
            Input::Dhcp(m) => self.changed |= self.dhcp.receive(now, m),
        }
        true
    }

    fn advert(&mut self, now: u64, a: &Advert) {
        self.expire(now);
        let until = after(now, u32::from(a.lifetime));
        match self.routers.iter().position(|r| r.addr == a.from) {
            Some(i) if a.lifetime == 0 => _ = self.routers.remove(i),
            Some(i) => (self.routers[i].until, self.routers[i].preference) = (until, a.preference),
            None if a.lifetime == 0 || self.routers.len() == MOST_ROUTERS => {}
            None => self.routers.push(Router { addr: a.from, until, preference: a.preference }),
        }
        if a.lifetime != 0 {
            self.solicit = None;
        }
        self.choose_router(now);
        a.prefixes.iter().for_each(|p| self.prefix(now, a.from, p));
        for &(addr, secs) in &a.dns {
            let until = after(now, secs);
            match self.dns.iter().position(|d| d.0 == addr) {
                Some(i) if secs == 0 => _ = self.dns.remove(i),
                Some(i) => self.dns[i].1 = until,
                None if secs == 0 || self.dns.len() == MOST_DNS => {}
                None => self.dns.push((addr, until)),
            }
        }
        self.dhcp.wanted(now, a.managed, a.other);
        self.changed = true;
    }

    fn prefix(&mut self, now: u64, from: Ipv6Addr, p: &PrefixInfo) {
        if !usable(p.addr) || p.len > 128 || p.preferred > p.valid {
            return;
        }
        let addr = Ipv6Addr::from_bits(p.addr.to_bits() & mask(p.len));
        let i = match self.prefixes.iter().position(|q| (q.addr, q.len) == (addr, p.len)) {
            Some(i) => i,
            None if p.valid == 0 || self.prefixes.len() == MOST_PREFIXES => return,
            None => {
                self.prefixes.push(Prefix { addr, len: p.len, on_link: 0, own: None, from: Vec::new() });
                self.prefixes.len() - 1
            }
        };
        let made = self.prefixes.iter().filter(|q| q.own.is_some()).count();
        let q = &mut self.prefixes[i];
        if !q.from.contains(&from) {
            if q.from.len() == MOST_ROUTERS {
                q.from.remove(0);
            }
            q.from.push(from);
        }
        if p.on_link {
            q.on_link = after(now, p.valid);
        }
        // The other half of the address is the one of the link-local address.
        if !p.auto || p.len != 64 {
            return;
        }
        let preferred = after(now, p.preferred);
        match &mut q.own {
            Some(own) => {
                own.preferred = preferred;
                let valid = after(now, p.valid);
                if p.valid > SHORTEST_S || valid > own.valid {
                    own.valid = valid;
                } else {
                    own.valid = own.valid.min(after(now, SHORTEST_S));
                }
            }
            None if p.valid == 0 || made == MOST_SLAAC => {}
            None => {
                let id = self.link_local.to_bits() & !mask(64);
                q.own = Some(Own { addr: Ipv6Addr::from_bits(addr.to_bits() | id), preferred, valid: after(now, p.valid) });
            }
        }
    }

    /// The one with the highest preference; of several, the one in use or else the first.
    fn choose_router(&mut self, now: u64) {
        let best = self.routers.iter().map(|r| r.preference).max();
        let mut good = self.routers.iter().filter(|r| Some(r.preference) == best).map(|r| r.addr);
        let kept = good.clone().find(|r| Some(*r) == self.router);
        let chosen = kept.or_else(|| good.next());
        if chosen.is_none() && self.router.is_some() && self.solicit.is_none() {
            self.solicit = Some((now, SOLICIT_FIRST_MS));
        }
        self.changed |= chosen != self.router;
        self.router = chosen;
    }

    /// Forgets what has come to its end.
    fn expire(&mut self, now: u64) {
        let before = (self.prefixes.len(), self.dns.len());
        for p in &mut self.prefixes {
            if p.on_link != 0 && p.on_link <= now {
                p.on_link = 0;
                self.changed = true;
            }
            if p.own.as_ref().is_some_and(|o| o.valid <= now) {
                p.own = None;
                self.changed = true;
            }
        }
        self.prefixes.retain(|p| p.on_link != 0 || p.own.is_some());
        self.dns.retain(|d| d.1 > now);
        self.changed |= before != (self.prefixes.len(), self.dns.len());
        self.routers.retain(|r| r.until > now);
        self.choose_router(now);
        self.changed |= self.dhcp.expire(now);
    }

    /// Forgets what has come to its end, and gives the next frame to send if the card can take one.
    pub fn poll(&mut self, now: u64, can_send: bool) -> Option<Vec<u8>> {
        self.expire(now);
        if !can_send {
            return None;
        }
        if let Some((at, wait)) = self.solicit
            && at <= now
        {
            self.solicit = Some((now + wait, (wait * 2).min(SOLICIT_MOST_MS)));
            return Some(frame::solicitation(self.mac, self.link_local));
        }
        Some(frame::to_dhcp_servers(self.mac, self.link_local, &self.dhcp.poll(now)?))
    }

    /// When [`Conf::poll`] has something to do next.
    pub fn next(&self) -> u64 {
        let mut next = self.dhcp.next().min(self.solicit.map_or(u64::MAX, |s| s.0));
        for p in &self.prefixes {
            next = next.min(if p.on_link == 0 { u64::MAX } else { p.on_link }).min(p.own.as_ref().map_or(u64::MAX, |o| o.valid));
        }
        self.routers.iter().map(|r| r.until).chain(self.dns.iter().map(|d| d.1)).fold(next, u64::min)
    }

    /// Whether the addresses, the router or the name servers may have changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    /// All addresses but the link-local one, at most [`MOST_ADDRS`].
    pub fn addrs(&self) -> Vec<Address> {
        // Machines that share a prefix are not on the same cable unless a router said so (RFC 5942).
        let prefix_len = |a: Ipv6Addr| {
            let on_link = self.prefixes.iter().filter(|p| p.on_link != 0 && a.to_bits() & mask(p.len) == p.addr.to_bits());
            on_link.map(|p| p.len).min().unwrap_or(128)
        };
        let dhcp = self.dhcp.address().map(|(a, _)| (a, true));
        let own = self.prefixes.iter().filter_map(|p| Some((p.own.as_ref()?.addr, false)));
        dhcp.into_iter().chain(own).map(|(addr, dhcp)| Address { addr, prefix_len: prefix_len(addr), dhcp }).collect()
    }

    /// Where everything goes that is not on the cable.
    pub fn router(&self) -> Option<Ipv6Addr> {
        self.router
    }

    /// The name servers, the ones from DHCPv6 first (RFC 8106, 5.3.1).
    pub fn dns(&self) -> Vec<Ipv6Addr> {
        let mut all = self.dhcp.dns().to_vec();
        all.extend(self.dns.iter().map(|d| d.0).filter(|d| !self.dhcp.dns().contains(d)));
        all
    }

    /// The address to talk to `to` from (RFC 6724, 5). None if only a link-local one is there and
    /// `to` is farther away.
    pub fn source(&self, now: u64, to: Ipv6Addr) -> Option<Ipv6Addr> {
        // Rule 2. Groups are only used on the cable here.
        if to.is_unicast_link_local() || to.is_multicast() {
            return Some(self.link_local);
        }
        let near = |p: &Prefix| self.router.is_some_and(|r| p.from.contains(&r));
        let rank = |a: Ipv6Addr, preferred: u64| {
            let of_router = self.prefixes.iter().any(|p| near(p) && a.to_bits() & mask(p.len) == p.addr.to_bits());
            let same = (a.to_bits() ^ to.to_bits()).leading_zeros().min(64);
            // Rules 1, 3, 5.5, 6 and 8.
            (a == to, preferred > now, of_router, label(a) == label(to), same)
        };
        let own = self.prefixes.iter().filter_map(|p| p.own.as_ref()).map(|o| (o.addr, o.preferred));
        let mut best = None;
        for (a, preferred) in self.dhcp.address().into_iter().chain(own) {
            let r = rank(a, preferred);
            if best.is_none_or(|(_, b)| r > b) {
                best = Some((a, r));
            }
        }
        best.map(|b| b.0)
    }
}
