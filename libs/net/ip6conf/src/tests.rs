extern crate std;

use super::*;
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::vec;

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const S: u64 = 1000;
const EVER: u32 = u32::MAX;

fn rand() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23)
}

fn ip(s: &str) -> Ipv6Addr {
    s.parse().unwrap()
}

fn new() -> Conf {
    Conf::new(MAC, rand, 0)
}

/// Written anew from the RFCs, so that a mistake is not made twice.
fn packet(from: &str, to: Ipv6Addr, kind: u8, hops: u8, mut data: Vec<u8>, sum: usize) -> Vec<u8> {
    let mut all: Vec<u8> = [&ip(from).octets()[..], &to.octets(), &(data.len() as u32).to_be_bytes(), &[0, 0, 0, kind], &data].concat();
    all.resize(all.len().next_multiple_of(2), 0);
    let s = all.chunks(2).fold(0u64, |s, w| s + u64::from(w[0]) * 256 + u64::from(w[1]));
    let s = 0xffff - (s % 0xffff) as u16;
    data[sum..sum + 2].copy_from_slice(&s.to_be_bytes());
    let mut f = vec![0x33, 0x33, 0, 0, 0, 1, 2, 0, 0, 0, 0, 1, 0x86, 0xdd, 0x60, 0, 0, 0];
    f.extend((data.len() as u16).to_be_bytes());
    f.extend([kind, hops]);
    f.extend(ip(from).octets());
    f.extend(to.octets());
    f.extend(data);
    f
}

const ONLINK: u8 = 0x80;
const AUTO: u8 = 0x40;
const M: u8 = 0x80;
const O: u8 = 0x40;

fn prefix(p: &str, len: u8, flags: u8, valid: u32, preferred: u32) -> Vec<u8> {
    [&[3, 4, len, flags][..], &valid.to_be_bytes(), &preferred.to_be_bytes(), &[0; 4], &ip(p).octets()].concat()
}

fn ra(flags: u8, lifetime: u16, options: &[Vec<u8>]) -> Vec<u8> {
    let mut m = vec![134, 0, 0, 0, 64, flags];
    m.extend(lifetime.to_be_bytes());
    m.extend([0; 8]);
    m.extend(options.concat());
    m
}

fn advertise(c: &mut Conf, now: u64, from: &str, m: Vec<u8>) {
    assert!(c.receive(now, &packet(from, ip("ff02::1"), 58, 255, m, 2)));
}

fn addrs(c: &Conf) -> Vec<(std::string::String, u8, bool)> {
    c.addrs().iter().map(|a| (std::format!("{}", a.addr), a.prefix_len, a.dhcp)).collect()
}

const R1: &str = "fe80::1";
const R2: &str = "fe80::2";
const ID: &str = "5054:ff:fe12:3456";

fn own(p: &str) -> Ipv6Addr {
    ip(&std::format!("{p}:{ID}"))
}

#[test]
fn asks_until_a_router_answers() {
    let mut c = new();
    assert_eq!(c.link_local(), ip("fe80::5054:ff:fe12:3456"));
    let f = c.poll(0, true).unwrap();
    let want = packet("fe80::5054:ff:fe12:3456", ip("ff02::2"), 58, 255, vec![133, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0x52, 0x54, 0, 0x12, 0x34, 0x56], 2);
    assert_eq!((&f[..6], &f[6..12], &f[12..]), (&[0x33, 0x33, 0, 0, 0, 2][..], &MAC[..], &want[12..]));
    let mut at = vec![];
    while at.len() < 13 {
        let t = c.next();
        assert_eq!(c.poll(t, false), None);
        assert!(c.poll(t - 1, true).is_none() && c.poll(t, true).is_some());
        at.push(t / S);
    }
    assert_eq!(at[..4], [4, 12, 28, 60]);
    assert_eq!(at[12] - at[11], 3600);
    let now = at[12] * S;
    // Not a router that everything can go to.
    advertise(&mut c, now, R1, ra(0, 0, &[]));
    assert_ne!(c.next(), u64::MAX);
    advertise(&mut c, now, R1, ra(0, 1800, &[]));
    assert_eq!((c.router(), c.next()), (Some(ip(R1)), now + 1800 * S));
    // When the last one is gone, others are looked for.
    let gone = now + 1800 * S;
    assert!(c.poll(gone, true).is_some());
    assert_eq!((c.router(), c.next()), (None, gone + 4 * S));
    advertise(&mut c, gone, R1, ra(0, 1800, &[]));
    c.link_up(gone + S);
    assert!(c.poll(gone + S, true).is_some());
}

#[test]
fn prefixes_become_addresses() {
    let mut c = new();
    let all = [
        prefix("2001:db8:1::7", 64, ONLINK | AUTO, 86400, 3600),
        prefix("2001:db8:2::", 64, AUTO, 7200, 3600),
        prefix("fd00:3::", 64, ONLINK | AUTO, EVER, EVER),
        prefix("2001:db8:4::", 64, ONLINK, 100, 100),
        // None of these can be used.
        prefix("2001:db8:5::", 64, AUTO, 100, 101),
        prefix("2001:db8:6::", 64, AUTO, 0, 0),
        prefix("2001:db8:7::", 65, AUTO, 100, 100),
        prefix("2001:db8:7::", 200, AUTO, 100, 100),
        prefix("fe80::", 64, AUTO, 100, 100),
        prefix("ff02::", 64, AUTO, 100, 100),
        prefix("::", 64, AUTO, 100, 100),
    ];
    advertise(&mut c, 0, R1, ra(0, 1800, &all));
    let a = |p: &str, len| (std::format!("{}", own(p)), len, false);
    assert_eq!(addrs(&c), [a("2001:db8:1:0", 64), a("2001:db8:2:0", 128), a("fd00:3:0:0", 64)]);
    assert!(c.take_changed() && !c.take_changed());
    // One end after the other.
    assert_eq!(c.poll(7199 * S, false), None);
    assert_eq!(c.addrs().len(), 3);
    c.poll(7200 * S, false);
    assert_eq!(addrs(&c), [a("2001:db8:1:0", 64), a("fd00:3:0:0", 64)]);
    c.poll(86400 * S, false);
    assert_eq!(addrs(&c), [a("fd00:3:0:0", 64)]);
    assert!(c.take_changed());
    c.poll(u64::MAX / 2, false);
    assert_eq!(c.addrs().len(), 1);
}

#[test]
fn lifetimes_are_not_cut_short() {
    let mut c = new();
    let go = |c: &mut Conf, now: u64, valid| advertise(c, now * S, R1, ra(0, 9000, &[prefix("2001:db8::", 64, AUTO, valid, 0)]));
    let lives = |c: &Conf| c.prefixes[0].own.as_ref().unwrap().valid / S;
    go(&mut c, 0, 86400);
    go(&mut c, 0, 1);
    assert_eq!(lives(&c), 7200);
    // Less than two hours are left: it stays so.
    go(&mut c, 100, 0);
    go(&mut c, 100, 7000);
    assert_eq!(lives(&c), 7200);
    go(&mut c, 100, 7150);
    assert_eq!(lives(&c), 7250);
    go(&mut c, 100, 7201);
    assert_eq!(lives(&c), 7301);
}

#[test]
fn the_best_router_is_used() {
    let (high, low, odd) = (0x08, 0x18, 0x10);
    let mut c = new();
    advertise(&mut c, 0, R1, ra(0, 100, &[]));
    advertise(&mut c, 0, R2, ra(odd, 1800, &[]));
    assert_eq!(c.router(), Some(ip(R1)));
    advertise(&mut c, 0, R2, ra(high, 1800, &[]));
    assert_eq!(c.router(), Some(ip(R2)));
    advertise(&mut c, 0, R2, ra(low, 1800, &[]));
    assert_eq!(c.router(), Some(ip(R1)));
    c.poll(100 * S, false);
    assert_eq!(c.router(), Some(ip(R2)));
    advertise(&mut c, 100 * S, R1, ra(low, 100, &[]));
    assert_eq!(c.router(), Some(ip(R2)), "the one in use stays");
    advertise(&mut c, 100 * S, R2, ra(high, 0, &[]));
    assert_eq!(c.router(), Some(ip(R1)));
    for i in 10..30 {
        advertise(&mut c, 100 * S, &std::format!("fe80::{i}"), ra(low, 100, &[]));
    }
    assert_eq!((c.routers.len(), c.router()), (MOST_ROUTERS, Some(ip(R1))));
}

#[test]
fn the_source_suits_the_destination() {
    let mut c = new();
    let gua = |n: u8, p: &str, preferred| prefix(p, 64, AUTO | if n == 1 { ONLINK } else { 0 }, 9000, preferred);
    assert_eq!(c.source(0, ip("2001:db8::1")), None);
    advertise(&mut c, 0, R1, ra(0, 1800, &[gua(1, "2001:db8:1::", 100), gua(1, "fd00:1::", 9000)]));
    advertise(&mut c, 0, R2, ra(0, 1800, &[gua(2, "2001:db8:2::", 9000)]));
    let from = |c: &Conf, now, to: &str| c.source(now, ip(to)).unwrap();
    let (one, ula, two) = (own("2001:db8:1:0"), own("fd00:1:0:0"), own("2001:db8:2:0"));
    assert_eq!(from(&c, 0, "fe80::9"), c.link_local());
    assert_eq!(from(&c, 0, "ff02::fb"), c.link_local());
    // What the router in use has advertised, and of this the same kind.
    assert_eq!(from(&c, 0, "2001:db8:2::9"), one);
    assert_eq!(from(&c, 0, "fd77::1"), ula);
    assert_eq!(from(&c, 0, &std::format!("{two}")), two);
    // Not one that is about to go, if there is another.
    assert_eq!(from(&c, 100 * S, "2001:db8:1::9"), ula);
    advertise(&mut c, 100 * S, R1, ra(0, 0, &[]));
    assert_eq!(from(&c, 100 * S, "2001:4860::1"), two);
}

#[test]
fn name_servers_are_learned() {
    let mut c = new();
    let dns = |secs: u32, all: &[&str]| {
        [vec![25, 1 + 2 * all.len() as u8, 0, 0], secs.to_be_bytes().to_vec(), all.iter().flat_map(|a| ip(a).octets()).collect()].concat()
    };
    advertise(&mut c, 0, R1, ra(0, 1800, &[dns(100, &["2001:db8::53", "ff02::1", "::1", "fe80::53"]), dns(50, &["fec0::3", "fd00::1"])]));
    assert_eq!(c.dns(), [ip("2001:db8::53"), ip("fe80::53"), ip("fec0::3")]);
    c.poll(50 * S, false);
    assert_eq!(c.dns(), [ip("2001:db8::53"), ip("fe80::53")]);
    advertise(&mut c, 50 * S, R1, ra(0, 1800, &[dns(0, &["2001:db8::53"])]));
    assert_eq!(c.dns(), [ip("fe80::53")]);
}

// ---- DHCPv6 --------------------------------------------------------------------------

const SERVER: &[u8] = &[0, 3, 0, 1, 2, 0, 0, 0, 0, 1];
const OTHER: &[u8] = &[0, 3, 0, 1, 2, 0, 0, 0, 0, 2];

/// Its kind, its number and its options.
type Message = (u8, Vec<u8>, Vec<(u16, Vec<u8>)>);

fn opt(code: u16, data: &[u8]) -> Vec<u8> {
    [&code.to_be_bytes()[..], &(data.len() as u16).to_be_bytes(), data].concat()
}

/// The message in a frame that was sent.
fn sent(f: &[u8]) -> Message {
    assert_eq!(f[..6], [0x33, 0x33, 0, 1, 0, 2]);
    assert_eq!(f[54..58], [2, 34, 2, 35], "from port 546 to 547");
    let mut again = f[54..].to_vec();
    again[6..8].fill(0);
    assert_eq!(f[12..], packet("fe80::5054:ff:fe12:3456", ip("ff02::1:2"), 17, 64, again, 6)[12..]);
    let (m, mut o, mut all) = (&f[62..], &f[66..], vec![]);
    while !o.is_empty() {
        let len = usize::from(o[3]);
        all.push((u16::from(o[1]), o[4..4 + len].to_vec()));
        o = &o[4 + len..];
    }
    (m[0], m[1..4].to_vec(), all)
}

fn has(m: &Message, code: u16) -> Option<&[u8]> {
    m.2.iter().find(|o| o.0 == code).map(|o| &o.1[..])
}

fn address(a: &str, preferred: u32, valid: u32) -> Vec<u8> {
    opt(5, &[&ip(a).octets()[..], &preferred.to_be_bytes(), &valid.to_be_bytes()].concat())
}

fn ia(t1: u32, t2: u32, inside: &[Vec<u8>]) -> Vec<u8> {
    opt(3, &[&MAC[2..], &t1.to_be_bytes(), &t2.to_be_bytes(), &inside.concat()].concat())
}

fn answer(kind: u8, id: &[u8], server: &[u8], options: &[Vec<u8>]) -> Vec<u8> {
    let mut m = [&[2, 35, 2, 34, 0, 0, 0, 0, kind], id].concat();
    m.extend(opt(1, &[&[0, 3, 0, 1], &MAC[..]].concat()));
    m.extend(opt(2, server));
    m.extend(options.concat());
    let len = m.len() as u16;
    m[4..6].copy_from_slice(&len.to_be_bytes());
    packet("fe80::1", ip("fe80::5054:ff:fe12:3456"), 17, 64, m, 6)
}

/// The next message, and when it came.
fn next(c: &mut Conf) -> (u64, Message) {
    loop {
        let t = c.next();
        assert_ne!(t, u64::MAX, "nothing is to come");
        if let Some(f) = c.poll(t, true).filter(|f| f[20] == 17) {
            return (t, sent(&f));
        }
    }
}

/// A machine that has asked for an address, with the time and the number of the question.
fn asking() -> (Conf, u64, Vec<u8>) {
    let mut c = new();
    advertise(&mut c, 0, R1, ra(M | O, 0xffff, &[prefix("2001:db8::", 64, ONLINK, EVER, EVER)]));
    let (t, m) = next(&mut c);
    assert!(t < S);
    assert_eq!((m.0, has(&m, 1).unwrap(), has(&m, 8).unwrap()), (1, &[&[0, 3, 0, 1], &MAC[..]].concat()[..], &[0, 0][..]));
    assert_eq!((has(&m, 2), has(&m, 6), has(&m, 3).unwrap().len()), (None, Some(&[0, 23, 0, 82][..]), 12));
    (c, t, m.1)
}

const A: &str = "2001:db8::a";

/// One that has got it, for 1000 s.
fn bound() -> (Conf, u64) {
    let (mut c, t, id) = asking();
    assert!(c.receive(t, &answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 600, 1000)])])));
    let (t, m) = next(&mut c);
    assert_eq!((m.0, has(&m, 2)), (3, Some(SERVER)));
    assert_eq!(has(&m, 3).unwrap()[16..32], ip(A).octets());
    let ns = opt(23, &[ip("2001:db8::53").octets(), ip("ff02::1").octets()].concat());
    c.take_changed();
    assert!(c.receive(t, &answer(7, &m.1, SERVER, &[ia(100, 200, &[address(A, 600, 1000)]), ns])));
    assert!(c.take_changed());
    assert_eq!((addrs(&c), c.dns()), (vec![(A.into(), 64, true)], vec![ip("2001:db8::53")]));
    (c, t)
}

#[test]
fn a_server_gives_an_address() {
    let (c, _) = bound();
    assert_eq!(c.source(0, ip("2001:db8:9::1")), Some(ip(A)));
}

#[test]
fn the_best_offer_is_taken() {
    let (mut c, t, id) = asking();
    let offer = |c: &mut Conf, server, preference: u8, a| c.receive(t, &answer(2, &id, server, &[ia(0, 0, &[address(a, 9, 9)]), opt(7, &[preference])]));
    offer(&mut c, SERVER, 1, "2001:db8::1");
    offer(&mut c, OTHER, 2, "2001:db8::2");
    offer(&mut c, SERVER, 2, "2001:db8::3");
    let (later, m) = next(&mut c);
    assert_eq!((later >= t + S, has(&m, 2)), (true, Some(OTHER)));
    // The other one has nothing to say now.
    c.receive(later, &answer(7, &m.1, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]));
    assert_eq!(c.addrs(), []);

    let (mut c, t, id) = asking();
    c.receive(t, &answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 9, 9)]), opt(7, &[255])]));
    assert_eq!(next(&mut c).0, t, "nobody can be better");
}

#[test]
fn an_address_is_kept_as_long_as_the_server_agrees() {
    let (mut c, t) = bound();
    let (t1, m) = next(&mut c);
    assert_eq!((t1, m.0, has(&m, 2)), (t + 100 * S, 5, Some(SERVER)));
    assert_eq!(has(&m, 3).unwrap()[16..32], ip(A).octets());
    c.receive(t1, &answer(7, &m.1, SERVER, &[ia(100, 200, &[address("2001:db8::b", 600, 1000), address(A, 600, 1000)])]));
    let (t2, _) = next(&mut c);
    assert_eq!((t2, addrs(&c)), (t1 + 100 * S, vec![(A.into(), 64, true)]));
    // No answer: at last it asks everybody.
    let (t3, m) = loop {
        let (t, m) = next(&mut c);
        if m.0 != 5 {
            break (t, m);
        }
        assert!(t < t1 + 200 * S);
    };
    assert_eq!((t3, m.0, has(&m, 2)), (t1 + 200 * S, 6, None));
    c.receive(t3, &answer(7, &m.1, OTHER, &[ia(100, 200, &[address(A, 600, 1000)])]));
    let (_, m) = next(&mut c);
    assert_eq!((m.0, has(&m, 2)), (5, Some(OTHER)));
    // Nobody any more: it ends, and the search begins anew.
    let (t, _) = loop {
        let (t, m) = next(&mut c);
        if m.0 == 1 {
            break (t, m);
        }
    };
    assert_eq!((t, c.addrs(), c.dns()), (t3 + 1000 * S, vec![], vec![]));
}

#[test]
fn a_server_takes_an_address_back() {
    let (mut c, _) = bound();
    let (t, m) = next(&mut c);
    c.receive(t, &answer(7, &m.1, SERVER, &[ia(0, 0, &[address(A, 0, 0)])]));
    assert_eq!(c.addrs(), []);
    assert_eq!(next(&mut c).1.0, 1);

    // Or it has forgotten it, and is asked for it again.
    let (mut c, _) = bound();
    let (t, m) = next(&mut c);
    c.receive(t, &answer(7, &m.1, SERVER, &[ia(0, 0, &[opt(13, &[0, 3])])]));
    let (_, m) = next(&mut c);
    assert_eq!((m.0, has(&m, 2), c.addrs().len()), (3, Some(SERVER), 1));
    assert_eq!(has(&m, 3).unwrap()[16..32], ip(A).octets());
}

#[test]
fn questions_have_an_end() {
    // Nobody answers a request: ten times, then others are looked for.
    let (mut c, t, id) = asking();
    c.receive(t, &answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]));
    assert_eq!((0..11).map(|_| next(&mut c).1.0).collect::<Vec<_>>(), [3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 1]);
    // A server that promises and does not give is not asked all the time.
    let (mut c, t, id) = asking();
    c.receive(t, &answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]));
    let (t, m) = next(&mut c);
    c.receive(t, &answer(7, &m.1, SERVER, &[ia(0, 0, &[opt(13, &[0, 2])])]));
    let (t2, m) = next(&mut c);
    assert_eq!((t2, m.0), (t + 10 * S, 1));
    // Nor does one get many questions by short times.
    c.receive(t2, &answer(2, &m.1, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]));
    let (t, m) = next(&mut c);
    c.receive(t, &answer(7, &m.1, SERVER, &[ia(1, 1, &[address(A, 100, 100)])]));
    assert_eq!(next(&mut c).0, t + 5 * S);
    // The waits grow, up to what the server says.
    let (mut c, mut t, id) = asking();
    c.receive(t, &answer(2, &id, SERVER, &[opt(82, &60u32.to_be_bytes())]));
    let mut waits = vec![];
    for _ in 0..12 {
        let n = next(&mut c).0;
        waits.push((n - t) / S);
        t = n;
    }
    assert!((1..=2).contains(&waits[1]) && waits[11] <= 66 && waits[11] >= 54, "{waits:?}");
}

#[test]
fn name_servers_without_an_address() {
    let mut c = new();
    advertise(&mut c, 0, R1, ra(O, 0xffff, &[]));
    let (t, m) = next(&mut c);
    assert_eq!((m.0, has(&m, 3), has(&m, 6)), (11, None, Some(&[0, 23, 0, 32, 0, 83][..])));
    let ns = |a: &str| opt(23, &ip(a).octets());
    c.receive(t, &answer(7, &m.1, SERVER, &[ns("fec0::3"), opt(32, &1000u32.to_be_bytes())]));
    assert_eq!((c.dns(), c.addrs()), (vec![ip("fec0::3")], vec![]));
    let (t2, m) = next(&mut c);
    assert_eq!((t2, m.0, c.dns().len()), (t + 1000 * S, 11, 1));
    c.receive(t2, &answer(7, &m.1, SERVER, &[ns("fec0::4"), opt(32, &[0; 4])]));
    assert_eq!((c.dns(), next(&mut c).0), (vec![ip("fec0::4")], t2 + 600 * S));
    // Now there are addresses, too.
    advertise(&mut c, t2, R1, ra(M, 0xffff, &[]));
    assert_eq!(next(&mut c).1.0, 1);
}

#[test]
fn others_are_not_answered() {
    let (mut c, t, id) = asking();
    let good = answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]);
    let mut wrong_id = id.clone();
    wrong_id[0] ^= 1;
    let bad = [
        answer(2, &wrong_id, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]),
        answer(7, &id, SERVER, &[ia(0, 0, &[address(A, 9, 9)])]),
        answer(2, &id, &[1; 131], &[ia(0, 0, &[address(A, 9, 9)])]),
        answer(2, &id, SERVER, &[ia(2, 1, &[address(A, 9, 9)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 9, 8)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[address(A, 0, 0)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[address("ff02::1", 9, 9)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[address("::1", 9, 9)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[address("::ffff:1.2.3.4", 9, 9)])]),
        answer(2, &id, SERVER, &[ia(0, 0, &[opt(13, &[0, 2])])]),
    ];
    for f in &bad {
        assert!(c.receive(t, f));
    }
    // For another machine.
    let mut to = good.clone();
    to[53] ^= 1;
    assert!(!c.receive(t, &to));
    assert_eq!(next(&mut c).1.0, 1, "it still looks");
}

#[test]
fn damage_does_no_harm() {
    let options = [prefix("2001:db8:1::", 64, ONLINK | AUTO, 86400, 3600), [vec![25, 3, 0, 0, 0, 0, 1, 0], ip("2001:db8::53").octets().to_vec()].concat()];
    let good = ra(M | O, 1800, &options);
    let router = |m: Vec<u8>, from, to, hops| packet(from, ip(to), 58, hops, m, 2);
    let nothing = |c: &Conf| c.addrs().is_empty() && c.router().is_none() && c.dns().is_empty();
    for f in [
        router(good.clone(), "2001:db8::1", "ff02::1", 255),
        router(good.clone(), R1, "ff02::1", 254),
        router(good.clone(), R1, "ff02::2", 255),
        router([&good[..], &[1, 0]].concat(), R1, "ff02::1", 255),
        router([&good[..], &[1, 2, 0, 0, 0, 0, 0, 0]].concat(), R1, "ff02::1", 255),
        router([&good[..], &[1]].concat(), R1, "ff02::1", 255),
        router(good[..15].to_vec(), R1, "ff02::1", 255),
    ] {
        let mut c = new();
        assert!(c.receive(0, &f));
        assert!(nothing(&c));
    }
    // Any part of a frame, and any byte changed; with the right sum, too.
    let whole = router(good.clone(), R1, "ff02::1", 255);
    for n in 0..whole.len() {
        let mut c = new();
        c.receive(0, &whole[..n]);
        assert!(nothing(&c), "{n}");
        let mut f = whole.clone();
        f[n] ^= 1 << (n % 8);
        c.receive(0, &f);
        // The sender's hardware address and the flow label are not looked at.
        assert!(n < 12 || (14..18).contains(&n) || nothing(&c), "{n}");
    }
    let run = |c: &mut Conf| {
        let mut n = 0;
        while c.next() < 200_000 * S && n < 200 {
            let t = c.next();
            c.poll(t, true);
            n += 1;
        }
        assert!(c.addrs().len() <= MOST_ADDRS);
    };
    for n in 0..good.len() {
        for x in [1, 0x7f, 0x80, 0xff] {
            let mut m = good.clone();
            m[n] ^= x;
            let mut c = new();
            c.receive(0, &router(m, R1, "ff02::1", 255));
            run(&mut c);
        }
    }
    // The same for what a server says.
    let (mut c, t) = bound();
    let (_, m) = next(&mut c);
    let ns = opt(23, &ip("2001:db8::53").octets());
    let reply = answer(7, &m.1, SERVER, &[ia(100, 200, &[address(A, 600, 1000), opt(13, &[0, 0])]), ns]);
    let data = &reply[54..];
    for n in 0..data.len() {
        for x in [0, 1, 0x7f, 0x80, 0xff] {
            let (mut c, _) = bound();
            c.poll(t + 100 * S, true);
            let mut m = data.to_vec();
            m[8..12].copy_from_slice(&{
                let mut c2 = [7, 0, 0, 0];
                c2[1..].copy_from_slice(&c.dhcp.number());
                c2
            });
            m[n] ^= x;
            if x == 0 {
                m.truncate(n.max(8));
                let len = m.len() as u16;
                m[4..6].copy_from_slice(&len.to_be_bytes());
            }
            m[6..8].fill(0);
            c.receive(t + 100 * S, &packet(R1, c.link_local(), 17, 64, m, 6));
            run(&mut c);
        }
    }
    // And noise.
    let mut c = new();
    for i in 0..20_000 {
        let mut f = if i % 2 == 0 { whole.clone() } else { reply.clone() };
        for _ in 0..rand() % 8 {
            let at = rand() as usize % f.len();
            f[at] = rand() as u8;
        }
        f.truncate(rand() as usize % (f.len() + 1));
        c.receive(i, &f);
        c.poll(i, true);
    }
}

#[test]
fn a_flood_has_bounds() {
    let mut c = new();
    for i in 0..300u32 {
        let all: Vec<_> = (0..20).map(|n| prefix(&std::format!("2001:db8:{i:x}:{n:x}::"), 64, ONLINK | AUTO, EVER, EVER)).collect();
        advertise(&mut c, u64::from(i), &std::format!("fe80::{:x}", i + 1), ra(M | O, 1800, &all));
        c.poll(u64::from(i), true);
    }
    assert_eq!((c.addrs().len(), c.prefixes.len(), c.routers.len()), (MOST_SLAAC, MOST_PREFIXES, MOST_ROUTERS));
}
