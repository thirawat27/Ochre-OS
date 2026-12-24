"""Local HTTPS servers for the Ochre test suite.

Creates a test CA and server certificates in --certs (once), then serves a
small page on 127.0.0.1 (the guest reaches it as 10.0.2.2) from several
servers, one per variant, each on a free port. Prints `<VARIANT>_PORT=<port>`
for each and then `ready`:

  TLS13_PORT       TLS 1.3 only, valid certificate for 10.0.2.2
  TLS12_PORT       TLS 1.2 only, valid certificate
  EXPIRED_PORT     certificate expired yesterday
  WRONGNAME_PORT   certificate for another host name
  SELFSIGNED_PORT  certificate not issued by the test CA
  REVOKED_PORT     certificate that the list `ca.crl` names
  LISTED_PORT      certificate that only the list named in it (on another port) names
  UNLISTED_PORT    the same, but the list does not name this one
  NOLIST_PORT      certificate that names a list which is not there
  CLIENT_PORT      wants a client certificate of the test CA (`client.pem`, with its key)

The guest trusts the test CA once `ca.pem` is in /home/certs, and refuses what
it has revoked once `ca.crl` is there, too.
"""
import argparse
import datetime
import http.server
import ipaddress
import os
import socketserver
import ssl
import sys
import tempfile
import threading

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID

GUEST_VIEW_OF_HOST = "10.0.2.2"
PAGE = b"<html><body><h1>Ochre TLS test</h1><p>ochre-tls-ok</p></body></html>\n"


NOW = datetime.datetime.now(datetime.timezone.utc)
DAY = datetime.timedelta(days=1)


def name(cn):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, cn)])


def write(path, key, cert):
    with open(path + ".key", "wb") as f:
        f.write(key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    with open(path + ".pem", "wb") as f:
        f.write(cert.public_bytes(serialization.Encoding.PEM))


def make_certs(d):
    now, day = NOW, DAY
    ca_key = ec.generate_private_key(ec.SECP256R1())
    ca = (
        x509.CertificateBuilder()
        .subject_name(name("Ochre Test CA"))
        .issuer_name(name("Ochre Test CA"))
        .public_key(ca_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - day)
        .not_valid_after(now + 3650 * day)
        .add_extension(x509.BasicConstraints(ca=True, path_length=None), critical=True)
        .add_extension(x509.KeyUsage(False, False, False, False, False, True, True, False, False), critical=True)
        .sign(ca_key, hashes.SHA256())
    )
    write(os.path.join(d, "ca"), ca_key, ca)

    def leaf(file, sans, not_before, not_after, issuer_key, issuer):
        key = ec.generate_private_key(ec.SECP256R1())
        alt = [x509.IPAddress(ipaddress.ip_address(s)) if s[0].isdigit() else x509.DNSName(s) for s in sans]
        cert = (
            x509.CertificateBuilder()
            .subject_name(name(sans[0]))
            .issuer_name(issuer.subject if issuer is not None else name(sans[0]))
            .public_key(key.public_key())
            .serial_number(x509.random_serial_number())
            .not_valid_before(not_before)
            .not_valid_after(not_after)
            .add_extension(x509.SubjectAlternativeName(alt), critical=False)
            .add_extension(x509.ExtendedKeyUsage([x509.oid.ExtendedKeyUsageOID.SERVER_AUTH]), critical=False)
            .sign(issuer_key if issuer is not None else key, hashes.SHA256())
        )
        write(os.path.join(d, file), key, cert)

    def client():
        key = ec.generate_private_key(ec.SECP256R1())
        cert = (
            x509.CertificateBuilder()
            .subject_name(name("Ochre Test User"))
            .issuer_name(ca.subject)
            .public_key(key.public_key())
            .serial_number(x509.random_serial_number())
            .not_valid_before(now - day)
            .not_valid_after(now + 365 * day)
            .add_extension(x509.ExtendedKeyUsage([x509.oid.ExtendedKeyUsageOID.CLIENT_AUTH]), critical=False)
            .sign(ca_key, hashes.SHA256())
        )
        write(os.path.join(d, "client"), key, cert)
        # One file for both, the way curl takes it.
        with open(os.path.join(d, "client.key"), "rb") as k, open(os.path.join(d, "client.pem"), "ab") as f:
            f.write(k.read())

    leaf("good", [GUEST_VIEW_OF_HOST, "localhost"], now - day, now + 365 * day, ca_key, ca)
    leaf("expired", [GUEST_VIEW_OF_HOST], now - 30 * day, now - day, ca_key, ca)
    leaf("wrongname", ["not-this-host.example"], now - day, now + 365 * day, ca_key, ca)
    leaf("selfsigned", [GUEST_VIEW_OF_HOST], now - day, now + 365 * day, None, None)
    leaf("revoked", [GUEST_VIEW_OF_HOST], now - day, now + 365 * day, ca_key, ca)
    client()


def load(path):
    with open(path + ".key", "rb") as k, open(path + ".pem", "rb") as c:
        return serialization.load_pem_private_key(k.read(), None), x509.load_pem_x509_certificate(c.read())


def revoke(d, serials):
    """A list of the test CA (DER)."""
    ca_key, ca = load(os.path.join(d, "ca"))
    b = x509.CertificateRevocationListBuilder().issuer_name(ca.subject).last_update(NOW - DAY).next_update(NOW + 30 * DAY)
    b = b.add_extension(x509.CRLNumber(1), critical=False)
    b = b.add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(ca_key.public_key()), critical=False)
    for s in serials:
        b = b.add_revoked_certificate(x509.RevokedCertificateBuilder().serial_number(s).revocation_date(NOW - DAY).build())
    return b.sign(ca_key, hashes.SHA256()).public_bytes(serialization.Encoding.DER)


def make_listed(d, new):
    """Certificates that say where the list is: made at every start, as the port is another one."""
    ca_key, ca = load(os.path.join(d, "ca"))
    lists = {}

    class Lists(Handler):
        def do_GET(self):
            self.answer(200 if self.path in lists else 404, "application/pkix-crl", lists.get(self.path, b""))

    srv = Server(("127.0.0.1", 0), Lists)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    serials = {}
    for file, path in [("listed", "/ca.crl"), ("unlisted", "/ca.crl"), ("nolist", "/none.crl")]:
        key = ec.generate_private_key(ec.SECP256R1())
        where = x509.UniformResourceIdentifier(f"http://{GUEST_VIEW_OF_HOST}:{srv.server_address[1]}{path}")
        cert = (
            x509.CertificateBuilder()
            .subject_name(name(file))
            .issuer_name(ca.subject)
            .public_key(key.public_key())
            .serial_number(x509.random_serial_number())
            .not_valid_before(NOW - DAY)
            .not_valid_after(NOW + 90 * DAY)
            .add_extension(x509.SubjectAlternativeName([x509.IPAddress(ipaddress.ip_address(GUEST_VIEW_OF_HOST))]), critical=False)
            .add_extension(x509.CRLDistributionPoints([x509.DistributionPoint([where], None, None, None)]), critical=False)
            .sign(ca_key, hashes.SHA256())
        )
        serials[file] = cert.serial_number
        write(os.path.join(new, file), key, cert)
    lists["/ca.crl"] = revoke(d, [serials["listed"]])


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        sys.stderr.write("tls_server: " + (fmt % args) + "\n")

    def answer(self, status, kind, body):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        who = self.connection.getpeercert() or {}
        names = [v for part in who.get("subject", ()) for k, v in part if k == "commonName"]
        self.answer(200, "text/html", f"hello {names[0]}\n".encode() if names else PAGE)


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request, client_address):
        # Refused handshakes are what several variants are for.
        sys.stderr.write(f"tls_server: connection from {client_address} failed: {sys.exc_info()[1]}\n")


def serve(d, cert, version, ca=None):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = version or ssl.TLSVersion.TLSv1_2
    ctx.maximum_version = version or ssl.TLSVersion.TLSv1_3
    ctx.load_cert_chain(os.path.join(d, cert + ".pem"), os.path.join(d, cert + ".key"))
    if ca:
        ctx.verify_mode = ssl.CERT_REQUIRED
        ctx.load_verify_locations(ca)
    srv = Server(("127.0.0.1", 0), Handler)
    srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv.server_address[1]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--certs", required=True)
    a = ap.parse_args()
    os.makedirs(a.certs, exist_ok=True)
    if not os.path.exists(os.path.join(a.certs, "client.pem")):
        make_certs(a.certs)
    with open(os.path.join(a.certs, "ca.crl"), "wb") as f:
        f.write(revoke(a.certs, [load(os.path.join(a.certs, "revoked"))[1].serial_number]))
    for var, cert, version in [
        ("TLS13_PORT", "good", ssl.TLSVersion.TLSv1_3),
        ("TLS12_PORT", "good", ssl.TLSVersion.TLSv1_2),
        ("EXPIRED_PORT", "expired", None),
        ("WRONGNAME_PORT", "wrongname", None),
        ("SELFSIGNED_PORT", "selfsigned", None),
        ("REVOKED_PORT", "revoked", None),
    ]:
        print(f"{var}={serve(a.certs, cert, version)}", flush=True)
    print(f"CLIENT_PORT={serve(a.certs, 'good', None, os.path.join(a.certs, 'ca.pem'))}", flush=True)
    with tempfile.TemporaryDirectory() as new:
        make_listed(a.certs, new)
        for var, cert in [("LISTED_PORT", "listed"), ("UNLISTED_PORT", "unlisted"), ("NOLIST_PORT", "nolist")]:
            print(f"{var}={serve(new, cert, None)}", flush=True)
    print("ready", flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
