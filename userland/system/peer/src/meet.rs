//! Pairing from the side that asks. The code that both users compare comes from `peers::pair`.

use std::time::Duration;

use peers::wire::{Message, Why};
use peers::{hex, pair};

use crate::ask::{self, ANSWER_SECS, CONTROL, Near, State};
use crate::talk::{Fail, Wire};

/// So long the other machine has for each step without its user.
pub const STEP: Duration = Duration::from_secs(10);

pub fn nonce() -> pair::Nonce {
    let mut n = [0; 32];
    rt::random_fill(&mut n);
    n
}

/// Pairs with a machine: the name or key of one that is around, or `HOST[:PORT]`. `agrees` gets the
/// code and the name of the other machine and asks the user. Returns that name.
pub fn pair(with: &str, near: &[Near], agrees: impl FnOnce(&str, &str) -> bool) -> Result<String, String> {
    let own = State::get()?;
    let (line, address) = match ask::one(with, near.iter().map(|n| (n, n.name.as_str(), n.key))) {
        Ok(n) => (hex(&n.key), "-".to_owned()),
        Err(0) => {
            let (host, port) = ask::host_port(with).ok_or("this is neither the name of a machine nor an address")?;
            let address = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
            (address.clone(), address)
        }
        Err(n) => return Err(format!("{n} machines are called '{with}'; use the first digits of the key")),
    };
    let (key, file) = ask::open(&format!("meet {line}"))?;
    let key = peers::unhex(&key).ok_or("the service gave no key")?;
    let mut wire = Wire::local(file);
    let name = talk(&mut wire, &own, key, agrees).map_err(|e| e.to_string())?;
    ask::ask(CONTROL, &format!("add {} {address} {name}", hex(&key)))?;
    Ok(name)
}

fn talk(wire: &mut Wire, own: &State, key: peers::Key, agrees: impl FnOnce(&str, &str) -> bool) -> Result<String, Fail> {
    let keys = pair::Keys { asking: own.key, asked: key };
    wire.send(&Message::Pair { name: own.name.clone() })?;
    let Message::Commit { name, commitment } = wire.recv(STEP)? else { return Err(Fail::Odd) };
    let mine = nonce();
    wire.send(&Message::Nonce(mine))?;
    let Message::Nonce(theirs) = wire.recv(STEP)? else { return Err(Fail::Odd) };
    if !pair::fits(&keys, &theirs, &commitment) {
        return Err(Fail::Own("somebody may be between the machines: do not try again on this network".into()));
    }
    if !agrees(&pair::code(&keys, &mine, &theirs), &name) {
        let _ = wire.send(&Message::Refuse(Why::No));
        return Err(Fail::Own("not paired".into()));
    }
    wire.send(&Message::Same)?;
    match wire.recv(Duration::from_secs(ANSWER_SECS))? {
        Message::Same => Ok(name),
        _ => Err(Fail::Odd),
    }
}
