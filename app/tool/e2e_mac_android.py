#!/usr/bin/env python3
"""End-to-end test: a computer (the macOS app, or the command-line end) <-> an
Android phone over adb. Standard library only, so it also runs on Linux.

    python3 app/tool/e2e_mac_android.py [--peer mac|cli] [--stages pair_m2p,files,...]

The computer side is either
  * `--peer mac` (default): the macOS app built WITH test hooks
    (build_test_hooks_macos.sh -> app/build/hooks/macos/FerryBeam.app), driven by
    launch options (--data-dir, --join, --send-file, --auto-accept ...), or
  * `--peer cli`: the `ferrybeam` command-line end (`cargo build --release -p
    ferrybeam-cli`), driven by its JSON commands (`run`, `ticket`, `accept`,
    `join`, `text`, `send`, `timeline`, `confirm-relay`).
The phone runs the Android release build WITH test hooks
(build_test_hooks.sh -> app/build/hooks/app-release-hooks.apk), driven by the
`fb_args` intent extra. That build is the separate app app.ferrybeam.dev
("FerryBeam Dev"); the real FerryBeam (app.ferrybeam) on the phone is never
installed, cleared, started or stopped. Received files live inside the app, so
their size and SHA-256 come from the dev app's test-hook log
(`FB_TEST download progress ...`, `FB_TEST download done ... sha256=...`).

Stages (default: all, in this order):
  pair_m2p    fresh phone data; the computer writes a ticket, the phone joins
              (--join=); text both ways
  files       computer -> phone file and phone -> computer file (the phone
              generates a deterministic file, the computer regenerates it);
              SHA-256 must match
  resume_m2p  computer -> phone; the phone app is force-stopped mid-way,
              restarted, the download must finish; SHA-256
  resume_p2m  phone -> computer; the computer app is killed mid-way,
              restarted, the download must finish; SHA-256
  pair_p2m    the other direction: the phone (own --data-dir, --auto-accept)
              writes a ticket, a fresh computer instance joins; text both ways
  security    static checks of the NORMAL release APK (app.ferrybeam: package
              name, no hook strings in libapp.so, Kotlin compiled without
              hooks); it is not installed, so its behaviour on the phone is
              not tested. On the dev app: file:// and own-provider shares are
              refused (the same code as in the normal app).
`files`, `resume_m2p` and `resume_p2m` need the pairing from `pair_m2p`; it is
added automatically when they are selected.

Every transfer records the path it took (`via=direct|relay` from the test
hooks / the core's `done_path`), the speed, and each side's peer-state
changes. Phone and computer are expected to be on DIFFERENT networks (hole
punching or relay), so the default files are small and the timeouts generous.

Results: <work>/summary.txt (one `RESULT <stage>: PASS|FAIL` line per stage,
with time and path) and <work>/summary.json; filtered logs with public
addresses masked go to <work>/evidence/ (or --evidence DIR).

Only app.ferrybeam.dev is touched on the phone (install / uninstall, pm clear,
pm grant, am start, am force-stop, its own logcat lines); its data (and the
received test files with it) is cleared at the end, tickets written to
Download/FerryBeam are removed.
"""
from __future__ import annotations

import argparse
import base64
import array
import datetime as dt
import hashlib
import json
import os
import plistlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import zipfile
from pathlib import Path

# Never touch FerryBeam's official relay or server. The app is the test-hooks
# build, which never does; the CLI instances inherit this variable (an unset
# relay setting then means iroh's public relays, an unset server none).
# e2e_ios.py imports this module, so it applies there too.
os.environ["FERRYBEAM_NO_OFFICIAL_SERVICES"] = "1"

# The only package this script (and e2e_ios.py, which imports it) touches.
PKG = "app.ferrybeam.dev"
if PKG != "app.ferrybeam.dev":
    raise SystemExit(f"refusing to touch {PKG}")
# The Kotlin classes stay in package app.ferrybeam; only the application ID differs.
ACTIVITY = f"{PKG}/app.ferrybeam.MainActivity"
PHONE_DL = "/sdcard/Download/FerryBeam"
APP_DIR = Path(__file__).resolve().parent.parent
REPO = APP_DIR.parent
# Strings only the test-hook code contains; the AOT compiler drops them when
# FB_TEST_HOOKS is off.
HOOK_STRINGS = ["FB_TEST", "auto-accept", "send-generated", "ticket-out", "test-log", "TestHooks", "FakeBackend"]
ALL_STAGES = ["pair_m2p", "files", "resume_m2p", "resume_p2m", "pair_p2m", "security"]
NEEDS_PAIRING = {"files", "resume_m2p", "resume_p2m"}
# Only iroh's structured connection / path events, not all of iroh's debug
# output: enough to see hole punching and path switches.
DEFAULT_LOG = "iroh::_events=debug,ferrybeam_core=debug"



def received_path(data: Path, name: str) -> Path:
    """Where a received file (or its .fbpart) lives: <data>/files/received/
    <author>-<seq>/<name> (docs/architecture/file-transfer.md, "Layout"). Returns a path even when
    nothing is there yet (`exists()` tells)."""
    hits = sorted((data / "files" / "received").glob(f"*/{name}"))
    return hits[-1] if hits else data / "files" / "received" / name

class Fail(Exception):
    pass


class InstallFail(Fail):
    """adb install did not go through (e.g. a Play Protect dialog): nothing
    else on the phone can be tested in this run."""


# ----------------------------------------------------------------- helpers
_summary_path: Path | None = None
_summary_lock = threading.Lock()


def note(msg: str) -> None:
    line = f"{dt.datetime.now():%H:%M:%S} {msg}"
    print(line, flush=True)
    if _summary_path is not None:
        with _summary_lock, open(_summary_path, "a", encoding="utf-8") as f:
            f.write(line + "\n")


def wait_until(cond, seconds: float, interval: float = 0.5):
    """Polls `cond` until it returns something truthy (returned) or time runs
    out (None). Exceptions in `cond` count as "not yet" (adb hiccups)."""
    end = time.monotonic() + seconds
    while True:
        try:
            v = cond()
        except (OSError, subprocess.SubprocessError, ValueError):
            v = None
        if v:
            return v
        if time.monotonic() > end:
            return None
        time.sleep(interval)


def sha256(path: Path) -> str:
    if not path.is_file():
        return "missing"
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def random_file(path: Path, mib: int) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        for _ in range(mib):
            f.write(os.urandom(1 << 20))
    return path


def generated_file(path: Path, mib: int, seed: int) -> Path:
    """Same bytes as the app's `--send-generated=NAME:MiB:SEED`
    (lib/dev/test_file.dart: xorshift32, little-endian 32-bit words)."""
    path.parent.mkdir(parents=True, exist_ok=True)
    x = 0x9E3779B9 if seed == 0 else seed & 0xFFFFFFFF
    words = array.array("I", bytes(1 << 20))
    assert words.itemsize == 4
    swap = sys.byteorder != "little"
    with open(path, "wb") as f:
        for _ in range(mib):
            for i in range(len(words)):
                x ^= (x << 13) & 0xFFFFFFFF
                x ^= x >> 17
                x ^= (x << 5) & 0xFFFFFFFF
                words[i] = x
            if swap:
                out = array.array("I", words)
                out.byteswap()
                f.write(out.tobytes())
            else:
                f.write(words.tobytes())
    return path


_PRIVATE_V4 = re.compile(r"\b(\d{1,3})\.(\d{1,3})\.\d{1,3}\.\d{1,3}\b")
_GLOBAL_V6 = re.compile(r"\b(2[0-9a-fA-F]{3}:[0-9a-fA-F]{1,4}):[0-9a-fA-F:]{3,}")


def mask(s: str) -> str:
    """Public addresses stay out of evidence files: public IPv4 keeps its first
    two octets, global IPv6 its first two groups. Private ranges stay."""

    def v4(m: re.Match) -> str:
        a, b = int(m.group(1)), int(m.group(2))
        private = a in (10, 127) or (a == 192 and b == 168) or (a == 172 and 16 <= b <= 31) or (a == 169 and b == 254)
        return m.group(0) if private else f"{a}.{b}.x.x"

    return _GLOBAL_V6.sub(r"\1:x:x", _PRIVATE_V4.sub(v4, s))


# --- pairing tickets: `ferrybeam:pair:<base64url protobuf PairTicket>`
# (crates/ferrybeam-core/src/ticket.rs, proto.rs): 1 host bytes, 2 relay_url,
# 3 repeated direct_addrs, 4 secret bytes, 5 expires_at_ms varint.
TICKET_PREFIX = "ferrybeam:pair:"


def _varint(b: bytes, i: int) -> tuple[int, int]:
    v = s = 0
    while True:
        c = b[i]
        i += 1
        v |= (c & 0x7F) << s
        s += 7
        if c < 0x80:
            return v, i


def _put_varint(v: int) -> bytes:
    out = bytearray()
    while True:
        c = v & 0x7F
        v >>= 7
        out.append(c | (0x80 if v else 0))
        if not v:
            return bytes(out)


def ticket_fields(ticket: str) -> list[tuple[int, int, bytes | int]]:
    body = ticket.strip()[len(TICKET_PREFIX):]
    b = base64.urlsafe_b64decode(body + "=" * (-len(body) % 4))
    out, i = [], 0
    while i < len(b):
        key, i = _varint(b, i)
        field, wire = key >> 3, key & 7
        if wire == 2:
            n, i = _varint(b, i)
            out.append((field, wire, b[i:i + n]))
            i += n
        elif wire == 0:
            v, i = _varint(b, i)
            out.append((field, wire, v))
        else:
            raise ValueError(f"unexpected wire type {wire} in ticket")
    return out


def ticket_info(ticket: str) -> dict:
    """What a joiner can dial: the relay URL and how many direct addresses
    (without printing them: they go into summaries)."""
    f = ticket_fields(ticket)
    relay = next((v.decode() for n, _, v in f if n == 2 and v), None)
    addrs = [v.decode() for n, _, v in f if n == 3]
    public = [a for a in addrs if mask(a) != a]
    return {"relay": relay, "addrs": len(addrs), "public_addrs": len(public)}


def ticket_with_relay(ticket: str, relay: str | None, drop_direct: bool = False) -> str:
    """The same ticket with `relay` as its relay URL (None keeps the current
    one) and optionally without direct addresses (the secret, host and expiry
    are unchanged; the ticket carries no signature)."""
    fields = ticket_fields(ticket)
    if relay is None:
        relay = next((v.decode() for n, _, v in fields if n == 2 and v), "")
    parts = []
    for n, w, v in fields:
        if n == 2 or (n == 3 and drop_direct):
            continue
        if n == 3 and not any(p[0] == 2 for p in parts):
            parts.append((2, 2, relay.encode()))
        parts.append((n, w, v))
    if not any(p[0] == 2 for p in parts):
        parts.append((2, 2, relay.encode()))
    parts.sort(key=lambda p: p[0])
    raw = b"".join(_put_varint(n << 3 | w) + (_put_varint(len(v)) + v if w == 2 else _put_varint(v))
                   for n, w, v in parts)
    return TICKET_PREFIX + base64.urlsafe_b64encode(raw).decode().rstrip("=")


def home_relay(log: str) -> str | None:
    """The newest home relay reported in a log: the core's "home relay
    connected" line (app core log), or iroh's own (logcat with --log=iroh=debug)."""
    m = last_match(log, r"home relay connected url=(\S+)|home is now relay (\S+?),")
    return (m.group(1) or m.group(2)) if m else None


def core_log_path(data_dir: Path) -> Path:
    """The app's persistent core log (always written; docs/development/app.md,
    "Logs and connection diagnostics")."""
    return data_dir / "logs" / "ferrybeam.log"


def copy_core_log(data_dir: Path, dest: Path) -> Path:
    """Copies an instance's core log next to the other evidence."""
    src = core_log_path(data_dir)
    if src.exists():
        shutil.copyfile(src, dest)
    return dest


def hook_strings(apk: Path) -> list[str]:
    with zipfile.ZipFile(apk) as z:
        data = z.read("lib/arm64-v8a/libapp.so")
    return [s for s in HOOK_STRINGS if s.encode() in data]


# With FB_TEST_HOOKS=false R8 keeps only the "ignoring launch options" branch
# of MainActivity; with hooks that branch is dead code and dropped. So the
# string in the dex files shows which value BuildConfig.FB_TEST_HOOKS had.
KOTLIN_NO_HOOKS_MARKER = b"ignoring launch options"


def kotlin_without_hooks(apk: Path) -> bool:
    with zipfile.ZipFile(apk) as z:
        return any(KOTLIN_NO_HOOKS_MARKER in z.read(n) for n in z.namelist() if re.fullmatch(r"classes\d*\.dex", n))


def apk_package(apk: Path) -> str:
    """Package name via aapt2 from the Android SDK ("?" without it)."""
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    tools = sorted(Path(sdk).glob("build-tools/*/aapt2")) if sdk else []
    if not tools:
        return "?"
    out = subprocess.run([str(tools[-1]), "dump", "badging", str(apk)], capture_output=True, text=True).stdout
    m = re.match(r"package: name='([^']+)'", out)
    return m.group(1) if m else "?"


def android_security(ph: "Phone", default_apk: Path, hooks_apk: Path, log_name: str) -> tuple[bool, list[str]]:
    """The normal APK is checked statically only: installing it would replace
    the phone owner's FerryBeam. The share filter is checked on the dev app
    (same code): file://, its androidx-startup provider and its FileProvider
    must all be refused."""
    details: list[str] = []
    default_pkg, hooks_pkg = apk_package(default_apk), apk_package(hooks_apk)
    in_default, in_hooks = hook_strings(default_apk), hook_strings(hooks_apk)
    kt_default, kt_hooks = kotlin_without_hooks(default_apk), kotlin_without_hooks(hooks_apk)
    details.append(f"normal APK package={default_pkg}, hook strings {in_default}, Kotlin without hooks={kt_default}; "
                   f"hooks APK package={hooks_pkg}, hook strings {len(in_hooks)}/{len(HOOK_STRINGS)}, "
                   f"Kotlin without hooks={kt_hooks}")
    details.append("the normal APK is NOT installed (it would replace the owner's app.ferrybeam): "
                   "its behaviour on the phone is not verified")
    ph.reset()
    ph.start_log(log_name)
    time.sleep(1)
    for uri in (f"file:///data/user/0/{PKG}/files/kek.bin", f"content://{PKG}.androidx-startup/x",
                f"content://{PKG}.files/received/x"):
        ph.sh(f"am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM "
              f"'{uri}' -n {ACTIVITY}")
        time.sleep(3)
    time.sleep(2)
    ph.stop_log()
    refused = len(re.findall(r"refused 1 shared item", ph.log()))
    details.append(f"dev app: shares refused={refused} of 3")
    ph.force_stop()
    ok = (default_pkg in ("app.ferrybeam", "?") and hooks_pkg in (PKG, "?") and not in_default and bool(in_hooks)
          and kt_default and not kt_hooks and refused == 3)
    return ok, details


def last_match(text: str, pattern: str) -> re.Match | None:
    m = None
    for m in re.finditer(pattern, text):
        pass
    return m


_DONE_RE = r"download done {name} size=(\d+) elapsed_ms=(\w+) MiB/s=([\d.?]+) via=(\w+)"
_SHA_RE = r"download done {name} .*? sha256=([0-9a-f]{{64}}|missing|error:\S+)"
_PROGRESS_RE = r"download progress {name} received=(\d+) total=(\d+)"


def hook_done(text: str, name: str) -> dict | None:
    """The test hooks' `download done NAME size=.. elapsed_ms=.. MiB/s=.. via=..`."""
    m = last_match(text, _DONE_RE.format(name=re.escape(name)))
    if not m:
        return None
    ms = int(m.group(2)) if m.group(2).isdigit() else None
    return {"via": m.group(4), "rate": rate(int(m.group(1)), ms), "elapsed_ms": ms}


def rate(size: int, ms: int | None) -> str:
    """Throughput for the summary, readable on a slow relay too."""
    if not ms:
        return "?"
    kib = size / 1024 / (ms / 1000)
    return f"{kib / 1024:.1f} MiB/s" if kib >= 1024 else f"{kib:.0f} KiB/s"


def peer_states(text: str) -> list[str]:
    """Connection states the test hooks logged, in order, deduplicated runs."""
    out: list[str] = []
    for m in re.finditer(r"FB_TEST (?:peer \S+ is (\w+)|peer .+ connected via (\w+))", text):
        s = m.group(1) or m.group(2)
        if not out or out[-1] != s:
            out.append(s)
    return out


# ----------------------------------------------------------------- phone
class Phone:
    def __init__(self, serial: str | None, adb: str, work: Path):
        # No serial: adb picks ANDROID_SERIAL or the only connected device.
        self.sel = ["-s", serial] if serial else []
        self.adb_bin = adb
        self.work = work
        self.logcat: subprocess.Popen | None = None
        self.log_path: Path | None = None
        self.logs: list[Path] = []

    def adb(self, *args: str, timeout: float = 60) -> subprocess.CompletedProcess:
        return subprocess.run([self.adb_bin, *self.sel, *args], capture_output=True, text=True,
                              encoding="utf-8", errors="replace", timeout=timeout)

    def sh(self, cmd: str, timeout: float = 60) -> str:
        return self.adb("shell", cmd, timeout=timeout).stdout

    # --- app control
    def start(self, fb_args: str) -> None:
        """(Re)starts the app with launch options (no spaces inside values)."""
        assert "'" not in fb_args
        self.force_stop()
        self.sh(f"am start -n {ACTIVITY} --es fb_args '{fb_args}'")

    def force_stop(self) -> None:
        self.sh(f"am force-stop {PKG}")

    def reset(self) -> None:
        self.force_stop()
        self.sh(f"pm clear {PKG}")
        self.sh(f"pm grant {PKG} android.permission.POST_NOTIFICATIONS")

    def installed_cert(self) -> str:
        return self.sh(f"pm list packages {PKG}").strip()

    def packages(self) -> str:
        """Every FerryBeam package on the phone (read only)."""
        return " ".join(self.sh("pm list packages ferrybeam").split())

    def install(self, apk: Path, timeout: float = 240) -> None:
        """`adb install -r`; on a signature mismatch (an older build signed with
        another debug key) uninstalls first. Never retried: if Google Play
        Protect shows its dialog (only the owner may answer it), the install
        hangs or fails and we stop with a clear message."""
        for attempt in (1, 2):
            try:
                r = self.adb("install", "-r", str(apk), timeout=timeout)
            except subprocess.TimeoutExpired:
                raise InstallFail(f"adb install {apk.name} did not finish in {timeout:.0f} s; most likely a Google Play "
                           "Protect dialog on the phone is waiting for the owner. Not retried, nothing clicked.")
            out = (r.stdout + r.stderr).strip()
            if r.returncode == 0 and "Success" in out:
                self.sh(f"pm grant {PKG} android.permission.POST_NOTIFICATIONS")
                return
            if attempt == 1 and "INSTALL_FAILED_UPDATE_INCOMPATIBLE" in out:
                note(f"phone: installed {PKG} has another signature; uninstalling it (test data only)")
                self.adb("uninstall", PKG, timeout=120)
                continue
            raise InstallFail(f"adb install {apk.name} failed: {out[-400:]}")

    # --- log: the app's own lines only (logcat --uid), streamed from now on
    def start_log(self, name: str) -> Path:
        self.stop_log()
        m = re.search(rf"^package:{re.escape(PKG)} uid:(\d+)", self.sh(f"pm list packages -U {PKG}"), re.M)
        uid = m.group(1) if m else ""
        if not uid.isdigit():
            raise Fail(f"{PKG} is not installed on the phone")
        path = self.work / name
        f = open(path, "a", encoding="utf-8")
        # `-T 1` starts at the newest line instead of clearing the phone's log.
        self.logcat = subprocess.Popen([self.adb_bin, *self.sel, "logcat", "-v", "time", "-T", "1",
                                        f"--uid={uid}"], stdout=f, stderr=subprocess.STDOUT)
        f.close()
        self.log_path = path
        if path not in self.logs:
            self.logs.append(path)
        return path

    def stop_log(self) -> None:
        if self.logcat and self.logcat.poll() is None:
            self.logcat.terminate()
            try:
                self.logcat.wait(5)
            except subprocess.TimeoutExpired:
                self.logcat.kill()
        self.logcat = None

    def log(self) -> str:
        if not self.log_path or not self.log_path.exists():
            return ""
        return self.log_path.read_text(encoding="utf-8", errors="replace")

    def has(self, pattern: str) -> bool:
        return re.search(pattern, self.log()) is not None

    # --- received files: inside the app, so from the dev app's test-hook log
    def size(self, name: str) -> int:
        """`<file>`: its size once the download is done; `<file>.fbpart`: bytes
        received so far (last progress line) while it is not done; else -1."""
        text = self.log()
        base = name[: -len(".fbpart")] if name.endswith(".fbpart") else name
        done = last_match(text, _DONE_RE.format(name=re.escape(base)))
        if name != base:
            if done:
                return -1
            m = last_match(text, _PROGRESS_RE.format(name=re.escape(base)))
            return int(m.group(1)) if m else -1
        return int(done.group(1)) if done else -1

    def sha(self, name: str) -> str:
        m = last_match(self.log(), _SHA_RE.format(name=re.escape(name)))
        return m.group(1) if m else "missing"

    # --- files the app writes to Download/FerryBeam (tickets)

    def rm(self, pattern: str) -> None:
        self.sh(f"rm -f {PHONE_DL}/{pattern}")

    def preflight(self) -> str:
        power = self.sh("dumpsys power")
        window = self.sh("dumpsys window")
        wifi = self.sh("ip -4 addr show wlan0")
        if "mWakefulness=Awake" not in power:
            raise Fail("the phone screen is off; it must be awake and unlocked (nothing was changed)")
        if re.search(r"isKeyguardShowing=true|mDreamingLockscreen=true", window):
            raise Fail("the phone is locked; it must be unlocked by its owner (nothing was changed)")
        m = re.search(r"inet (\S+)", wifi)
        if not m:
            raise Fail("the phone has no Wi-Fi address")
        return m.group(1)


# ----------------------------------------------------------------- computer side
class GuiPeer:
    """The desktop app with test hooks, one --data-dir per instance.

    How arguments reach the app is the one macOS-specific detail; see
    `_argv`. `exec` runs the bundle's executable directly (the process is
    our child, its stdout is captured); `open` goes through LaunchServices
    (`open -n -a App --args ...`)."""

    kind = "mac"

    def __init__(self, ctx: "Ctx", name: str):
        self.ctx = ctx
        self.name = name
        self.data = ctx.work / name
        self.proc: subprocess.Popen | None = None
        self.launches = 0
        self.logs: list[Path] = []
        app = ctx.args.mac_app
        if not app.exists():
            raise Fail(f"macOS app not found: {app} (build it with app/tool/build_test_hooks_macos.sh)")
        info = plistlib.loads((app / "Contents" / "Info.plist").read_bytes())
        self.binary = app / "Contents" / "MacOS" / info["CFBundleExecutable"]

    @property
    def log_path(self) -> Path:
        return self.ctx.work / f"{self.name}-{self.launches}.log"

    def _argv(self, args: list[str]) -> list[str]:
        mode = self.ctx.args.mac_launch
        if mode == "exec":
            return [str(self.binary), *args]
        if mode == "open":
            return ["open", "-n", "-W", "-a", str(self.ctx.args.mac_app), "--args", *args]
        raise Fail(f"unknown --mac-launch {mode}")

    def launch(self, *, ticket_out: Path | None = None, join_file: Path | None = None, auto_accept: bool = False,
               send_text: str | None = None, send_files: list[Path] = ()) -> None:
        self.stop()
        self.launches += 1
        self.logs.append(self.log_path)
        a = [f"--data-dir={self.data}", f"--device-name=Mac-{self.name}", "--auto-download", "--log-timeline",
             "--locale=zh", f"--test-log={self.log_path}", f"--log={self.ctx.args.log_directives}"]
        if auto_accept:
            a.append("--auto-accept")
        if ticket_out:
            a.append(f"--ticket-out={ticket_out}")
        if join_file:
            a.append(f"--join=@{join_file}")
        if send_text:
            a.append(f"--send-text={send_text}")
        a += [f"--send-file={p}" for p in send_files]
        out = open(self.ctx.work / f"{self.name}-stdout.log", "a", encoding="utf-8")
        self.proc = subprocess.Popen(self._argv(a), stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        out.close()

    def _pids(self) -> list[int]:
        # Works for both launch modes (with `open` the app is not our child).
        r = subprocess.run(["pgrep", "-f", "--", f"--data-dir={self.data}( |$)"], capture_output=True, text=True)
        return [int(p) for p in r.stdout.split() if p.isdigit() and int(p) != os.getpid()]

    def _signal(self, sig: int) -> None:
        for pid in self._pids():
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass

    def kill(self) -> None:
        self._signal(signal.SIGKILL)
        wait_until(lambda: not self._pids(), 10, 0.2)
        if self.proc:
            try:
                self.proc.wait(5)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.proc = None

    def stop(self) -> None:
        if not self._pids() and not self.proc:
            return
        self._signal(signal.SIGTERM)
        if not wait_until(lambda: not self._pids(), 8, 0.2):
            note(f"{self.name}: did not exit on SIGTERM; killing")
        self.kill()

    def log(self) -> str:
        p = self.log_path
        return p.read_text(encoding="utf-8", errors="replace") if p.exists() else ""

    def all_logs(self) -> str:
        return "".join(p.read_text(encoding="utf-8", errors="replace") for p in self.logs if p.exists())

    def alive(self) -> bool:
        return bool(self._pids())

    def home_relay(self) -> str | None:
        p = core_log_path(self.data)
        return home_relay(p.read_text(encoding="utf-8", errors="replace")) if p.exists() else None

    def accepted(self) -> bool:
        return "FB_TEST pairing accepted" in self.log()

    def joined(self) -> bool:
        return re.search(r"FB_TEST joined in \d+ ms", self.log()) is not None

    def join_error(self) -> str | None:
        m = re.search(r"FB_TEST join failed (.*)", self.log())
        return m.group(1) if m else None

    def got_text(self, text: str) -> bool:
        return re.search(r'FB_TEST received text from .*: "' + re.escape(text) + '"', self.all_logs()) is not None

    def done(self, name: str) -> dict | None:
        return hook_done(self.all_logs(), name)

    def downloaded(self, name: str) -> Path:
        return received_path(self.data, name)

    def part_size(self, name: str) -> int:
        p = received_path(self.data, f"{name}.fbpart")
        return p.stat().st_size if p.exists() else -1

    def states(self) -> list[str]:
        return peer_states(self.all_logs())

    def evidence(self) -> list[Path]:
        return [*self.logs, copy_core_log(self.data, self.ctx.work / f"{self.name}-core.log"),
                self.ctx.work / f"{self.name}-stdout.log"]


class CliPeer:
    """The command-line end as a daemon (`ferrybeam run`), driven like the app:
    a background driver accepts join requests (when asked to), confirms relay
    downloads, and sends the queued text / files once a member is connected."""

    kind = "cli"

    def __init__(self, ctx: "Ctx", name: str):
        self.ctx = ctx
        self.name = name
        self.data = ctx.work / name
        self.bin = str(ctx.args.cli)
        self.daemon: subprocess.Popen | None = None
        self.events_path = ctx.work / f"{name}-run.jsonl"
        self.err_path = ctx.work / f"{name}-run.err"
        self.driver: threading.Thread | None = None
        self.stop_driver = threading.Event()
        self._accepted = False
        self._joined: bool | None = None
        self._join_error: str | None = None
        self.sent: dict[str, float] = {}

    def cmd(self, *args: str, timeout: float = 120) -> dict:
        r = subprocess.run([self.bin, "--data-dir", str(self.data), "--json", *args], capture_output=True,
                           text=True, encoding="utf-8", timeout=timeout)
        lines = [l for l in r.stdout.splitlines() if l.strip()]
        if not lines:
            return {"error": {"code": "no_output", "message": r.stderr[-300:]}}
        return json.loads(lines[-1])

    def _reader(self, stream) -> None:
        # Timestamp each event line so transfer times can be measured.
        with open(self.events_path, "a", encoding="utf-8") as f:
            for line in stream:
                f.write(f"{time.time():.3f} {line}")
                f.flush()

    def launch(self, *, ticket_out: Path | None = None, join_file: Path | None = None, auto_accept: bool = False,
               send_text: str | None = None, send_files: list[Path] = ()) -> None:
        self.stop()
        if not (self.data / "identity.key").exists():
            r = self.cmd("init", "--name", f"CLI-{self.name}")
            if "error" in r:
                raise Fail(f"cli init: {r['error']}")
        env = dict(os.environ, RUST_LOG=self.ctx.args.log_directives)
        err = open(self.err_path, "a", encoding="utf-8")
        self.daemon = subprocess.Popen([self.bin, "--data-dir", str(self.data), "--json", "run"], env=env,
                                       stdout=subprocess.PIPE, stderr=err, stdin=subprocess.DEVNULL, text=True,
                                       encoding="utf-8", errors="replace")
        err.close()
        threading.Thread(target=self._reader, args=(self.daemon.stdout,), daemon=True).start()
        if not wait_until(lambda: (self.data / "cli-daemon.json").exists() and self.cmd("info").get("daemon"), 30):
            raise Fail(f"{self.name}: the CLI daemon did not start (see {self.err_path.name})")
        if ticket_out:
            r = self.cmd("ticket")
            if "ticket" not in r:
                raise Fail(f"cli ticket: {r}")
            ticket_out.write_text(r["ticket"], encoding="utf-8")
        if join_file:
            def join():
                r = self.cmd("pair", join_file.read_text(encoding="utf-8").strip(), timeout=180)
                self._joined = "circle" in r
                self._join_error = None if self._joined else json.dumps(r.get("error"))
            threading.Thread(target=join, daemon=True).start()
        self.stop_driver = threading.Event()
        self.driver = threading.Thread(target=self._drive, args=(auto_accept, send_text, list(send_files),
                                                                 self.stop_driver), daemon=True)
        self.driver.start()

    def _drive(self, auto_accept: bool, text: str | None, files: list[Path], stop: threading.Event) -> None:
        pending = bool(text or files)
        while not stop.wait(1.0):
            try:
                if auto_accept:
                    for req in self.cmd("requests").get("requests", []):
                        r = self.cmd("accept", str(req["request_id"]))
                        self._accepted = self._accepted or bool(r.get("accepted"))
                    # It is asked only when it has other devices already; a pairing that
                    # completed without a question counts the same.
                    if not self._accepted and len(self.cmd("devices").get("members", [])) > 1:
                        self._accepted = True
                for item in self.timeline():
                    if item.get("kind") == "file" and not item.get("is_mine") and item.get("state") == "need_relay_confirm":
                        self.cmd("confirm-relay", item["id"])
                        note(f"{self.name}: confirmed relay download for {item.get('name')}")
                if pending and self.connected():
                    pending = False
                    if text:
                        self.cmd("text", text)
                    for f in files:
                        self.sent[f.name] = time.time()
                        r = self.cmd("send", str(f))
                        if "error" in r:
                            note(f"{self.name}: send {f.name} failed: {r['error']}")
            except (OSError, subprocess.SubprocessError, ValueError, KeyError) as e:
                note(f"{self.name}: driver: {e!r}")

    def home_relay(self) -> str | None:
        return (self.cmd("info").get("device") or {}).get("relay_url")

    def timeline(self) -> list[dict]:
        return self.cmd("timeline", "--limit", "50").get("items", [])

    def connected(self) -> str | None:
        for m in self.cmd("devices").get("members", []):
            if not m.get("is_self") and m.get("state") != "offline":
                return m["state"]
        return None

    def kill(self) -> None:
        self.stop_driver.set()
        if self.daemon and self.daemon.poll() is None:
            self.daemon.kill()
            self.daemon.wait(10)
        self.daemon = None

    def stop(self) -> None:
        self.stop_driver.set()
        if self.daemon and self.daemon.poll() is None:
            self.cmd("stop", timeout=30)
            try:
                self.daemon.wait(10)
            except subprocess.TimeoutExpired:
                self.daemon.kill()
        self.daemon = None

    def alive(self) -> bool:
        return self.daemon is not None and self.daemon.poll() is None

    def accepted(self) -> bool:
        return self._accepted

    def joined(self) -> bool:
        return bool(self._joined)

    def join_error(self) -> str | None:
        return self._join_error

    def got_text(self, text: str) -> bool:
        return any(i.get("kind") == "text" and i.get("text") == text and not i.get("is_mine") for i in self.timeline())

    def _item(self, name: str) -> dict | None:
        for i in self.timeline():
            if i.get("kind") == "file" and i.get("name") == name and not i.get("is_mine"):
                return i
        return None

    def _events(self) -> list[tuple[float, dict]]:
        out = []
        if self.events_path.exists():
            for line in self.events_path.read_text(encoding="utf-8", errors="replace").splitlines():
                t, _, js = line.partition(" ")
                try:
                    out.append((float(t), json.loads(js)))
                except ValueError:
                    pass
        return out

    def done(self, name: str) -> dict | None:
        item = self._item(name)
        if not item or item.get("state") != "done":
            return None
        # Download time: first progress event of this item -> its `done`.
        times = [t for t, e in self._events() if e.get("event") == "transfer_progress" and e.get("item") == item["id"]]
        ms = int((times[-1] - times[0]) * 1000) if len(times) >= 2 else None
        return {"via": item.get("done_path") or "?", "rate": rate(item["size"], ms), "elapsed_ms": ms}

    def downloaded(self, name: str) -> Path:
        item = self._item(name)
        if item and item.get("local_path"):
            return Path(item["local_path"])
        return received_path(self.data, name)

    def part_size(self, name: str) -> int:
        p = received_path(self.data, f"{name}.fbpart")
        return p.stat().st_size if p.exists() else -1

    def states(self) -> list[str]:
        out: list[str] = []
        for _, e in self._events():
            if e.get("event") == "peer_state" and (not out or out[-1] != e["state"]):
                out.append(e["state"])
        return out

    def evidence(self) -> list[Path]:
        return [self.events_path, self.err_path]


# ----------------------------------------------------------------- run context
class Ctx:
    def __init__(self, args):
        self.args = args
        self.work: Path = args.work
        self.run_id = dt.datetime.now().strftime("%H%M%S")
        self.phone = Phone(args.serial, args.adb, self.work)
        self.peers: dict[str, GuiPeer | CliPeer] = {}
        self.installed: str | None = None   # which APK this run installed
        self.results: list[dict] = []
        self.phone_files: list[str] = []      # names to delete from Download/FerryBeam
        self.dirs = args.log_directives

    def peer(self, name: str):
        if name not in self.peers:
            self.peers[name] = GuiPeer(self, name) if self.args.peer == "mac" else CliPeer(self, name)
        return self.peers[name]

    def phone_args(self, *extra: str) -> str:
        return " ".join(["--auto-download", "--log-timeline", f"--log={self.dirs}", *extra])

    def ensure_hooks_apk(self) -> None:
        if self.installed == "hooks" or self.args.skip_install:
            return
        self.phone.install(self.args.hooks_apk)
        self.installed = "hooks"
        note("phone: test-hook release APK installed, notification permission granted")

    def name(self, stem: str, mib: int) -> str:
        n = f"{stem}-{self.run_id}-{mib}M.bin"
        self.phone_files.append(n)
        return n


def record(ctx: Ctx, stage: str, ok: bool, t0: float, paths: list[str], details: list[str]) -> None:
    secs = time.monotonic() - t0
    r = {"stage": stage, "ok": bool(ok), "seconds": round(secs, 1), "paths": paths, "details": details,
         "peer": ctx.args.peer}
    ctx.results.append(r)
    for d in details:
        note(f"  {stage}: {d}")
    note(f"RESULT {stage}: {'PASS' if ok else 'FAIL'} ({secs:.0f} s; path {', '.join(paths) or '?'})")


def compare(what: str, a: str, b: str, details: list[str]) -> bool:
    ok = a == b and a != "missing"
    details.append(f"sha256 {what}: {a[:16]} vs {b[:16]} {'OK' if ok else 'MISMATCH'}")
    return ok


def fmt_done(who: str, name: str, d: dict | None) -> str:
    if not d:
        return f"{who} did not finish {name}"
    secs = f"{d['elapsed_ms'] / 1000:.1f} s" if d["elapsed_ms"] else "? s"
    return f"{who} got {name}: via={d['via']} {d['rate']} ({secs})"


# ----------------------------------------------------------------- stages
def stage_security(ctx: Ctx) -> None:
    t0 = time.monotonic()
    a = ctx.args
    ctx.ensure_hooks_apk()
    ok, details = android_security(ctx.phone, a.default_apk, a.hooks_apk, "phone-security.log")
    record(ctx, "security", ok, t0, [], details)


def usable_ticket(ctx: Ctx, ticket: str, issuer_relay, issuer: str, details: list[str]) -> str:
    """Records what the ticket lets the joiner dial. The core puts in the
    addresses known at the moment the ticket is made; one made in the first
    second or two after start-up has no relay URL and only LAN addresses, so a
    device on another network cannot reach the issuer (pairing_unreachable).
    With --ticket-relay=patch (default) such a ticket gets the issuer's home
    relay once it is known, and the summary says so; =off passes it as is."""
    info = ticket_info(ticket)
    details.append(f"{issuer} ticket: relay={'yes' if info['relay'] else 'NO'}, {info['addrs']} direct "
                   f"addresses ({info['public_addrs']} public)")
    if ctx.args.ticket_drop_direct:
        details.append("DIAGNOSTIC: direct addresses removed from the ticket (--ticket-drop-direct)")
        ticket = ticket_with_relay(ticket, None, drop_direct=True)
    if info["relay"] or ctx.args.ticket_relay == "off":
        return ticket
    relay = wait_until(issuer_relay, 30)
    if not relay:
        details.append(f"{issuer} reported no home relay within 30 s; ticket left as is")
        return ticket
    details.append(f"WORKAROUND: ticket had no relay URL; added the {issuer}'s home relay {relay}")
    return ticket_with_relay(ticket, relay)


def stage_pair_m2p(ctx: Ctx) -> None:
    t0 = time.monotonic()
    ph = ctx.phone
    details: list[str] = []
    ctx.ensure_hooks_apk()
    ph.reset()
    ph.start_log("phone-main.log")
    pc = ctx.peer("M")
    ticket_file = ctx.work / "ticket-m2p.txt"
    pc_text = f"hello Pixel, this is the {pc.kind} 你好 {ctx.run_id}"
    phone_text = f"hello_{pc.kind}_from_Pixel_{ctx.run_id}"
    pc.launch(ticket_out=ticket_file, auto_accept=True, send_text=pc_text)
    if not wait_until(lambda: ticket_file.exists() and ticket_file.read_text().strip(), 90):
        raise Fail(f"{pc.name} wrote no ticket")
    ticket = usable_ticket(ctx, ticket_file.read_text().strip(), pc.home_relay, pc.kind, details)
    t_join = time.monotonic()
    ph.start(ctx.phone_args(f"--join={ticket}", f"--send-text={phone_text}"))
    joined = wait_until(lambda: ph.has(r"FB_TEST (joined in|join failed)"), 120)
    jm = re.search(r"FB_TEST joined in (\d+) ms", ph.log())
    paired = jm is not None and wait_until(pc.accepted, 60)
    details.append(f"paired={bool(paired)} phone joined={jm is not None} "
                   f"(join call {jm.group(1) if jm else '?'} ms, {time.monotonic() - t_join:.0f} s from launch)")
    if not jm and (m := re.search(r"FB_TEST join failed (.*)", ph.log())):
        details.append(f"phone join failed: {m.group(1)}")
    texts = paired and wait_until(lambda: pc.got_text(phone_text) and ph.has(re.escape(f': "{pc_text}"')),
                                  ctx.args.timeout)
    details.append(f"text both ways={bool(texts)}")
    paths = [f"phone sees {'>'.join(peer_states(ph.log())) or '?'}", f"{pc.kind} sees {'>'.join(pc.states()) or '?'}"]
    record(ctx, "pair_m2p", bool(paired and joined and texts), t0, paths, details)


def stage_files(ctx: Ctx) -> None:
    t0 = time.monotonic()
    ph, pc, a = ctx.phone, ctx.peer("M"), ctx.args
    details: list[str] = []
    m2p = ctx.name("m2p", a.file_mb)
    p2m = ctx.name("p2m", a.file_mb)
    src = random_file(ctx.work / "src" / m2p, a.file_mb)
    pc.launch(send_files=[src])
    ph.start(ctx.phone_args(f"--send-generated={p2m}:{a.file_mb}:21"))
    ok = wait_until(lambda: hook_done(ph.log(), m2p) and pc.done(p2m), a.timeout, 1)
    d1, d2 = hook_done(ph.log(), m2p), pc.done(p2m)
    details += [fmt_done("phone", m2p, d1), fmt_done(pc.kind, p2m, d2)]
    h1 = compare(f"{pc.kind}->phone", sha256(src), ph.sha(m2p), details)
    h2 = compare(f"phone->{pc.kind}", sha256(generated_file(ctx.work / "src" / p2m, a.file_mb, 21)),
                 sha256(pc.downloaded(p2m)), details)
    paths = [f"{pc.kind}->phone {d1['via'] if d1 else '?'}", f"phone->{pc.kind} {d2['via'] if d2 else '?'}"]
    record(ctx, "files", bool(ok and h1 and h2), t0, paths, details)


def resumed_note(part_size, finished, kept: int, seconds: float = 20) -> str:
    """Watches the partial file right after the restart: a download that
    resumes keeps (and grows) the bytes already there; one that starts over
    shrinks or recreates it. Returns a line for the summary."""
    seen: list[int] = []
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if finished():
                break
            n = part_size()
        except (OSError, subprocess.SubprocessError, ValueError):
            n = -1
        if n >= 0:
            seen.append(n)
        time.sleep(0.3)
    if not seen:
        return f"resume check: no partial file seen after the restart (kept {kept} bytes before)"
    low = min(seen)
    verdict = "RESUMED (partial file kept)" if low >= kept * 0.9 else "STARTED OVER? (partial file shrank)"
    return f"resume check: {verdict}; kept {kept} bytes, smallest size after restart {low}, {len(seen)} samples"


def stage_resume_m2p(ctx: Ctx) -> None:
    t0 = time.monotonic()
    ph, pc, a = ctx.phone, ctx.peer("M"), ctx.args
    details: list[str] = []
    name = ctx.name("resume-m2p", a.resume_mb)
    src = random_file(ctx.work / "src" / name, a.resume_mb)
    size = src.stat().st_size
    part = f"{name}.fbpart"
    pc.launch(send_files=[src])
    ph.start(ctx.phone_args())
    reached = wait_until(lambda: ph.size(part) > size * a.kill_at or ph.size(name) == size, a.timeout, 0.2)
    ok = False
    if not reached:
        details.append("no partial file appeared on the phone")
    elif ph.size(name) == size:
        details.append(f"the download finished before it could be interrupted; use a larger --resume-mb")
    else:
        ph.force_stop()
        time.sleep(2)
        kept = ph.size(part)
        details.append(f"force-stopped the phone app with {kept} of {size} bytes in {part}")
        t1 = time.monotonic()
        ph.start(ctx.phone_args())
        details.append(resumed_note(lambda: ph.size(part), lambda: ph.size(name) == size, kept))
        done = wait_until(lambda: ph.size(name) == size, a.timeout, 1)
        details.append(f"finished={bool(done)} {time.monotonic() - t1:.0f} s after the restart")
        ok = bool(done) and compare(f"{pc.kind}->phone", sha256(src), ph.sha(name), details)
    # The hook logs `download done` about a second after the file is complete.
    d = wait_until(lambda: hook_done(ph.log(), name), 20 if ok else 1)
    details.append(fmt_done("phone", name, d))
    record(ctx, "resume_m2p", ok, t0, [f"{pc.kind}->phone {d['via'] if d else '?'}"], details)


def stage_resume_p2m(ctx: Ctx) -> None:
    t0 = time.monotonic()
    ph, pc, a = ctx.phone, ctx.peer("M"), ctx.args
    details: list[str] = []
    name = ctx.name("resume-p2m", a.resume_mb)
    size = a.resume_mb << 20
    pc.launch()
    ph.start(ctx.phone_args(f"--send-generated={name}:{a.resume_mb}:22"))
    reached = wait_until(lambda: pc.part_size(name) > size * a.kill_at or pc.downloaded(name).exists(),
                         a.timeout, 0.2)
    ok = False
    if not reached:
        details.append(f"no partial file appeared on the {pc.kind} side")
    elif pc.downloaded(name).exists():
        details.append("the download finished before it could be interrupted; use a larger --resume-mb")
    else:
        pc.kill()
        kept = pc.part_size(name)
        details.append(f"killed the {pc.kind} side with {kept} of {size} bytes")
        t1 = time.monotonic()
        pc.launch()
        details.append(resumed_note(lambda: pc.part_size(name), lambda: pc.downloaded(name).exists(), kept))
        done = wait_until(lambda: pc.done(name) and pc.downloaded(name).exists(), a.timeout, 1)
        details.append(f"finished={bool(done)} {time.monotonic() - t1:.0f} s after the restart")
        ok = bool(done) and compare(f"phone->{pc.kind}", sha256(generated_file(ctx.work / "src" / name,
                                                                               a.resume_mb, 22)),
                                    sha256(pc.downloaded(name)), details)
    d = pc.done(name)
    details.append(fmt_done(pc.kind, name, d))
    record(ctx, "resume_p2m", ok, t0, [f"phone->{pc.kind} {d['via'] if d else '?'}"], details)


def stage_pair_p2m(ctx: Ctx) -> None:
    """Phone shows the ticket, the computer joins. The phone needs its own
    --data-dir for --auto-accept (the app ignores --auto-accept without it, so
    a normal installation can never accept on its own)."""
    t0 = time.monotonic()
    ph, a = ctx.phone, ctx.args
    details: list[str] = []
    ctx.ensure_hooks_apk()
    ph.start_log("phone-p2m.log")
    pc = ctx.peer("M2")
    phone_ticket = f"{PHONE_DL}/fb-e2e-ticket-{ctx.run_id}.txt"
    ctx.phone_files.append(f"fb-e2e-ticket-{ctx.run_id}.txt")
    pc_text = f"hello Pixel, this is the {pc.kind} joining {ctx.run_id}"
    phone_text = f"hello_joiner_from_Pixel_{ctx.run_id}"
    ph.start(ctx.phone_args(f"--data-dir=/data/user/0/{PKG}/files/e2e-{ctx.run_id}", "--auto-accept",
                            f"--ticket-out={phone_ticket}", f"--send-text={phone_text}"))
    ticket = wait_until(lambda: ph.sh(f"cat {phone_ticket} 2>/dev/null").strip(), 90)
    if not ticket:
        raise Fail("the phone wrote no ticket")
    ticket = usable_ticket(ctx, ticket, lambda: home_relay(ph.log()), "phone", details)
    ticket_file = ctx.work / "ticket-p2m.txt"
    ticket_file.write_text(ticket, encoding="utf-8")
    t_join = time.monotonic()
    pc.launch(join_file=ticket_file, send_text=pc_text)
    joined = wait_until(lambda: pc.joined() or pc.join_error(), a.timeout)
    accepted = pc.joined() and wait_until(lambda: ph.has(r"FB_TEST pairing accepted"), 60)
    details.append(f"phone accepted={bool(accepted)} {pc.kind} joined={pc.joined()} "
                   f"({time.monotonic() - t_join:.0f} s from launch)")
    if pc.join_error():
        details.append(f"{pc.kind} join failed: {pc.join_error()}")
    texts = accepted and wait_until(lambda: pc.got_text(phone_text) and ph.has(re.escape(f': "{pc_text}"')),
                                    a.timeout)
    details.append(f"text both ways={bool(texts)}")
    paths = [f"phone sees {'>'.join(peer_states(ph.log())) or '?'}", f"{pc.kind} sees {'>'.join(pc.states()) or '?'}"]
    record(ctx, "pair_p2m", bool(accepted and joined and pc.joined() and texts), t0, paths, details)


STAGES = {
    "security": stage_security,
    "pair_m2p": stage_pair_m2p,
    "files": stage_files,
    "resume_m2p": stage_resume_m2p,
    "resume_p2m": stage_resume_p2m,
    "pair_p2m": stage_pair_p2m,
}


# ----------------------------------------------------------------- evidence and cleanup
_KEEP = re.compile(r"FB_TEST|_events::(path|conn)|holepunch|WARN|ERROR|network (changed|started)|"
                   r"home relay|peer (path|offline)|transfer ended|pairing|registered with the server|"
                   r'"event":"(peer_state|pairing_request|relay_confirm_needed|error)"|'
                   r'"state":"(done|failed|need_relay_confirm|waiting_direct)"')


def write_evidence(ctx: Ctx, dest: Path) -> None:
    dest.mkdir(parents=True, exist_ok=True)
    files = list(ctx.phone.logs)
    for p in ctx.peers.values():
        files += p.evidence()
    for f in files:
        if not f.exists():
            continue
        lines = [mask(l) for l in f.read_text(encoding="utf-8", errors="replace").splitlines() if _KEEP.search(l)]
        (dest / f"{f.stem}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


def cleanup(ctx: Ctx) -> None:
    for p in ctx.peers.values():
        try:
            p.stop()
        except Exception as e:  # cleanup must go on
            note(f"stopping {p.name}: {e!r}")
    ph = ctx.phone
    ph.stop_log()
    try:
        for n in ctx.phone_files:
            ph.rm(f"'{n}'")
            ph.rm(f"'{n}.fbpart'")
        ph.force_stop()
        if not ctx.args.keep:
            ph.reset()
            ph.force_stop()
    except (Fail, OSError, subprocess.SubprocessError) as e:
        note(f"phone cleanup: {e}")


def main() -> int:
    hooks = APP_DIR / "build" / "hooks"
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--peer", choices=["mac", "cli"], default="mac", help="computer side (default: mac)")
    ap.add_argument("--stages", default=",".join(ALL_STAGES), help="comma-separated, from: " + ",".join(ALL_STAGES))
    ap.add_argument("--serial", help="adb serial (default: ANDROID_SERIAL or the only connected device)")
    ap.add_argument("--adb", default=shutil.which("adb") or "adb")
    ap.add_argument("--mac-app", type=Path, default=REPO / "app" / "build" / "hooks" / "macos" / "FerryBeam.app",
                    help="macOS app with test hooks")
    ap.add_argument("--mac-launch", choices=["exec", "open"], default="exec",
                    help="exec: run Contents/MacOS/<exe> directly; open: `open -n -a App --args ...`")
    ap.add_argument("--cli", type=Path, default=REPO / "target" / "release" / "ferrybeam")
    ap.add_argument("--hooks-apk", type=Path, default=hooks / "app-release-hooks.apk")
    ap.add_argument("--default-apk", type=Path, default=hooks / "app-release-default.apk")
    ap.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()) / "fb-e2e-mac-android")
    ap.add_argument("--evidence", type=Path, help="where to put filtered, masked logs (default <work>/evidence)")
    ap.add_argument("--file-mb", type=int, default=2, help="size of the files in `files` (MiB)")
    ap.add_argument("--resume-mb", type=int, default=4, help="size of the files in the resume stages (MiB)")
    ap.add_argument("--kill-at", type=float, default=0.25, help="interrupt when this share has arrived")
    ap.add_argument("--timeout", type=float, default=600, help="seconds to wait for each step")
    ap.add_argument("--log-directives", default=DEFAULT_LOG, help=f"core / iroh log filter (default {DEFAULT_LOG})")
    ap.add_argument("--ticket-relay", choices=["patch", "off"], default="patch",
                    help="patch: give a ticket made before the issuer had a relay the issuer's home relay "
                         "(reported as WORKAROUND); off: use tickets as issued")
    ap.add_argument("--ticket-drop-direct", action="store_true",
                    help="diagnostic: remove the direct addresses from tickets (pair over the relay only)")
    ap.add_argument("--skip-install", action="store_true", help="use the APK already on the phone")
    ap.add_argument("--keep", action="store_true", help="keep phone app data and the work directory's test data")
    ap.add_argument("--no-preflight", action="store_true", help="skip the awake / unlocked / Wi-Fi check")
    args = ap.parse_args()

    stages = [s.strip() for s in args.stages.split(",") if s.strip()]
    unknown = [s for s in stages if s not in STAGES]
    if unknown:
        ap.error(f"unknown stage(s): {unknown}")
    if NEEDS_PAIRING & set(stages) and "pair_m2p" not in stages:
        stages.append("pair_m2p")
    stages = [s for s in ALL_STAGES if s in stages]
    args.work = args.work.resolve()
    for p in ("mac_app", "cli", "hooks_apk", "default_apk"):
        setattr(args, p, getattr(args, p).expanduser().resolve())

    if args.work.exists():
        shutil.rmtree(args.work)
    (args.work / "src").mkdir(parents=True)
    global _summary_path
    _summary_path = args.work / "summary.txt"
    ctx = Ctx(args)
    note(f"e2e_mac_android: peer={args.peer} stages={','.join(stages)} work={args.work}")

    needs_phone_up = any(s != "security" for s in stages)
    for p in [args.hooks_apk] + ([args.default_apk] if "security" in stages else []):
        if not p.exists():
            note(f"missing {p} (build it with app/tool/build_test_hooks.sh)")
            return 2
    if args.peer == "cli" and needs_phone_up and not args.cli.exists():
        note(f"missing {args.cli} (cargo build --release -p ferrybeam-cli)")
        return 2

    aborted = None
    try:
        if not args.no_preflight:
            note(f"phone ready: {ctx.phone.preflight()}")
        if apk_package(args.hooks_apk) not in (PKG, "?"):
            raise Fail(f"{args.hooks_apk} is not {PKG}; nothing was installed")
        note(f"phone packages: {ctx.phone.packages()}")
        paired = True
        for s in stages:
            note(f"=== {s}")
            t0 = time.monotonic()
            if s in NEEDS_PAIRING and not paired:
                record(ctx, s, False, t0, [], ["skipped: pair_m2p failed"])
                continue
            try:
                STAGES[s](ctx)
            except InstallFail as e:
                record(ctx, s, False, t0, [], [f"aborted: {e}"])
                aborted = str(e)   # nothing else on the phone can run
                break
            except Fail as e:
                record(ctx, s, False, t0, [], [f"aborted: {e}"])
            if s == "pair_m2p":
                paired = ctx.results[-1]["ok"]
    except Fail as e:
        aborted = str(e)
        note(f"stopped: {e}")
    except KeyboardInterrupt:
        aborted = "interrupted"
        note("interrupted")
    finally:
        cleanup(ctx)
        dest = args.evidence or (args.work / "evidence")
        write_evidence(ctx, dest)
        if not args.keep:
            shutil.rmtree(args.work / "src", ignore_errors=True)
            for p in ctx.peers.values():
                shutil.rmtree(p.data, ignore_errors=True)
        (args.work / "summary.json").write_text(json.dumps({"peer": args.peer, "aborted": aborted,
                                                            "results": ctx.results}, ensure_ascii=False, indent=2),
                                                encoding="utf-8")
        note(f"evidence (masked) in {dest}; raw logs in {args.work}")
        for r in ctx.results:
            print(f"RESULT {r['stage']}: {'PASS' if r['ok'] else 'FAIL'} {r['seconds']} s  {'; '.join(r['paths'])}")
    ok = bool(ctx.results) and all(r["ok"] for r in ctx.results) and not aborted
    print("OVERALL: PASS" if ok else "OVERALL: FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
