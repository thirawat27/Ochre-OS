"""Makes the certificates, keys and lists in this folder, for the tests of the crate `tls` only.

    python make.py

They are valid from 2026 to 2126; the tests bring their own clock.
"""
import datetime
import os

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, ed25519, rsa
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

HERE = os.path.dirname(os.path.abspath(__file__))
START = datetime.datetime(2026, 1, 1, tzinfo=datetime.timezone.utc)
DAY = datetime.timedelta(days=1)
END = START + 36500 * DAY
SHA256 = hashes.SHA256()
PEM, DER = serialization.Encoding.PEM, serialization.Encoding.DER
PKCS8, OLD = serialization.PrivateFormat.PKCS8, serialization.PrivateFormat.TraditionalOpenSSL


def write(name, data):
    with open(os.path.join(HERE, name), "wb") as f:
        f.write(data)


def name(cn):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, cn)])


def key(name, k, form=PKCS8, lock=serialization.NoEncryption()):
    write(name + ".key", k.private_bytes(PEM, form, lock))


def authority(cn):
    k = ec.generate_private_key(ec.SECP256R1())
    usage = x509.KeyUsage(False, False, False, False, False, True, True, False, False)
    c = x509.CertificateBuilder().subject_name(name(cn)).issuer_name(name(cn)).public_key(k.public_key())
    c = c.serial_number(1).not_valid_before(START).not_valid_after(END)
    c = c.add_extension(x509.BasicConstraints(True, None), True).add_extension(usage, True)
    return k, c.sign(k, SHA256)


CA_KEY, CA = authority("Test CA")
OTHER_KEY, OTHER = authority("Test CA")
write("ca.pem", CA.public_bytes(PEM))


def cert(file, k, serial, hosts=(), use=ExtendedKeyUsageOID.SERVER_AUTH, end=END, lists=()):
    c = x509.CertificateBuilder().subject_name(name(file)).issuer_name(CA.subject).public_key(k.public_key())
    c = c.serial_number(serial).not_valid_before(START).not_valid_after(end)
    c = c.add_extension(x509.ExtendedKeyUsage([use]), False)
    if hosts:
        c = c.add_extension(x509.SubjectAlternativeName([x509.DNSName(h) for h in hosts]), False)
    if lists:
        points = [x509.DistributionPoint([x509.UniformResourceIdentifier(u) for u in lists], None, None, None)]
        c = c.add_extension(x509.CRLDistributionPoints(points), False)
    write(file + ".pem", c.sign(CA_KEY, SHA256).public_bytes(PEM))


def crl(file, k, serials, end, form=DER):
    c = x509.CertificateRevocationListBuilder().issuer_name(CA.subject).last_update(START).next_update(end)
    c = c.add_extension(x509.CRLNumber(1), False)
    c = c.add_extension(x509.AuthorityKeyIdentifier.from_issuer_public_key(k.public_key()), False)
    for s in serials:
        c = c.add_revoked_certificate(x509.RevokedCertificateBuilder().serial_number(s).revocation_date(START).build())
    write(file, c.sign(k, SHA256).public_bytes(form))


server = ec.generate_private_key(ec.SECP256R1())
key("server", server)
cert("server", server, 10, ["a.test", "b.test"])
cert("listed", server, 11, ["a.test"], end=START + 365 * DAY, lists=["ldap://crl.test/x", "http://crl.test/list.crl"])
cert("short", server, 12, ["a.test"], end=START + 7 * DAY - datetime.timedelta(seconds=1))

client = ExtendedKeyUsageOID.CLIENT_AUTH
for n, (file, k, form) in enumerate(
    [
        ("p256", ec.generate_private_key(ec.SECP256R1()), OLD),
        ("p384", ec.generate_private_key(ec.SECP384R1()), OLD),
        ("p256-pkcs8", ec.generate_private_key(ec.SECP256R1()), PKCS8),
        ("p384-pkcs8", ec.generate_private_key(ec.SECP384R1()), PKCS8),
        ("ed25519", ed25519.Ed25519PrivateKey.generate(), PKCS8),
        ("rsa", rsa.generate_private_key(65537, 2048), OLD),
        ("rsa-pkcs8", rsa.generate_private_key(65537, 3072), PKCS8),
        ("rsa-small", rsa.generate_private_key(65537, 1024), PKCS8),
    ]
):
    key(file, k, form)
    cert(file, k, 20 + n, use=client)
    if file == "p256":
        key("locked", k, PKCS8, serialization.BestAvailableEncryption(b"secret"))
        key("locked-old", k, OLD, serialization.BestAvailableEncryption(b"secret"))

crl("good.crl", CA_KEY, [99], END)
crl("revoked.crl", CA_KEY, [10, 11], END)
crl("revoked.crl.pem", CA_KEY, [10, 11], END, PEM)
crl("old.crl", CA_KEY, [99], START + DAY)
crl("old-revoked.crl", CA_KEY, [10, 11], START + DAY)
crl("forged.crl", OTHER_KEY, [99], END)
