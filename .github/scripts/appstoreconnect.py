#!/usr/bin/env python3
"""App Store Connect calls that the release workflow makes from a Linux runner, where waiting costs a tenth of
what it costs on a macOS runner (docs/development/releasing.md, "Automated release").

  appstoreconnect.py notarization <submission id>
      Waits, at most an hour, until Apple's notary service has accepted a submission.

  appstoreconnect.py export-compliance <bundle id> <version> <build number>
      Waits, at most an hour, until App Store Connect has processed an uploaded iPhone build, then answers its
      export-compliance question the way docs/development/releasing.md ("iOS") gives it: the app uses standard
      encryption algorithms of its own, no proprietary ones, and is not offered on the French store. That answer
      needs no encryption declaration (Apple accepts one only for proprietary cryptography or the French store),
      so the build is only marked as using encryption, and the build is read again, for up to a minute, until it
      shows the answer. If App Store Connect refuses or the build never shows the answer, the run is not failed:
      a warning says to answer the question by hand. A warning says the same once the build has not been ready
      for five minutes, since the question can often be answered in TestFlight before this job sees the build.
      The log shows what App Store Connect returned: the app's newest builds while this one is missing, the
      build's attributes once it is processed, and the answer to the request.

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


def fail(message):
    print(f"::error::{message}", flush=True)
    sys.exit(1)


def summary(line):
    """A line in the run's summary page, when running in GitHub Actions."""
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if path:
        with open(path, "a") as f:
            f.write(line + "\n")


class Refused(Exception):
    """App Store Connect answered a request with a 4xx error (asked for with refusal_ok)."""

    def __init__(self, code, detail):
        super().__init__(f"HTTP {code} {detail}")
        self.code = code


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

    def call(self, method, url, body=None, missing_ok=False, refusal_ok=False):
        """The JSON answer, or None for a network error or a server error (worth asking again).
        With missing_ok, a 404 answers {} instead of failing; with refusal_ok, a 4xx raises Refused."""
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
            if refusal_ok and e.code < 500:
                raise Refused(e.code, detail)
            if e.code >= 500:
                print(f"{method} {url}: HTTP {e.code}, trying again later", flush=True)
                return None
            fail(f"{method} {url}: HTTP {e.code} {detail}")
        except (urllib.error.URLError, TimeoutError) as e:
            print(f"{method} {url}: no answer ({e}), trying again later", flush=True)
            return None

    def must(self, method, url, body=None, missing_ok=False, refusal_ok=False):
        for _ in range(5):
            answer = self.call(method, url, body, missing_ok, refusal_ok)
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


def attributes(build):
    """A build's attributes as one line for the log, without the address of its icon."""
    return json.dumps({k: v for k, v in (build or {}).get("attributes", {}).items() if k != "iconAssetToken"},
                      sort_keys=True)


def export_compliance(asc, bundle, version, number):
    apps = asc.must("GET", f"{API}/apps?filter[bundleId]={bundle}")["data"]
    app = next((a["id"] for a in apps if a["attributes"]["bundleId"] == bundle), None)
    if not app:
        fail(f"no app {bundle} in App Store Connect")

    # Standard algorithms, not on the French store: no encryption declaration to attach.
    manual = (f"answer export compliance for {version} ({number}) by hand in App Store Connect (TestFlight, the "
              "build, Manage): standard encryption algorithms, not available in France")
    started = time.time()
    shown = {"newest": None, "hint": False}

    def newest():
        """For the log only: the builds App Store Connect lists for the app, whatever their version."""
        try:
            answer = asc.call("GET", f"{API}/builds?filter[app]={app}&sort=-uploadedDate&limit=5", refusal_ok=True)
        except Refused as e:
            return f"not listed ({str(e)[:200]})"
        if answer is None:
            return "no answer"
        return ", ".join(f"{b['attributes'].get('version')} {b['attributes'].get('processingState')} "
                         f"uploaded {b['attributes'].get('uploadedDate')}" for b in answer["data"]) or "none"

    # The build appears some minutes after the upload and is then processed.
    def processed():
        answer = asc.call("GET", f"{API}/builds?filter[app]={app}&filter[version]={number}"
                                 f"&filter[preReleaseVersion.version]={version}&filter[preReleaseVersion.platform]=IOS")
        builds = answer["data"] if answer else []
        state = (builds[0]["attributes"]["processingState"] if builds
                 else "no answer" if answer is None else "not there yet")
        print(time.strftime("%H:%M:%S"), f"build {version} ({number}):", state, flush=True)
        if state in ("FAILED", "INVALID"):
            fail(f"App Store Connect could not process build {version} ({number}): {state}")
        if state == "VALID":
            return builds[0]
        if answer is not None and not builds:
            listed = newest()
            if listed != shown["newest"]:
                shown["newest"] = listed
                print(f"  the app's newest builds in App Store Connect: {listed}", flush=True)
        if not shown["hint"] and time.time() - started >= 300:
            shown["hint"] = True
            print(f"::warning::build {version} ({number}) is still not ready for this job after five minutes. If "
                  f"TestFlight already shows it, you can {manual}; this job then finds it answered.", flush=True)
        return None

    build = wait("build processing", processed, 60)
    print("the build as App Store Connect gives it:", attributes(build), flush=True)
    if build["attributes"].get("usesNonExemptEncryption") is not None:
        print("export compliance is already answered for this build")
        summary(f"iPhone: export compliance was already answered for {version} ({number})")
        return

    try:
        answer = asc.must("PATCH", f"{API}/builds/{build['id']}", {"data": {
            "type": "builds", "id": build["id"], "attributes": {"usesNonExemptEncryption": True}}},
            refusal_ok=True)
    except Refused as e:
        print(f"App Store Connect refused the answer: {e}", flush=True)
        print(f"::warning::{manual}", flush=True)
        summary(f"iPhone: **{manual}** (App Store Connect refused the automatic answer)")
        return
    print("App Store Connect's answer to the request:", attributes(answer.get("data")), flush=True)

    # What was set can take a moment to show when the build is read again: read it for up to a minute.
    for attempt in range(6):
        if attempt:
            time.sleep(10)
        after = asc.must("GET", f"{API}/builds/{build['id']}")["data"]
        value = after["attributes"].get("usesNonExemptEncryption")
        print(time.strftime("%H:%M:%S"), f"the build shows usesNonExemptEncryption={value}", flush=True)
        if value is True:
            break
    else:
        print("the build as App Store Connect gives it:", attributes(after), flush=True)
        print(f"::warning::{manual}", flush=True)
        summary(f"iPhone: **{manual}** (the automatic answer did not stick)")
        return
    print(f"export compliance answered for {version} ({number})")
    summary(f"iPhone: export compliance answered for {version} ({number})")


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
