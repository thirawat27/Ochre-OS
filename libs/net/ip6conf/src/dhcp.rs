//! The client side of DHCPv6 (RFC 8415): one address and the name servers.

use alloc::vec::Vec;
use core::net::Ipv6Addr;

use super::frame::{addr, is_server, u16_at, u32_at};
use super::{MOST_DNS, after, usable};

const SOLICIT: u8 = 1;
const ADVERTISE: u8 = 2;
const REQUEST: u8 = 3;
const RENEW: u8 = 5;
const REBIND: u8 = 6;
const REPLY: u8 = 7;
const INFORM: u8 = 11;

const CLIENT_ID: u16 = 1;
const SERVER_ID: u16 = 2;
const IA_NA: u16 = 3;
const IA_ADDR: u16 = 5;
const WANTED: u16 = 6;
const PREFERENCE: u16 = 7;
const ELAPSED: u16 = 8;
const STATUS: u16 = 13;
const DNS: u16 = 23;
const REFRESH: u16 = 32;
const SOL_MAX_RT: u16 = 82;
const INF_MAX_RT: u16 = 83;

/// Status: the server does not know of this address.
const NO_BINDING: u16 = 3;

/// Requests to one server before looking for others.
const REQUESTS: u32 = 10;
/// The wait before starting over with servers that promised more than they gave.
const AGAIN_MS: u64 = 10_000;
/// Nobody can make this ask for its address again more often.
const RENEW_LEAST_S: u32 = 5;
/// How long the answer about name servers is good: if nothing is said, and at least.
const REFRESH_S: u32 = 86_400;
const REFRESH_LEAST_S: u32 = 600;
/// Longest wait between unanswered questions, if the server says nothing else.
const MAX_RT_S: u32 = 3600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// Looks for servers.
    Solicit,
    /// Asks one for the address that it has offered.
    Request,
    /// Has an address.
    Bound,
    /// Asks the same server to go on.
    Renew,
    /// Asks any.
    Rebind,
    /// Asks for the name servers only.
    Inform,
    /// Knows them.
    Informed,
}

struct Offer {
    server: Vec<u8>,
    addr: Ipv6Addr,
    preference: u8,
}

struct Lease {
    server: Vec<u8>,
    addr: Ipv6Addr,
    preferred: u64,
    valid: u64,
    /// When to ask everybody because the server has not answered.
    rebind: u64,
}

pub(crate) struct Client {
    mac: [u8; 6],
    rand: fn() -> u64,
    state: State,
    /// Of the exchange: its number, its beginning, the messages sent and the last wait.
    id: [u8; 3],
    began: u64,
    sent: u32,
    wait: u64,
    /// When there is something to do.
    at: u64,
    offer: Option<Offer>,
    lease: Option<Lease>,
    dns: Vec<Ipv6Addr>,
    solicit_max: u32,
    inform_max: u32,
}

/// What a server says about the address.
enum Grant {
    Nothing,
    Status(u16),
    Address { addr: Ipv6Addr, preferred: u32, valid: u32, t1: u32, t2: u32 },
}

/// The options in `b`, or none if one is cut off.
fn options(mut b: &[u8]) -> Option<Vec<(u16, &[u8])>> {
    let mut all = Vec::new();
    while !b.is_empty() {
        let (code, len) = (u16_at(b, 0)?, usize::from(u16_at(b, 2)?));
        all.push((code, b.get(4..4 + len)?));
        b = &b[4 + len..];
    }
    Some(all)
}

fn find<'a>(all: &[(u16, &'a [u8])], code: u16) -> Option<&'a [u8]> {
    all.iter().find(|o| o.0 == code).map(|o| o.1)
}

/// The status in these options; without one all is well.
fn status(all: &[(u16, &[u8])]) -> u16 {
    find(all, STATUS).map_or(0, |s| u16_at(s, 0).unwrap_or(1))
}

fn put(m: &mut Vec<u8>, code: u16, data: &[u8]) {
    m.extend(code.to_be_bytes());
    m.extend((data.len() as u16).to_be_bytes());
    m.extend(data);
}

impl Client {
    pub fn new(mac: [u8; 6], rand: fn() -> u64) -> Client {
        Client {
            mac,
            rand,
            state: State::Idle,
            id: [0; 3],
            began: 0,
            sent: 0,
            wait: 0,
            at: u64::MAX,
            offer: None,
            lease: None,
            dns: Vec::new(),
            solicit_max: MAX_RT_S,
            inform_max: MAX_RT_S,
        }
    }

    /// The address, and until when to prefer it.
    pub fn address(&self) -> Option<(Ipv6Addr, u64)> {
        self.lease.as_ref().map(|l| (l.addr, l.preferred))
    }

    #[cfg(test)]
    pub fn number(&self) -> [u8; 3] {
        self.id
    }

    pub fn dns(&self) -> &[Ipv6Addr] {
        &self.dns
    }

    /// Who this is: the same after every start, as it is the address of the card (DUID-LL).
    fn duid(&self) -> [u8; 10] {
        let [a, b, c, d, e, f] = self.mac;
        [0, 3, 0, 1, a, b, c, d, e, f]
    }

    /// The name of the one address that is asked for.
    fn iaid(&self) -> [u8; 4] {
        let [_, _, c, d, e, f] = self.mac;
        [c, d, e, f]
    }

    fn start(&mut self, state: State, now: u64, delay: u64) {
        let [a, b, c, ..] = (self.rand)().to_le_bytes();
        (self.state, self.id, self.sent) = (state, [a, b, c], 0);
        self.began = now.saturating_add(delay);
        self.at = self.began;
        if state != State::Request {
            self.offer = None;
        }
    }

    /// A router has said that a server gives addresses, or that it knows other things.
    pub fn wanted(&mut self, now: u64, managed: bool, other: bool) {
        // Not all machines at once when the current is back.
        let delay = (self.rand)() % 1000;
        match self.state {
            State::Idle | State::Inform | State::Informed if managed => self.start(State::Solicit, now, delay),
            State::Idle if other => self.start(State::Inform, now, delay),
            _ => {}
        }
    }

    /// Drops the address when its time is over. Returns whether it was.
    pub fn expire(&mut self, now: u64) -> bool {
        if self.lease.as_ref().is_none_or(|l| l.valid > now) {
            return false;
        }
        self.lease = None;
        self.dns.clear();
        if !matches!(self.state, State::Solicit | State::Request) {
            self.start(State::Solicit, now, 0);
        }
        true
    }

    pub fn next(&self) -> u64 {
        let lease = self.lease.as_ref().map_or(u64::MAX, |l| if self.state == State::Renew { l.rebind.min(l.valid) } else { l.valid });
        self.at.min(lease)
    }

    /// The next message to all servers, if it is time.
    pub fn poll(&mut self, now: u64) -> Option<Vec<u8>> {
        if self.state == State::Renew && self.lease.as_ref().is_some_and(|l| l.rebind <= now) {
            self.start(State::Rebind, now, 0);
        }
        if self.at > now {
            return None;
        }
        match self.state {
            State::Bound => self.start(State::Renew, now, 0),
            State::Informed => self.start(State::Inform, now, 0),
            State::Solicit if self.offer.is_some() => self.start(State::Request, now, 0),
            State::Request if self.sent == REQUESTS => self.start(State::Solicit, now, 0),
            _ => {}
        }
        let (kind, first, most) = match self.state {
            State::Solicit => (SOLICIT, 1, self.solicit_max),
            State::Request => (REQUEST, 1, 30),
            State::Renew => (RENEW, 10, 600),
            State::Rebind => (REBIND, 10, 600),
            State::Inform => (INFORM, 1, self.inform_max),
            State::Idle | State::Bound | State::Informed => {
                self.at = u64::MAX;
                return None;
            }
        };
        let base = if self.sent == 0 { first * 1000 } else { (self.wait * 2).min(u64::from(most) * 1000) };
        // A tenth more or less. The first wait is for all servers to answer: never less.
        let less = if self.sent == 0 && self.state == State::Solicit { 0 } else { base / 10 };
        self.wait = base - less + (self.rand)() % (less + base / 10);
        self.at = now + self.wait;
        self.sent = self.sent.saturating_add(1);
        Some(self.message(now, kind))
    }

    fn message(&self, now: u64, kind: u8) -> Vec<u8> {
        let mut m = Vec::from([kind]);
        m.extend(self.id);
        put(&mut m, CLIENT_ID, &self.duid());
        let (server, wish) = match (kind, &self.offer, &self.lease) {
            (REQUEST, Some(o), _) => (Some(&o.server), Some(o.addr)),
            (RENEW, _, Some(l)) => (Some(&l.server), Some(l.addr)),
            (REBIND, _, Some(l)) => (None, Some(l.addr)),
            _ => (None, None),
        };
        if let Some(s) = server {
            put(&mut m, SERVER_ID, s);
        }
        let hundredths = u16::try_from(now.saturating_sub(self.began) / 10).unwrap_or(u16::MAX);
        put(&mut m, ELAPSED, &hundredths.to_be_bytes());
        if kind != INFORM {
            // The times are for the server to choose.
            let mut ia = Vec::from(self.iaid());
            ia.extend([0; 8]);
            if let Some(a) = wish {
                let mut d = Vec::from(a.octets());
                d.extend([0; 8]);
                put(&mut ia, IA_ADDR, &d);
            }
            put(&mut m, IA_NA, &ia);
        }
        let wanted: &[u16] = if kind == INFORM { &[DNS, REFRESH, INF_MAX_RT] } else { &[DNS, SOL_MAX_RT] };
        put(&mut m, WANTED, &wanted.iter().flat_map(|w| w.to_be_bytes()).collect::<Vec<_>>());
        m
    }

    /// The address that a server offers or gives; best the one that is there already.
    fn grant(&self, all: &[(u16, &[u8])]) -> Grant {
        let have = self.lease.as_ref().map(|l| l.addr);
        let mut found = Grant::Nothing;
        for (_, ia) in all.iter().filter(|o| o.0 == IA_NA && o.1.starts_with(&self.iaid())) {
            let (Some(t1), Some(t2), Some(inner)) = (u32_at(ia, 4), u32_at(ia, 8), ia.get(12..).and_then(options)) else { continue };
            if t2 != 0 && t1 > t2 {
                continue;
            }
            if status(&inner) != 0 {
                return Grant::Status(status(&inner));
            }
            for (_, a) in inner.iter().filter(|o| o.0 == IA_ADDR) {
                let (Some(addr), Some(preferred), Some(valid)) = (addr(a), u32_at(a, 16), u32_at(a, 20)) else { continue };
                let well = options(&a[24..]).is_some_and(|o| status(&o) == 0);
                if !well || !usable(addr) || preferred > valid {
                    continue;
                }
                let grant = Grant::Address { addr, preferred, valid, t1, t2 };
                if Some(addr) == have {
                    return grant;
                }
                if valid != 0 && matches!(found, Grant::Nothing) {
                    found = grant;
                }
            }
        }
        found
    }

    /// A message from a server. Returns whether something here is different now.
    pub fn receive(&mut self, now: u64, m: &[u8]) -> bool {
        // Only the number that was sent shows that this is an answer and no invention.
        let Some((&[kind, a, b, c], rest)) = m.split_first_chunk::<4>() else { return false };
        if self.sent == 0 || [a, b, c] != self.id {
            return false;
        }
        let expected = match self.state {
            State::Solicit => ADVERTISE,
            State::Request | State::Renew | State::Rebind | State::Inform => REPLY,
            State::Idle | State::Bound | State::Informed => return false,
        };
        let Some(all) = options(rest).filter(|_| kind == expected) else { return false };
        let server = find(&all, SERVER_ID).filter(|s| (3..=130).contains(&s.len()));
        let Some(server) = server.filter(|_| find(&all, CLIENT_ID) == Some(&self.duid()[..])) else { return false };
        let limit = |code| find(&all, code).and_then(|o| u32_at(o, 0)).filter(|s| (60..=86_400).contains(s));
        self.solicit_max = limit(SOL_MAX_RT).unwrap_or(self.solicit_max);
        self.inform_max = limit(INF_MAX_RT).unwrap_or(self.inform_max);
        match self.state {
            State::Solicit => {
                self.offered(now, server, &all);
                false
            }
            State::Inform => {
                if status(&all) != 0 {
                    return false;
                }
                let secs = find(&all, REFRESH).and_then(|o| u32_at(o, 0)).unwrap_or(REFRESH_S).max(REFRESH_LEAST_S);
                (self.state, self.at) = (State::Informed, after(now, secs));
                self.learn(&all);
                true
            }
            State::Request if self.offer.as_ref().is_none_or(|o| o.server != server) => false,
            State::Renew if self.lease.as_ref().is_none_or(|l| l.server != server) => false,
            _ => self.granted(now, server, &all),
        }
    }

    fn offered(&mut self, now: u64, server: &[u8], all: &[(u16, &[u8])]) {
        let Grant::Address { addr, valid: 1.., .. } = self.grant(all) else { return };
        let preference = find(all, PREFERENCE).and_then(|p| p.first().copied()).unwrap_or(0);
        if self.offer.as_ref().is_none_or(|o| o.preference < preference) {
            self.offer = Some(Offer { server: server.to_vec(), addr, preference });
        }
        // After the first wait nobody better is expected.
        if preference == 255 || self.sent > 1 {
            self.at = now;
        }
    }

    fn granted(&mut self, now: u64, server: &[u8], all: &[(u16, &[u8])]) -> bool {
        let grant = match status(all) {
            0 => self.grant(all),
            s => Grant::Status(s),
        };
        match grant {
            Grant::Address { valid: 0, .. } => {
                self.lease = None;
                self.dns.clear();
                self.start(State::Solicit, now, 0);
                true
            }
            Grant::Address { addr, preferred, valid, t1, t2 } => {
                // If the server leaves the times to this side: half and four fifths.
                let part = |t: u32, tenths: u32| match (t, preferred) {
                    (0, u32::MAX) => u32::MAX,
                    (0, p) => (u64::from(p) * u64::from(tenths) / 10) as u32,
                    (t, _) => t,
                };
                let t1 = part(t1, 5).max(RENEW_LEAST_S);
                let rebind = after(now, part(t2, 8).max(t1));
                self.lease = Some(Lease { server: server.to_vec(), addr, preferred: after(now, preferred), valid: after(now, valid), rebind });
                (self.state, self.at, self.offer) = (State::Bound, after(now, t1), None);
                self.learn(all);
                true
            }
            // It has forgotten the address, but may give it again.
            Grant::Status(NO_BINDING) if self.state != State::Request => {
                let addr = self.lease.as_ref().map(|l| l.addr);
                self.start(State::Request, now, 0);
                self.offer = addr.map(|addr| Offer { server: server.to_vec(), addr, preference: 0 });
                false
            }
            Grant::Status(_) | Grant::Nothing if self.state == State::Request => {
                self.start(State::Solicit, now, AGAIN_MS);
                false
            }
            // Asked again when the wait is over.
            Grant::Status(_) | Grant::Nothing => false,
        }
    }

    fn learn(&mut self, all: &[(u16, &[u8])]) {
        let servers = find(all, DNS).unwrap_or_default().as_chunks::<16>().0.iter().map(|a| Ipv6Addr::from(*a));
        self.dns = servers.filter(|d| is_server(*d)).take(MOST_DNS).collect();
    }
}
