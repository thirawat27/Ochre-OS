"""A small mailbox for the Ochre test suite: IMAP and SMTP on 127.0.0.1 (the guest reaches it as
10.0.2.2). Nothing leaves this computer: what is sent goes into the inbox of the one account.

Prints `<NAME>_PORT=<port>` for each server and then `ready`:

  IMAPS_PORT    IMAP, encrypted from the start
  IMAP_PORT     IMAP that begins the encryption with STARTTLS and lets nobody in before
  SMTPS_PORT    SMTP, encrypted from the start
  SMTP_PORT     SMTP with STARTTLS
  BADMAIL_PORT  IMAP with a certificate that was not issued by the test CA

The account is `me@example.com` with the password `ochre-mail`. The test CA and the certificates in
--certs are made by `tls_server.py`. With --plain nothing is encrypted, to look at the program on this computer.
"""
import argparse
import base64
import os
import re
import socketserver
import ssl
import sys
import threading

USER, PASSWORD = b"me@example.com", b"ochre-mail"
LOCK = threading.Lock()


def eml(sender, subject, date, rest):
    return (f"From: {sender}\r\nTo: Me <me@example.com>, somchai@example.com\r\nSubject: {subject}\r\nDate: {date}\r\n"
            f"Message-ID: <{abs(hash(subject)) % 10**9}@example.com>\r\nMIME-Version: 1.0\r\n").encode() + rest


def coded(text, charset="utf-8", way="B"):
    raw = text.encode({"TIS-620": "cp874"}.get(charset, charset))
    if way == "B":
        return f"=?{charset}?B?{base64.b64encode(raw).decode()}?="
    return f"=?{charset}?Q?{''.join(f'={b:02X}' for b in raw)}?="


THAI = "สวัสดีครับ\r\n\r\nพรุ่งนี้ประชุมสิบโมงเช้าที่ห้องใหญ่ ฝากเตรียมเอกสารสรุปยอดขายของเดือนที่แล้วมาด้วยนะครับ\r\n\r\nขอบคุณครับ\r\nสมชาย\r\n"
HTML = ("<html><head><style>p{color:red}</style><script>steal()</script></head><body><h1>Your order</h1>"
        "<p>It is <b>on its way</b> &amp; arrives on Friday.</p><img src='http://spy.example/p.gif' alt='Box'>"
        "<ul><li>Tea</li><li>Cups</li></ul><p><a href='https://shop.example/track?id=7'>Follow it</a></p></body></html>")
PDF = base64.encodebytes(b"%PDF-1.4 ochre\n" * 900).replace(b"\n", b"\r\n")

MAILS = [eml("News <news@example.com>", f"Letter number {n}", f"{n % 27 + 1} Nov 2026 08:{n % 60:02}:00 +0000", f"Content-Type: text/plain\r\n\r\nThis is letter {n}.\r\n".encode()) for n in range(1, 61)]
MAILS += [
    eml("Shop <shop@example.com>", "Your order is on its way", "Tue, 22 Dec 2026 12:00:00 +0000",
        b"Content-Type: text/html; charset=utf-8\r\n\r\n" + HTML.encode() + b"\r\n"),
    eml("Jane Doe <jane@example.com>", "The report, with a long subject that does not fit into the list of messages", "Wed, 23 Dec 2026 09:30:00 +0000",
        b"Content-Type: multipart/mixed; boundary=xx\r\n\r\n--xx\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHello,\r\n\r\nhere is the report. More is at https://example.com/reports/2026?part=2.\r\n\r\n> Can you send it today?\r\n> Thank you\r\n\r\nJane\r\n"
        b"--xx\r\nContent-Type: application/pdf\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename*=utf-8''%E0%B8%A3%E0%B8%B2%E0%B8%A2%E0%B8%87%E0%B8%B2%E0%B8%99.pdf\r\n\r\n" + PDF + b"--xx--\r\n"),
    eml(coded("สมชาย ใจดี", "TIS-620") + " <somchai@example.com>", coded("นัดประชุมพรุ่งนี้", "TIS-620", "Q"), "Thu, 24 Dec 2026 02:15:00 +0000",
        b"Content-Type: text/plain; charset=TIS-620\r\nContent-Transfer-Encoding: base64\r\n\r\n" + base64.encodebytes(THAI.encode("cp874"))),
]


class Mailbox:
    def __init__(self):
        self.next = 1
        self.uses = {"INBOX": "", "Drafts": "\\Drafts", "Sent": "\\Sent", "Trash": "\\Trash", "&DgcOMg4Z-": ""}
        self.boxes = {name: [] for name in self.uses}
        for m in MAILS:
            self.add("INBOX", m, set() if len(self.boxes["INBOX"]) > 58 else {"\\Seen"})

    def add(self, box, raw, flags):
        self.boxes[box].append([self.next, set(flags), raw])
        self.next += 1


BOX = Mailbox()


def quoted(b):
    return b.decode("utf-8", "replace").strip('"').replace('\\"', '"').replace("\\\\", "\\")


class Talk(socketserver.StreamRequestHandler):
    """A connection that may become encrypted."""

    def setup(self):
        self.secure = self.server.context is not None and not self.server.starttls
        if self.secure:
            self.request = self.server.context.wrap_socket(self.request, server_side=True)
        super().setup()

    def encrypt(self):
        self.request = self.connection = self.server.context.wrap_socket(self.request, server_side=True)
        self.rfile, self.wfile = self.request.makefile("rb"), self.request.makefile("wb", 0)
        self.secure = True

    def say(self, *lines):
        for l in lines:
            self.wfile.write((l if isinstance(l, bytes) else l.encode()) + b"\r\n")


class Imap(Talk):
    def command(self):
        """The words of a command. Texts that come on their own (`{12}`) are among them."""
        words = []
        while True:
            line = self.rfile.readline(1 << 16)
            if not line:
                return None
            line = line.rstrip(b"\r\n")
            m = re.search(rb"\{(\d+)\}$", line)
            words += re.findall(rb'"(?:[^"\\]|\\.)*"|\([^)]*\)|[^ ]+', line[: m.start()] if m else line)
            if not m:
                return words
            self.say("+ go on")
            words.append(self.rfile.read(int(m[1])))

    def can(self):
        plain = self.server.context is not None and not self.secure
        return "IMAP4rev1 " + ("STARTTLS LOGINDISABLED" if plain else "MOVE UIDPLUS")

    def handle(self):
        self.box = None
        self.known = False
        self.say("* OK Ochre test mailbox")
        while words := self.command():
            tag, what = words[0].decode("ascii", "replace"), words[1].upper().decode("ascii", "replace")
            if what == "UID" and len(words) > 2:
                what += " " + words[2].upper().decode("ascii", "replace")
                words = words[1:]
            if what == "LOGOUT":
                self.say("* BYE", f"{tag} OK bye")
                return
            with LOCK:
                end = self.do(what, words[2:])
            sys.stderr.write(f"mail_server: {what} {end}\n")
            self.say(f"{tag} {end}")
            if what == "STARTTLS":
                self.encrypt()

    def do(self, what, args):
        if what == "CAPABILITY":
            self.say("* CAPABILITY " + self.can())
            return "OK done"
        if what == "STARTTLS":
            return "OK go"
        if what == "LOGIN":
            if "LOGINDISABLED" in self.can():
                return "NO not without encryption"
            self.known = (quoted(args[0]).encode(), quoted(args[1]).encode()) == (USER, PASSWORD)
            return "OK in" if self.known else "NO [AUTHENTICATIONFAILED] Wrong name or password"
        if not self.known:
            return "BAD log in first"
        if what == "LIST":
            self.say(*[f'* LIST (\\HasNoChildren {u}) "/" "{n}"' for n, u in BOX.uses.items()])
            return "OK done"
        if what in ("STATUS", "SELECT", "APPEND"):
            name = quoted(args[0])
            if name not in BOX.boxes:
                return "NO there is no such folder"
            box = BOX.boxes[name]
            if what == "STATUS":
                self.say(f'* STATUS "{name}" (UNSEEN {sum(chr(92) + "Seen" not in m[1] for m in box)})')
            elif what == "SELECT":
                self.box = box
                self.say(f"* {len(box)} EXISTS")
            else:
                BOX.add(name, args[-1], {"\\Seen"})
            return "OK done"
        if self.box is None:
            return "BAD open a folder first"
        if what in ("FETCH", "UID FETCH"):
            spec = args[0].decode()
            whole = b"BODY.PEEK[])" in b" ".join(args)
            for n, m in enumerate(self.box, 1):
                at = n if what == "FETCH" else m[0]
                parts = [[int(x) for x in p.split(":")] for p in spec.split(",")]
                if any(p[0] <= at <= p[-1] for p in parts):
                    raw = m[2] if whole else m[2].split(b"\r\n\r\n", 1)[0] + b"\r\n\r\n"
                    label = "BODY[]" if whole else "BODY[HEADER.FIELDS (FROM TO CC REPLY-TO SUBJECT DATE MESSAGE-ID CONTENT-TYPE)]"
                    self.say(f"* {n} FETCH (UID {m[0]} FLAGS ({' '.join(sorted(m[1]))}) RFC822.SIZE {len(m[2])} INTERNALDATE \"24-Dec-2026 02:15:00 +0000\" {label} {{{len(raw)}}}".encode(), raw + b")")
            return "OK done"
        if what == "UID SEARCH":
            text = quoted(args[-1])
            hits = [m[0] for m in self.box if ("\\Deleted" in m[1] if text == "DELETED" else self.has(m[2], text))]
            self.say("* SEARCH " + " ".join(map(str, hits)))
            return "OK done"
        found = [m for m in self.box if m[0] == int(args[0])] if args else []
        if what == "UID STORE":
            flags = set(args[2].decode().strip("()").split())
            for m in found:
                m[1] = m[1] | flags if args[1].startswith(b"+") else m[1] - flags
            return "OK done"
        if what == "UID MOVE":
            for m in found:
                self.box.remove(m)
                BOX.add(quoted(args[1]), m[2], m[1])
            return "OK done"
        if what == "UID EXPUNGE":
            self.box[:] = [m for m in self.box if m not in found or "\\Deleted" not in m[1]]
            return "OK done"
        return "BAD what?"

    @staticmethod
    def has(raw, text):
        import email
        import email.policy
        m = email.message_from_bytes(raw, policy=email.policy.default)
        body = m.get_body(("plain", "html"))
        try:
            all_ = f"{m['subject']} {m['from']} {body.get_content() if body else ''}"
        except (LookupError, UnicodeError):
            all_ = str(m["subject"])
        return text.lower() in all_.lower()


class Smtp(Talk):
    def handle(self):
        known, sender, to = False, None, []
        self.say("220 Ochre test mail")
        while line := self.rfile.readline(1 << 16):
            line = line.rstrip(b"\r\n")
            what = line.split(b" ")[0].upper()
            plain = self.server.context is not None and not self.secure
            if what == b"EHLO":
                self.say("250-here", "250-SIZE 30000000", "250 STARTTLS" if plain else "250 AUTH PLAIN LOGIN")
            elif what == b"STARTTLS" and plain:
                self.say("220 go")
                self.encrypt()
            elif line.upper().startswith(b"AUTH PLAIN ") and not plain:
                known = base64.b64decode(line[11:]) == b"\0" + USER + b"\0" + PASSWORD
                self.say("235 in" if known else "535 5.7.8 Wrong name or password")
            elif not known and what in (b"MAIL", b"RCPT", b"DATA"):
                self.say("530 log in first")
            elif what == b"MAIL":
                sender, to = line[10:], []
                self.say("250 ok")
            elif what == b"RCPT":
                if b"nobody@" in line:
                    self.say("550 5.1.1 There is nobody of that name")
                else:
                    to.append(line[8:])
                    self.say("250 ok")
            elif what == b"DATA" and sender and to:
                self.say("354 go on")
                raw = b""
                while (l := self.rfile.readline(1 << 16)) not in (b".\r\n", b""):
                    raw += l[1:] if l.startswith(b".") else l
                with LOCK:
                    BOX.add("INBOX", raw, set())
                sys.stderr.write(f"mail_server: a message for {len(to)}\n")
                self.say("250 queued")
            elif what == b"QUIT":
                self.say("221 bye")
                return
            else:
                self.say("500 what?")


class Server(socketserver.ThreadingMixIn, socketserver.TCPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, handler, context, starttls):
        self.context, self.starttls = context, starttls
        super().__init__(("127.0.0.1", 0), handler)

    def handle_error(self, request, client_address):
        # A refused handshake is what one of them is for.
        sys.stderr.write(f"mail_server: connection failed: {sys.exc_info()[1]}\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--certs", default=".")
    ap.add_argument("--plain", action="store_true")
    args = ap.parse_args()

    def context(name):
        if args.plain:
            return None
        c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        c.load_cert_chain(os.path.join(args.certs, name + ".pem"), os.path.join(args.certs, name + ".key"))
        return c

    if not args.plain:
        import tls_server
        os.makedirs(args.certs, exist_ok=True)
        if not os.path.exists(os.path.join(args.certs, "client.pem")):
            tls_server.make_certs(args.certs)
    good = context("good")
    for name, handler, ctx, starttls in [
        ("IMAPS", Imap, good, False),
        ("IMAP", Imap, good, True),
        ("SMTPS", Smtp, good, False),
        ("SMTP", Smtp, good, True),
        ("BADMAIL", Imap, context("selfsigned"), False),
    ]:
        s = Server(handler, ctx, starttls)
        threading.Thread(target=s.serve_forever, daemon=True).start()
        print(f"{name}_PORT={s.server_address[1]}", flush=True)
    print("ready", flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
