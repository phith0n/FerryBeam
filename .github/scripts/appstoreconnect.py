#!/usr/bin/env python3
"""App Store Connect calls that the release workflow makes from a Linux runner, where waiting costs a tenth of
what it costs on a macOS runner (docs/development/releasing.md, "Automated release").

  appstoreconnect.py notarization <submission id>
      Waits, at most an hour, until Apple's notary service has accepted a submission.

  appstoreconnect.py export-compliance <bundle id> <version> <build number>
      Waits, at most an hour, until App Store Connect has processed an uploaded iPhone build, then answers its
      export-compliance question the way docs/development/releasing.md ("iOS") gives it: the app uses standard
      encryption algorithms of its own, no proprietary ones, and is not offered on the French store.

The API key comes from APP_STORE_CONNECT_ISSUER_ID, APP_STORE_CONNECT_KEY_ID and APP_STORE_CONNECT_PRIVATE_KEY.
Only the standard library and the openssl command are used. Any failure exits non-zero with a "::error::" line.
"""

import base64
import json
import os
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

API = "https://api.appstoreconnect.apple.com/v1"
NOTARY = "https://appstoreconnect.apple.com/notary/v2/submissions/"

# What the export-compliance declaration says about FerryBeam (docs/architecture/security.md).
DESCRIPTION = (
    "FerryBeam shares text and files between one person's own devices. It encrypts its connections (QUIC with "
    "TLS 1.3) and the content end to end, using only standard algorithms (X25519, Ed25519, ChaCha20-Poly1305, "
    "AES-256-GCM, SHA-256, BLAKE3) from open-source libraries. It contains no proprietary cryptography."
)


def fail(message):
    print(f"::error::{message}", flush=True)
    sys.exit(1)


def b64(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


class Client:
    def __init__(self):
        for name in ("APP_STORE_CONNECT_ISSUER_ID", "APP_STORE_CONNECT_KEY_ID", "APP_STORE_CONNECT_PRIVATE_KEY"):
            if not os.environ.get(name):
                fail(f"{name} is not configured")
        self.issuer = os.environ["APP_STORE_CONNECT_ISSUER_ID"]
        self.key_id = os.environ["APP_STORE_CONNECT_KEY_ID"]
        fd, self.key = tempfile.mkstemp(suffix=".p8")
        with os.fdopen(fd, "w") as f:
            f.write(os.environ["APP_STORE_CONNECT_PRIVATE_KEY"].strip() + "\n")

    def close(self):
        os.remove(self.key)

    def token(self):
        # A JWT signed with the API key (ES256), valid for 15 minutes.
        now = int(time.time())
        head = b64(json.dumps({"alg": "ES256", "kid": self.key_id, "typ": "JWT"}).encode())
        body = b64(json.dumps({"iss": self.issuer, "iat": now, "exp": now + 900,
                               "aud": "appstoreconnect-v1"}).encode())
        der = subprocess.run(["openssl", "dgst", "-sha256", "-sign", self.key], input=f"{head}.{body}".encode(),
                             capture_output=True, check=True).stdout
        # openssl gives SEQUENCE { INTEGER r, INTEGER s }; a JWT wants r and s as 32 bytes each.
        i, parts = (2 if der[1] < 0x80 else 2 + (der[1] & 0x7F)), []
        for _ in range(2):
            n = der[i + 1]
            parts.append(der[i + 2: i + 2 + n].lstrip(b"\0").rjust(32, b"\0"))
            i += 2 + n
        return f"{head}.{body}.{b64(b''.join(parts))}"

    def call(self, method, url, body=None, missing_ok=False):
        """The JSON answer, or None for a network error or a server error (worth asking again).
        With missing_ok, a 404 answers {} instead of failing."""
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(url, data=data, method=method,
                                     headers={"Authorization": "Bearer " + self.token(),
                                              "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                text = r.read().decode()
                return json.loads(text) if text else {}
        except urllib.error.HTTPError as e:
            detail = e.read().decode()[:1000]
            if missing_ok and e.code == 404:
                print(f"{method} {url}: HTTP 404, going on without it", flush=True)
                return {}
            if e.code >= 500:
                print(f"{method} {url}: HTTP {e.code}, trying again later", flush=True)
                return None
            fail(f"{method} {url}: HTTP {e.code} {detail}")
        except (urllib.error.URLError, TimeoutError) as e:
            print(f"{method} {url}: no answer ({e}), trying again later", flush=True)
            return None

    def must(self, method, url, body=None, missing_ok=False):
        for _ in range(5):
            answer = self.call(method, url, body, missing_ok)
            if answer is not None:
                return answer
            time.sleep(10)
        fail(f"{method} {url}: no answer after five tries")


def wait(what, check, interval):
    """Calls check() every `interval` seconds until it returns something other than None, for at most an hour."""
    deadline = time.time() + 3600
    while True:
        result = check()
        if result is not None:
            return result
        if time.time() > deadline:
            fail(f"{what}: still not done after an hour")
        time.sleep(interval)


def notarization(asc, submission):
    def check():
        answer = asc.call("GET", NOTARY + submission)
        status = answer["data"]["attributes"]["status"] if answer else "no answer"
        print(time.strftime("%H:%M:%S"), status, flush=True)
        if status == "Accepted":
            return status
        if status in ("Invalid", "Rejected"):
            log = asc.call("GET", NOTARY + submission + "/logs")
            if log:
                try:
                    with urllib.request.urlopen(log["data"]["attributes"]["developerLogUrl"], timeout=60) as r:
                        print(r.read().decode())
                except Exception as e:
                    print("no log:", e)
            fail(f"notarization: {status}")
        return None

    wait("notarization", check, 30)


def export_compliance(asc, bundle, version, number):
    apps = asc.must("GET", f"{API}/apps?filter[bundleId]={bundle}")["data"]
    app = next((a["id"] for a in apps if a["attributes"]["bundleId"] == bundle), None)
    if not app:
        fail(f"no app {bundle} in App Store Connect")

    # The build appears some minutes after the upload and is then processed.
    def processed():
        answer = asc.call("GET", f"{API}/builds?filter[app]={app}&filter[version]={number}"
                                 f"&filter[preReleaseVersion.version]={version}&filter[preReleaseVersion.platform]=IOS")
        builds = answer["data"] if answer else []
        state = builds[0]["attributes"]["processingState"] if builds else "not there yet"
        print(time.strftime("%H:%M:%S"), f"build {version} ({number}):", state, flush=True)
        if state in ("FAILED", "INVALID"):
            fail(f"App Store Connect could not process build {version} ({number}): {state}")
        return builds[0] if state == "VALID" else None

    build = wait("build processing", processed, 60)
    if build["attributes"].get("usesNonExemptEncryption") is not None:
        print("export compliance is already answered for this build")
        return

    # Reuse a declaration with the same answers; make one the first time. (The app's own
    # /apps/{id}/appEncryptionDeclarations answers 404 although it is documented.)
    declarations = asc.must("GET", f"{API}/appEncryptionDeclarations?filter[app]={app}&filter[platform]=IOS&limit=200",
                            missing_ok=True).get("data", [])
    same = [d for d in declarations
            if d["attributes"].get("containsProprietaryCryptography") is False
            and d["attributes"].get("containsThirdPartyCryptography") is True
            and d["attributes"].get("availableOnFrenchStore") is False
            and d["attributes"].get("appEncryptionDeclarationState") in ("APPROVED", "IN_REVIEW", "CREATED")]
    same.sort(key=lambda d: d["attributes"]["appEncryptionDeclarationState"] != "APPROVED")
    if same:
        declaration = same[0]["id"]
        print("using declaration", declaration, same[0]["attributes"]["appEncryptionDeclarationState"])
    else:
        made = asc.must("POST", f"{API}/appEncryptionDeclarations", {"data": {
            "type": "appEncryptionDeclarations",
            "attributes": {"appDescription": DESCRIPTION, "availableOnFrenchStore": False,
                           "containsProprietaryCryptography": False, "containsThirdPartyCryptography": True},
            "relationships": {"app": {"data": {"type": "apps", "id": app}}}}})
        declaration = made["data"]["id"]
        print("made declaration", declaration, made["data"]["attributes"].get("appEncryptionDeclarationState"))

    asc.must("PATCH", f"{API}/builds/{build['id']}", {"data": {
        "type": "builds", "id": build["id"],
        "attributes": {"usesNonExemptEncryption": True},
        "relationships": {"appEncryptionDeclaration": {"data": {"type": "appEncryptionDeclarations",
                                                                "id": declaration}}}}})
    after = asc.must("GET", f"{API}/builds/{build['id']}")["data"]["attributes"]
    if after.get("usesNonExemptEncryption") is not True:
        fail(f"the build still shows usesNonExemptEncryption={after.get('usesNonExemptEncryption')}")
    print(f"export compliance answered for {version} ({number})")


def main():
    args = sys.argv[1:]
    if args[:1] == ["notarization"] and len(args) == 2:
        job = lambda asc: notarization(asc, args[1])
    elif args[:1] == ["export-compliance"] and len(args) == 4:
        job = lambda asc: export_compliance(asc, *args[1:])
    else:
        fail(f"usage: {sys.argv[0]} notarization <id> | export-compliance <bundle id> <version> <build number>")
    asc = Client()
    try:
        job(asc)
    finally:
        asc.close()


if __name__ == "__main__":
    main()
