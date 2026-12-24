"""An IPv6-only network for the Ochre test suite: two routers and a DHCPv6 server.

The network card of the guest is connected to this program (QEMU's
`-netdev socket`: every frame after its length). Nobody answers DHCP for IPv4.
Prints `NETDEV=...`, what QEMU has to be told, and then `ready`.

  fe80::1  the better router, M and O flags; 2001:db8:1::/64 for long and
           2001:db8:2::/64 for 25 s, not advertised after the first seconds
           and as one that nothing new should use
  fe80::2  a router of low preference with 2001:db8:3::/64
  DHCPv6   2001:db8:d::100, to be renewed after 5 s; the name server
           2001:db8:1::53, which knows only the IPv6 address of router.test
  [2001:db8:3:1::80]:8080  a web server behind the routers. It answers 200 if
           the guest does what the path says, otherwise 404:
    /one      comes from 2001:db8:1::/64 through fe80::1. The destination has
              more in common with 2001:db8:3::/64, but fe80::2 has that one
    /renewed  the address from DHCPv6 has been renewed
    /bye      the first router goes away
    /two      comes from 2001:db8:3::/64 through fe80::2
"""
import ipaddress
import socket
import struct
import sys
import threading
import time


def ip(s):
    return ipaddress.IPv6Address(s).packed


def log(text):
    sys.stderr.write(f"ipv6_router: {text}\n")


R1, R2 = ip("fe80::1"), ip("fe80::2")
MACS = {R1: bytes.fromhex("020000000001"), R2: bytes.fromhex("020000000002")}
NAMES, WEB, HOST = ip("2001:db8:1::53"), ip("2001:db8:3:1::80"), ip("2001:db8:1::1")
LEASED = ip("2001:db8:d::100")
SERVER_ID = bytes.fromhex("00030001020000000001")
ICMP, TCP, UDP = 58, 6, 17
SUM_AT = {ICMP: 2, TCP: 16, UDP: 6}


def checksum(src, dst, kind, data):
    b = src + dst + struct.pack(">II", len(data), kind) + data
    b += b"\0" * (len(b) % 2)
    s = sum(struct.unpack(f">{len(b) // 2}H", b))
    while s >> 16:
        s = (s & 0xFFFF) + (s >> 16)
    return s ^ 0xFFFF


def option(code, data):
    return struct.pack(">HH", code, len(data)) + data


def options(b):
    found = {}
    while b:
        code, n = struct.unpack(">HH", b[:4])
        found[code] = b[4 : 4 + n]
        b = b[4 + n :]
    return found


class Network:
    def __init__(self, conn):
        self.conn = conn
        self.lock = threading.Lock()
        self.guest = None
        self.gone = False
        self.renewed = False
        self.streams = {}

    def send(self, mac, to_mac, src, dst, kind, data, hops=64):
        at = SUM_AT[kind]
        data = data[:at] + b"\0\0" + data[at + 2 :]
        data = data[:at] + struct.pack(">H", checksum(src, dst, kind, data) or 0xFFFF) + data[at + 2 :]
        f = to_mac + mac + b"\x86\xdd" + struct.pack(">IHBB", 6 << 28, len(data), kind, hops) + src + dst + data
        with self.lock:
            self.conn.sendall(struct.pack(">I", len(f)) + f)

    def advertise(self, src):
        def prefix(p, valid, preferred=86400):
            return struct.pack(">BBBBIII", 3, 4, 64, 0xC0, valid, preferred, 0) + ip(p)

        if src == R1:
            flags, life = 0xC0, 0 if self.gone else 1800
            told = prefix("2001:db8:1::", 86400)
            # Not only the first time: a computer that starts slowly has not heard that one.
            if not self.renewed:
                told += prefix("2001:db8:2::", 25, 0)
        else:
            flags, life, told = 0x18, 1800, prefix("2001:db8:3::", 86400)
        data = struct.pack(">BBHBBHII", 134, 0, 0, 64, flags, life, 0, 0) + told
        self.send(MACS[src], bytes.fromhex("333300000001"), src, ip("ff02::1"), ICMP, data, 255)

    def frame(self, f):
        if len(f) < 54 or f[12:14] != b"\x86\xdd":
            return
        n, kind, _ = struct.unpack(">HBB", f[18:22])
        to_mac, mac, src, dst, data = f[:6], f[6:12], f[22:38], f[38:54], f[54 : 54 + n]
        if kind not in SUM_AT:
            return
        if checksum(src, dst, kind, data) != 0:
            log("a frame with a wrong checksum")
            return
        router = next((r for r, m in MACS.items() if m == to_mac), R1)
        if kind == ICMP and data[0] == 133:
            log(f"asked for routers by {ipaddress.IPv6Address(src)}")
            self.advertise(R1)
            self.advertise(R2)
        elif kind == ICMP and data[0] == 135:
            asked = data[8:24]
            if asked in (R1, R2, NAMES, HOST):
                own = MACS.get(asked, MACS[R1])
                self.send(own, mac, asked, src, ICMP, struct.pack(">BBHI", 136, 0, 0, 0xE0000000) + asked + b"\x02\x01" + own, 255)
        elif kind == ICMP and data[0] == 128:
            self.send(MACS[router], mac, dst, src, ICMP, b"\x81" + data[1:])
        elif kind == UDP:
            sport, dport = struct.unpack(">HH", data[:4])
            answer = None
            if dport == 547:
                answer, reply_from = self.dhcp(data[8:]), R1
            elif dport == 53 and dst == NAMES:
                answer, reply_from = self.name(data[8:]), NAMES
            if answer:
                self.send(MACS[R1], mac, reply_from, src, UDP, struct.pack(">HHHH", dport, sport, 8 + len(answer), 0) + answer)
        elif kind == TCP and dst == WEB:
            self.web(router, mac, src, data)

    def dhcp(self, m):
        o = options(m[4:])
        log(f"DHCPv6 message {m[0]}")
        if m[0] not in (1, 3, 5, 6) or 3 not in o:
            return None
        if m[0] in (3, 5) and o.get(2) != SERVER_ID:
            return None
        self.renewed |= m[0] == 5
        address = option(5, LEASED + struct.pack(">II", 60, 120))
        ia = option(3, o[3][:4] + struct.pack(">II", 5, 40) + address)
        return bytes([2 if m[0] == 1 else 7]) + m[1:4] + option(1, o[1]) + option(2, SERVER_ID) + ia + option(23, NAMES)

    def name(self, q):
        end = q.index(b"\0", 12) + 5
        known = q[12:end] == b"\x06router\x04test\0\0\x1c\0\x01"
        log(f"asked for the name {q[12:end - 4]}")
        code = 0x8180 if q[12:].startswith(b"\x06router\x04test\0") else 0x8183
        head = q[:2] + struct.pack(">HHHHH", code, 1, int(known), 0, 0) + q[12:end]
        return head + (b"\xc0\x0c\0\x1c\0\x01" + struct.pack(">IH", 60, 16) + HOST if known else b"")

    def web(self, router, mac, src, t):
        """As much of TCP as a page needs on a cable that loses nothing."""
        sport, dport, seq, ack, off, flags = struct.unpack(">HHIIBB", t[:14])
        body = t[(off >> 4) * 4 :]
        key = (src, sport)

        def reply(my_seq, my_ack, f, data=b""):
            head = struct.pack(">HHIIBBHHH", dport, sport, my_seq & 0xFFFFFFFF, my_ack & 0xFFFFFFFF, 5 << 4, f, 32768, 0, 0)
            self.send(MACS[router], mac, WEB, src, TCP, head + data)

        if flags & 4:
            self.streams.pop(key, None)
        elif dport != 8080:
            reply(0, seq + 1, 0x14)
        elif flags & 2:
            self.streams[key] = b""
            reply(1000, seq + 1, 0x12)
        elif key in self.streams and body:
            self.streams[key] += body
            if b"\r\n\r\n" not in self.streams[key]:
                reply(1001, seq + len(body), 0x10)
                return
            path = self.streams[key].split(b" ")[1].decode()
            good = self.path(path, router, src)
            log(f"{path} from {ipaddress.IPv6Address(src)} through {ipaddress.IPv6Address(router)}: {good}")
            page = f"HTTP/1.1 {'200 OK' if good else '404 Not Found'}\r\nContent-Length: 3\r\nConnection: close\r\n\r\nok\n"
            self.streams[key] = b""
            reply(1001, seq + len(body), 0x19, page.encode())
        elif flags & 1:
            reply(ack, seq + 1, 0x10)
            self.streams.pop(key, None)

    def path(self, path, router, src):
        prefix = src[:8]
        if path == "/one":
            return router == R1 and prefix == ip("2001:db8:1::")[:8]
        if path == "/two":
            return router == R2 and prefix == ip("2001:db8:3::")[:8]
        if path == "/renewed":
            return self.renewed
        if path == "/bye":
            self.gone = True
            self.advertise(R1)
            return True
        return False

    def run(self):
        def repeat():
            while True:
                time.sleep(10)
                try:
                    self.advertise(R1)
                    self.advertise(R2)
                except OSError:
                    return

        threading.Thread(target=repeat, daemon=True).start()
        stream = self.conn.makefile("rb")
        while len(head := stream.read(4)) == 4:
            f = stream.read(struct.unpack(">I", head)[0])
            try:
                self.frame(f)
            except (IndexError, KeyError, ValueError, struct.error) as e:
                log(f"cannot read a frame: {e!r}")


def main():
    srv = socket.create_server(("127.0.0.1", 0))
    print(f"NETDEV=socket,connect=127.0.0.1:{srv.getsockname()[1]}", flush=True)
    print("ready", flush=True)
    while True:
        conn, _ = srv.accept()
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            Network(conn).run()
        except OSError:
            pass


if __name__ == "__main__":
    main()
