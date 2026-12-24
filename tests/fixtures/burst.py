"""A network that sends the guest many frames at once, for the Ochre test suite.

The network card of the guest is connected to this program (QEMU's `-netdev socket`: every frame
after its length). Nobody answers DHCP, so the guest takes 10.0.2.15. Prints `NETDEV=...`, what
QEMU has to be told, and then `ready`.

A ping of the guest to 10.0.2.2 is answered with BURST pings at once, and itself only when the guest
has answered them all: one frame that its card loses, and the ping gets no reply.
"""
import socket
import struct
import sys

BURST = 200
MAC = bytes.fromhex("020000000001")
HOST = bytes([10, 0, 2, 2])
ARP, IP = b"\x08\x06", b"\x08\x00"


def checksum(b):
    s = sum(struct.unpack(f">{len(b) // 2}H", b))
    while s >> 16:
        s = (s & 0xFFFF) + (s >> 16)
    return struct.pack(">H", s ^ 0xFFFF)


def ping(mac, to, kind, rest):
    """An echo request (8) or reply (0) as it goes to QEMU; `rest` is what follows the checksum."""
    data = bytes([kind, 0]) + checksum(bytes([kind, 0]) + rest) + rest
    head = struct.pack(">BBHHHBB", 0x45, 0, 20 + len(data), 0, 0, 64, 1)
    f = mac + MAC + IP + head + checksum(head + HOST + to) + HOST + to + data
    return struct.pack(">I", len(f)) + f


def serve(conn):
    stream = conn.makefile("rb")
    asked, missing = b"", set()
    while len(head := stream.read(4)) == 4:
        f = stream.read(struct.unpack(">I", head)[0])
        mac = f[6:12]
        if f[12:14] == ARP and f[20:22] == b"\0\x01" and f[38:42] == HOST:
            answer = mac + MAC + ARP + b"\0\x01\x08\0\x06\x04\0\x02" + MAC + HOST + f[22:32]
            conn.sendall(struct.pack(">I", len(answer)) + answer)
        elif f[12:14] == IP and f[23] == 1 and f[30:34] == HOST:
            guest, rest = f[26:30], f[38 : 14 + struct.unpack(">H", f[16:18])[0]]
            if f[34] == 8:
                asked, missing = rest, set(range(BURST))
                conn.sendall(b"".join(ping(mac, guest, 8, struct.pack(">HH", 0xB0B0, i)) for i in range(BURST)))
            elif rest[:2] == b"\xb0\xb0" and missing:
                missing.discard(struct.unpack(">H", rest[2:4])[0])
                if not missing:
                    conn.sendall(ping(mac, guest, 0, asked))
                elif len(missing) % 50 == 0:
                    sys.stderr.write(f"burst: {len(missing)} of {BURST} not answered yet\n")


def main():
    srv = socket.create_server(("127.0.0.1", 0))
    print(f"NETDEV=socket,connect=127.0.0.1:{srv.getsockname()[1]}", flush=True)
    print("ready", flush=True)
    while True:
        conn, _ = srv.accept()
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            serve(conn)
        except OSError:
            pass


if __name__ == "__main__":
    main()
