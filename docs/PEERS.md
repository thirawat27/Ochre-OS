# Other machines

Computers with Ochre on one network find each other without a server. Two that were paired once can
send each other files, read each other's shared folder, and run commands on each other with the
password of an account there. Every machine is client and server alike: the same service
(`userland/system/peer`, the program `peerd`) runs on all of them.

It is off until the user switches it on, in Settings (Other machines) or with `peer on`; before that
nothing listens. It stays on over a restart.

```sh
peer on
peer list                        # who is around, and who is paired
peer pair kitchen                # both screens show a code; both users confirm it
peer send kitchen letter.txt pictures
peer share /home/Music           # for all paired machines, only to read
peer ls kitchen
peer get kitchen song.mp3 /home/Music
remote -l user kitchen           # a shell there
remote -l user kitchen ls -l     # one command
peer unpair kitchen
peer off
```

Questions of others come as a small window; without a desktop `peer requests` lists them and `peer
answer NUMBER yes` answers; a system that was installed without the desktop has the service too.
Received files are in `/home/Received`.

There is **no relay and no way through routers**. Across the internet only an address given by the
user works, `peer pair HOST:PORT`, and TCP port 4150 of the other machine must be reachable there.

## Who may do what

| | Sees the name and key | May ask to pair | Send, shared folder | Commands |
|---|---|---|---|---|
| Everybody on the network | yes | yes, 3 times in 10 minutes, all together | no | no |
| A paired machine | yes | | yes; the user is asked about each thing that is sent | with name and password of an account, not root; 5 wrong ones in 10 minutes |

On the machine itself root and the user of the desktop (uid 1000) use the service; other accounts
are refused.

## Trust

Each machine makes a private Ed25519 key at the first start, in `/home/.ochre/peer/key`, which only
root can read. Its public key is what others know it by; names are only for people, and two machines
may have the same one. All connections are TLS 1.3 (rustls) with the bare public keys on both sides
(RFC 7250): each side proves that it has its key, and whoever connects to a paired machine goes on
only with exactly the key of that machine. There are no certificates and no authorities.

At the first meeting the keys are unknown, so the two people compare a code of six digits. It is the
numeric comparison of Bluetooth's Secure Simple Pairing (Core Specification, Volume 2, Part H,
7.2.1): the machine that was asked commits to a random number, the other one sends its own, and only
then the first number is shown. The code is made from both keys and both numbers. Somebody between
the machines has other keys, cannot choose them to fit, and has one chance in a million at each try.
A pairing is kept only after both users have said yes.

`peer unpair` ends it on this machine at once. If a machine loses its key (a new `/home`), it is a
new machine: the others refuse it until they are paired again.

## Messages

**Announcements** are UDP datagrams to port 4150, to 255.255.255.255 and ff02::1, each minute and
after a change: `OchrePr1`, one byte (1: who is there?), the TCP port (2 bytes), the public key
(32), the name (60 at most). Numbers have the low byte first. Nobody can trust them; they only say
where to try.

**Connections** are TLS 1.3 to TCP port 4150 with the protocol name `ochre-peer/1`. Inside, a
message is one byte for its kind, the length of the rest (4 bytes, 32 KiB at most), and the rest
(`libs/net/peers/src/wire.rs`). A connection does one thing:

| First message | Then |
|---|---|
| `Pair` name | `Commit` name, commitment; `Nonce`; `Nonce`; `Same` from both when their users agree |
| `Send` name, folder?, files, bytes | `Go` after the user agreed; for each file `Entry` path, size; `Have` how much is there already and its SHA-256; `Start` where; `Data` …; at the end `End` and `Done` with the name it got |
| `List` path | `Item` name, folder?, size …; `End` |
| `Get` path | `Send`, and on as above without a question |
| `Run` user, password, command, terminal?, size | `Go`; `Data`, `Errors`, `Size`, `End` both ways; `Exit` code |

`Refuse` with a reason can be the answer to everything; `Alive` keeps a quiet connection open.

## Limits

Everything that comes from the network is taken to be hostile.

| | |
|---|---|
| Connections from others | 16, 4 from one address; the handshake has 10 seconds |
| A message | 32 KiB, checked before memory is taken; anything left over or unknown ends the connection |
| A connection that stands still | ends after 60 seconds, one with nothing to do after 150 |
| Machines that are remembered | 64 paired, 64 seen |
| Questions to the user | 4 at once, 2 minutes each; 10 offers of one machine in 10 minutes |
| Something that is sent | 100,000 files, folders 32 deep, paths of 1024 bytes; 16 MiB of the disk stay free |
| Commands | 8 at once |

- Names of files with `/`, `\`, control characters, `.` or `..`, and absolute paths are refused by the
  receiver, and so is something hidden, unless it is inside a folder. It collects a file or folder in a hidden folder of its own and moves it to
  its place at the end, under another name (`letter (2).txt`) if there is one already. Nothing is
  overwritten, links are neither sent nor made, and nothing received can be run (mode 0644).
- What broke off goes on at the next try if its beginning is still the same; after a week it is
  deleted.
- Of the shared folder others see files and folders, no links and nothing hidden. Only a folder below
  `/home` or `/usb` can be shared.

## Processes

| | Runs as | Does |
|---|---|---|
| `peerd` | root | keeps the key and the pairings in files that only root can read (mode 0600), answers `peer` and Settings, starts the others. It reads nothing from the network |
| `peerd net` | uid 1000, in a sandbox: the network, `/home/Received`, and the shared folder to read | everything on the network. If it is taken over, the attacker has this machine's key, those two folders, and what passes through |
| `peerd session` | root until the password was right, then that account | one command or shell |
| `peerd ask`, `pair`, `received` | uid 1000 | the windows |

Passwords are typed without being shown, are never arguments and never in a log.

## What this does not protect against

- Everybody on the network sees that this computer is there, its name and its public key, and so can
  recognize it on another network. They also see when and how much is sent, though not what.
- A stranger can use up the three requests to pair, and so keep others from pairing for ten minutes.
  Enough connections keep paired machines out for as long as they last.
- Users who confirm a code without comparing it.
- A paired machine that is evil or taken over: it can read the shared folder, offer files (nobody
  checks what is in them), try five passwords in ten minutes, and it learns the password that a user
  types into `remote` for it. Programs of the user there, and root there, can use the pairing.
- The service forgets its counts when it starts again.
- The key is not encrypted on the disk: whoever has the disk has it.
