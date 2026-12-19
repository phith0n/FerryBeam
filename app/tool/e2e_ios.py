#!/usr/bin/env python3
"""End-to-end test between two real devices, at least one of them an iPhone:

    python3 app/tool/e2e_ios.py --combo mac-ios       # Mac app (dev) <-> iPhone
    python3 app/tool/e2e_ios.py --combo ios-android   # iPhone <-> Pixel
    python3 app/tool/e2e_ios.py --combo mac-ios --stages files,resume_ba

Standard library only. Helpers (ticket parsing, generated files, masking,
the Android `Phone` wrapper) come from e2e_mac_android.py next to this file;
that script is not changed and stays the Mac <-> Android test. `--combo
mac-android` also works here (same stages, generic code) as a cross-check.

The combo names the two sides A-B. A is the first issuer of a pairing ticket.

  * iPhone: the `dev` flavour with test hooks (bundle app.ferrybeam.dev), driven
    with `xcrun devicectl`: `device install app`, `device process launch
    ... -- <args>` (launch options as argv; the previous instance is ended
    by PID first, neither --terminate-existing nor --console is used, see
    IosSide._launch),
    `device process terminate --kill`, `device copy from` /
    `device info files` on the app data container (test log, ticket,
    received files, `.fbpart` sizes).
  * Android: the release APK with test hooks over adb (`fb_args`).
  * Mac: the macOS `dev` app with test hooks, one --data-dir per instance.

Every side always sends deterministic files (`--send-generated=NAME:MiB:SEED`);
the receiver's copy is hashed and compared with the same bytes made here.

Stages (default: all, in this order):
  pair_ab    fresh data; A writes a ticket (own --data-dir, --auto-accept),
             B joins (--join=); text both ways
  files      A -> B and B -> A file; SHA-256 must match
  resume_ab  A -> B; B is killed when kill_at of the file has arrived,
             restarted, the download must finish; partial file kept?; SHA-256
  resume_ba  B -> A; A is killed mid-way; same checks
  pair_ba    the other direction: B (new instance, --auto-accept) writes a
             ticket, a fresh A instance joins; text both ways
  security   for every phone side: the NORMAL build has no hook strings and
             ignores launch options. Last, so the normal build stays installed.
`files`, `resume_ab` and `resume_ba` need the pairing from `pair_ab` (added
automatically).

Results: <work>/summary.txt (`RESULT <stage>: PASS|FAIL`, time, path) and
summary.json; filtered logs with public addresses masked in <work>/evidence/.

Only FerryBeam is touched on the phones: on the iPhone app.ferrybeam.dev /
app.ferrybeam (install, launch, terminate, their own data container); on the
Pixel app.ferrybeam (see e2e_mac_android.py). A locked iPhone stops the run
with "iPhone is locked" (nothing is retried; unlocking is for its owner).
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import plistlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import e2e_mac_android as base  # noqa: E402
from e2e_mac_android import (  # noqa: E402
    ACTIVITY, HOOK_STRINGS, PHONE_DL, Fail, InstallFail, Phone, compare, fmt_done, generated_file, home_relay,
    hook_done, mask, note, peer_states, resumed_note, sha256, ticket_info, ticket_with_relay, wait_until)

APK_PKG = base.PKG
IOS_DEV_ID = "app.ferrybeam.dev"
IOS_PROD_ID = "app.ferrybeam"
APP_DIR = base.APP_DIR
REPO = base.REPO
ALL_STAGES = ["pair_ab", "files", "resume_ab", "resume_ba", "pair_ba", "security"]
NEEDS_PAIRING = {"files", "resume_ab", "resume_ba"}
DEFAULT_LOG = base.DEFAULT_LOG
COMBOS = ["mac-ios", "ios-mac", "ios-android", "android-ios", "mac-android", "android-mac", "mac-mac"]


class DeviceLocked(Fail):
    """The iPhone is locked: launch / install fail until its owner unlocks it."""


class DeviceUnresponsive(Fail):
    """devicectl calls keep timing out (seen: the app-container file service
    stopped answering while the app itself kept working). Waiting longer does
    not help; the run stops instead of sitting out every step's limit."""


# ----------------------------------------------------------------- common side
class Side:
    """One device. Runs one app instance at a time; `inst` names the instance
    (its data directory / identity): "main" for the pairing of `pair_ab`,
    others for `pair_ba`."""

    kind = "?"
    label = "?"

    def __init__(self, ctx: "Ctx", role: str):
        self.ctx = ctx
        self.role = role          # "A" or "B"
        self.inst = "main"
        self.launches = 0
        self._mark = 0            # offset of the current launch in all_log()

    # --- to implement
    def prepare(self) -> None: ...
    def _launch(self, args: list[str]) -> None: raise NotImplementedError
    def kill(self) -> None: raise NotImplementedError
    def stop(self) -> None: raise NotImplementedError
    def all_log(self) -> str: raise NotImplementedError
    def read_ticket(self) -> str | None: raise NotImplementedError
    def file_size(self, name: str) -> int: raise NotImplementedError
    def part_size(self, name: str) -> int: raise NotImplementedError
    def file_sha(self, name: str) -> str: raise NotImplementedError
    def core_log(self) -> str: return ""
    def security(self) -> tuple[bool, list[str]]: return True, [f"{self.label}: no security check"]
    def cleanup(self) -> None: ...
    def evidence(self) -> list[Path]: return []

    def data_dir(self, inst: str) -> str | None: raise NotImplementedError
    def path_args(self, inst: str, n: int) -> list[str]: return []
    def ticket_arg(self, inst: str) -> str: raise NotImplementedError
    def fresh(self, inst: str) -> None: ...

    # --- shared
    def launch(self, inst: str = "main", *, fresh: bool = False, ticket_out: bool = False, join: str | None = None,
               auto_accept: bool = False, send_text: str | None = None,
               send_gen: tuple[str, int, int] | None = None) -> None:
        self.stop()
        if fresh:
            self.fresh(inst)
        self.inst = inst
        self.launches += 1
        self._mark = len(self.all_log())
        a = ["--auto-download", "--log-timeline", f"--log={self.ctx.args.log_directives}"]
        d = self.data_dir(inst)
        if d:
            a.append(f"--data-dir={d}")
        elif auto_accept:
            raise Fail(f"{self.label}: --auto-accept needs a --data-dir")
        a += self.path_args(inst, self.launches)
        if auto_accept:
            a.append("--auto-accept")
        if ticket_out:
            a.append(self.ticket_arg(inst))
        if join:
            a.append(f"--join={join}")
        if send_text:
            a.append(f"--send-text={send_text}")
        if send_gen:
            a.append("--send-generated={}:{}:{}".format(*send_gen))
        self._launch(a)

    def log(self) -> str:
        """Lines of the current launch."""
        return self.all_log()[self._mark:]

    def has(self, pattern: str) -> bool:
        return re.search(pattern, self.log()) is not None

    def joined(self) -> str | None:
        m = re.search(r"FB_TEST joined in (\d+) ms", self.log())
        return m.group(1) if m else None

    def join_error(self) -> str | None:
        m = re.search(r"FB_TEST join failed (.*)", self.log())
        return m.group(1) if m else None

    def accepted(self) -> bool:
        return "FB_TEST pairing accepted" in self.log()

    def got_text(self, text: str) -> bool:
        return re.search(r'FB_TEST received text from .*: "' + re.escape(text) + '"', self.all_log()) is not None

    def done(self, name: str) -> dict | None:
        return hook_done(self.all_log(), name)

    def saved_path(self, name: str) -> str | None:
        m = base.last_match(self.all_log(), r"download done " + re.escape(name) + r" .* saved=(.+)$")
        return m.group(1).strip() if m else None

    def states(self) -> list[str]:
        return peer_states(self.all_log())

    def home_relay(self) -> str | None:
        return home_relay(self.core_log()) or home_relay(self.all_log())


# ----------------------------------------------------------------- Mac
class MacSide(Side):
    kind = "mac"
    label = "Mac"

    def __init__(self, ctx: "Ctx", role: str):
        super().__init__(ctx, role)
        app = ctx.args.mac_app
        if not app.exists():
            raise Fail(f"macOS app not found: {app} (build it with app/tool/build_test_hooks_macos.sh)")
        info = plistlib.loads((app / "Contents" / "Info.plist").read_bytes())
        self.binary = app / "Contents" / "MacOS" / info["CFBundleExecutable"]
        self.root = ctx.work / f"mac-{role}"
        self.logs: list[Path] = []
        self.proc: subprocess.Popen | None = None

    def data_dir(self, inst: str) -> str:
        return str(self.root / inst)

    def fresh(self, inst: str) -> None:
        shutil.rmtree(self.root / inst, ignore_errors=True)

    def path_args(self, inst: str, n: int) -> list[str]:
        log = self.ctx.work / f"mac-{self.role}-{inst}-{n}.log"
        self.logs.append(log)
        return [f"--device-name=Mac-{self.role}-{inst}", "--locale=zh", f"--test-log={log}",
                f"--log-file={self.ctx.work / f'mac-{self.role}-{inst}-core.log'}"]

    def ticket_arg(self, inst: str) -> str:
        return f"--ticket-out={self._ticket_path(inst)}"

    def _ticket_path(self, inst: str) -> Path:
        return self.ctx.work / f"ticket-mac-{self.role}-{inst}.txt"

    def read_ticket(self) -> str | None:
        p = self._ticket_path(self.inst)
        return p.read_text(encoding="utf-8").strip() if p.exists() else None

    def _launch(self, args: list[str]) -> None:
        if self.ctx.args.mac_launch == "open":
            argv = ["open", "-n", "-W", "-a", str(self.ctx.args.mac_app), "--args", *args]
        else:
            argv = [str(self.binary), *args]
        out = open(self.ctx.work / f"mac-{self.role}-stdout.log", "a", encoding="utf-8")
        self.proc = subprocess.Popen(argv, stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        out.close()

    def _pids(self) -> list[int]:
        r = subprocess.run(["pgrep", "-f", "--", f"--data-dir={self.root}/"], capture_output=True, text=True)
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
            note(f"Mac-{self.role}: did not exit on SIGTERM; killing")
        self.kill()

    def all_log(self) -> str:
        return "".join(p.read_text(encoding="utf-8", errors="replace") for p in self.logs if p.exists())

    def core_log(self) -> str:
        p = self.ctx.work / f"mac-{self.role}-{self.inst}-core.log"
        return p.read_text(encoding="utf-8", errors="replace") if p.exists() else ""

    def _dl(self, name: str) -> Path:
        # Received files live in <data dir>/files/received/<author>-<seq>/<name>
        # (docs/design.md 14.2); the .fbpart sits next to the final name.
        base = self.root / self.inst
        hits = sorted((base / "files" / "received").glob(f"*/{name}"))
        if hits:
            return hits[-1]
        return base / "downloads" / name  # layout before 14.2

    def file_size(self, name: str) -> int:
        p = self._dl(name)
        return p.stat().st_size if p.exists() else -1

    def part_size(self, name: str) -> int:
        return self.file_size(f"{name}.fbpart")

    def file_sha(self, name: str) -> str:
        return sha256(self._dl(name))

    def evidence(self) -> list[Path]:
        return [*self.logs, *self.ctx.work.glob(f"mac-{self.role}-*-core.log"),
                self.ctx.work / f"mac-{self.role}-stdout.log"]

    def cleanup(self) -> None:
        self.stop()
        if not self.ctx.args.keep:
            shutil.rmtree(self.root, ignore_errors=True)


# ----------------------------------------------------------------- Android
class AndroidSide(Side):
    """The Pixel. Instance "main" of side B uses the app's default data (wiped
    with `pm clear`, as a real installation); every other instance runs from
    its own --data-dir (needed for --auto-accept). Received files go to
    Download/FerryBeam either way."""

    kind = "android"
    label = "Pixel"

    def __init__(self, ctx: "Ctx", role: str):
        super().__init__(ctx, role)
        self.phone = Phone(ctx.args.serial, ctx.args.adb, ctx.work)
        self.installed: str | None = None
        self.files: list[str] = []   # our names in Download/FerryBeam

    def prepare(self) -> None:
        if not self.ctx.args.no_preflight:
            note(f"Pixel ready: Wi-Fi {self.phone.preflight()}")
        if self.installed != "hooks" and not self.ctx.args.skip_install:
            self.phone.install(self.ctx.args.hooks_apk)
            self.installed = "hooks"
            note("Pixel: test-hook release APK installed")
        if self.phone.logcat is None:
            self.phone.start_log(f"pixel-{self.role}.log")

    def data_dir(self, inst: str) -> str | None:
        if inst == "main" and self.role == "B":
            return None
        return f"/data/user/0/{APK_PKG}/files/e2e-{self.ctx.run_id}-{inst}"

    def fresh(self, inst: str) -> None:
        # Other instances' directories carry the run id, so they are new anyway
        # (a release build cannot be entered with run-as to delete them).
        if self.data_dir(inst) is None:
            self.phone.reset()
        else:
            self.phone.force_stop()

    def _ticket_name(self, inst: str) -> str:
        return f"fb-e2e-ticket-{self.ctx.run_id}-{self.role}-{inst}.txt"

    def ticket_arg(self, inst: str) -> str:
        self.files.append(self._ticket_name(inst))
        return f"--ticket-out={PHONE_DL}/{self._ticket_name(inst)}"

    def read_ticket(self) -> str | None:
        return self.phone.sh(f"cat {PHONE_DL}/{self._ticket_name(self.inst)} 2>/dev/null").strip() or None

    def _launch(self, args: list[str]) -> None:
        s = " ".join(args)
        if "'" in s or any(" " in x for x in args):
            raise Fail(f"Pixel launch options cannot contain spaces or quotes: {s}")
        self.phone.sh(f"am start -n {ACTIVITY} --es fb_args '{s}'")

    def kill(self) -> None:
        self.phone.force_stop()

    def stop(self) -> None:
        self.phone.force_stop()

    def all_log(self) -> str:
        return self.phone.log()

    def file_size(self, name: str) -> int:
        return self.phone.size(name)

    def part_size(self, name: str) -> int:
        return self.phone.size(f"{name}.fbpart")

    def file_sha(self, name: str) -> str:
        return self.phone.sha(name)

    def note_file(self, name: str) -> None:
        self.files += [name, f"{name}.fbpart"]

    def security(self) -> tuple[bool, list[str]]:
        a, ph = self.ctx.args, self.phone
        details: list[str] = []
        in_default, in_hooks = base.hook_strings(a.default_apk), base.hook_strings(a.hooks_apk)
        details.append(f"Pixel: hook strings in the normal APK: {in_default}; in the hooks APK: {len(in_hooks)}/"
                       f"{len(HOOK_STRINGS)}")
        ph.stop_log()
        ph.install(a.default_apk)
        self.installed = "default"
        ph.reset()
        ph.start_log(f"pixel-{self.role}-security.log")
        time.sleep(1)
        evil = f"{PHONE_DL}/fb-evil-ticket-{self.ctx.run_id}.txt"
        self.files.append(Path(evil).name)
        ph.sh(f"am start -n {ACTIVITY} --es fb_args '--data-dir=/data/user/0/{APK_PKG}/files/evil --auto-accept "
              f"--log-timeline --ticket-out={evil}'")
        time.sleep(12)
        ph.sh(f"am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM "
              f"'file:///data/user/0/{APK_PKG}/files/kek.bin' -n {ACTIVITY}")
        time.sleep(3)
        ph.sh(f"am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM "
              f"'content://{APK_PKG}.androidx-startup/x' -n {ACTIVITY}")
        time.sleep(5)
        ph.stop_log()
        log = ph.log()
        ignored = "ignoring launch options" in log and "FB_TEST" not in log
        no_ticket = Path(evil).name not in ph.sh(f"ls {evil} 2>/dev/null")
        refused = len(re.findall(r"refused 1 shared item", log))
        details.append(f"Pixel: fb_args ignored={ignored}, no ticket file={no_ticket}, shares refused={refused} of 2")
        ph.force_stop()
        return (not in_default and bool(in_hooks) and ignored and no_ticket and refused == 2), details

    def evidence(self) -> list[Path]:
        return list(self.phone.logs)

    def cleanup(self) -> None:
        ph = self.phone
        ph.stop_log()
        try:
            for n in self.files:
                ph.rm(f"'{n}'")
            ph.force_stop()
            if not self.ctx.args.keep:
                ph.reset()
                ph.force_stop()
        except (Fail, OSError, subprocess.SubprocessError) as e:
            note(f"Pixel cleanup: {e}")


# ----------------------------------------------------------------- iPhone
class IosDevice:
    """Thin wrapper over `xcrun devicectl` for one device. Results are read
    from `--json-output` (the only interface devicectl supports for scripts)."""

    def __init__(self, udid: str, work: Path):
        self.udid = udid
        self.work = work
        self._n = 0
        self.timeouts = 0          # consecutive devicectl timeouts
        self.unresponsive = False
        self._last = 0.0

    MAX_TIMEOUTS = 3
    GAP = 0.5                      # seconds between devicectl calls

    def run(self, *args: str, timeout: float = 30, check: bool = True) -> dict:
        if self.unresponsive:
            raise DeviceUnresponsive("devicectl is not answering (see earlier timeouts)")
        wait = self._last + self.GAP - time.monotonic()
        if wait > 0:
            time.sleep(wait)
        self._n += 1
        j = self.work / "devicectl" / f"{self._n:04d}.json"
        j.parent.mkdir(parents=True, exist_ok=True)
        # Options right after the subcommand words: for `process launch` every
        # word after `--` goes to the app.
        argv = ["xcrun", "devicectl", *args[:3], "-d", self.udid, "-j", str(j), "-q", "-t", str(int(timeout)),
                *args[3:]]
        what = " ".join(args[1:3])
        try:
            r = subprocess.run(argv, capture_output=True, text=True, encoding="utf-8", errors="replace",
                               timeout=timeout + 10)
        except subprocess.TimeoutExpired:
            r = None
        finally:
            self._last = time.monotonic()
        out = {}
        if j.exists():
            try:
                out = json.loads(j.read_text(encoding="utf-8"))
            except ValueError:
                pass
        info = out.get("info", {})
        if r is None or info.get("outcome") == "timeout":
            self.timeouts += 1
            note(f"iPhone: devicectl {what} timed out after {timeout:.0f} s ({self.timeouts} in a row)")
            if self.timeouts >= self.MAX_TIMEOUTS:
                self.unresponsive = True
                raise DeviceUnresponsive(f"devicectl timed out {self.timeouts} times in a row (last: {what}); "
                                         "stopping instead of waiting out the step limit")
            if check:
                raise Fail(f"devicectl {what} timed out after {timeout:.0f} s")
            return {"error": "timeout"}
        self.timeouts = 0
        err = (r.stderr + r.stdout).strip()
        if r.returncode != 0 or info.get("outcome") == "failed":
            msg = json.dumps(out.get("error", {}), ensure_ascii=False) + " " + err
            if re.search(r"\block(ed)?\b|passcode", msg, re.I) and "lockState" not in args:
                raise DeviceLocked("iPhone is locked (devicectl: " + msg[:300] + "); its owner has to unlock it")
            if check:
                raise Fail(f"devicectl {' '.join(args[:3])} failed: {msg[:600]}")
            return {"error": msg}
        return out.get("result", {})

    def locked(self) -> bool:
        r = self.run("device", "info", "lockState", timeout=15)
        return bool(r.get("passcodeRequired"))

    def app(self, bundle: str) -> dict | None:
        apps = self.run("device", "info", "apps", "--bundle-id", bundle, timeout=30).get("apps", [])
        return apps[0] if apps else None

    def install(self, path: Path) -> dict:
        return self.run("device", "install", "app", str(path), timeout=240)

    def uninstall(self, bundle: str) -> None:
        self.run("device", "uninstall", "app", bundle, timeout=60)

    def processes(self) -> list[dict]:
        return self.run("device", "info", "processes", timeout=20).get("runningProcesses", [])

    def terminate(self, pid: int, kill: bool) -> None:
        self.run("device", "process", "terminate", "--pid", str(pid), *(["--kill"] if kill else []), timeout=20,
                 check=False)

    def copy_from(self, bundle: str, source: str, dest: Path, timeout: float = 30) -> bool:
        """Copies a file (or directory) out of the app's data container.
        `source` is relative to the container root ("Documents/x")."""
        dest.parent.mkdir(parents=True, exist_ok=True)
        if dest.exists():
            shutil.rmtree(dest) if dest.is_dir() else dest.unlink()
        r = self.run("device", "copy", "from", "--domain-type", "appDataContainer", "--domain-identifier", bundle,
                     "--source", source, "--destination", str(dest), timeout=timeout, check=False)
        return "error" not in r and dest.exists()

    def copy_to(self, bundle: str, src: Path, dest: str) -> None:
        self.run("device", "copy", "to", "--domain-type", "appDataContainer", "--domain-identifier", bundle,
                 "--source", str(src), "--destination", dest, timeout=300)

    def files(self, bundle: str, subdir: str | None = None, recurse: bool = False) -> list[dict]:
        args = ["device", "info", "files", "--domain-type", "appDataContainer", "--domain-identifier", bundle]
        if subdir:
            args += ["--subdirectory", subdir]
        args.append("--recurse" if recurse else "--no-recurse")
        r = self.run(*args, timeout=20, check=False)
        return r.get("files", []) if isinstance(r, dict) else []


def _file_name(f: dict) -> str:
    for k in ("relativePath", "name", "path"):
        if isinstance(f.get(k), str):
            return f[k].rstrip("/").rsplit("/", 1)[-1]
    url = f.get("url") or ""
    return url.rstrip("/").rsplit("/", 1)[-1]


def _file_size(f: dict) -> int:
    for k in ("size", "fileSize", "totalFileSize"):
        if isinstance(f.get(k), int):
            return f[k]
    for v in f.values():
        if isinstance(v, dict):
            s = _file_size(v)
            if s >= 0:
                return s
    return -1


class IosSide(Side):
    """The iPhone. Every instance runs from its own data directory inside the
    app container (`Library/e2e-<run>-<role>-<inst>`, not shown in the Files app): there is no `pm clear`
    on iOS, and uninstalling would also drop the developer trust if no other
    app of this developer is installed.

    Paths are passed relative to the container root ("Documents/x",
    "tmp/x.log"): the dev app resolves --data-dir, --test-log, --ticket-out,
    --log-file ... against NSHomeDirectory() (`iosTestPaths` in
    lib/platform/real_platform_services.dart). `--ios-home /abs/path` passes
    absolute paths instead."""

    kind = "ios"
    label = "iPhone"

    def __init__(self, ctx: "Ctx", role: str):
        super().__init__(ctx, role)
        self.dev = IosDevice(ctx.args.udid, ctx.work)
        self.bundle = IOS_DEV_ID
        self.installed: set[str] = set()
        self.cur_pid: int | None = None
        self.cur_bundle: str | None = None
        self._urls: dict[str, str | None] = {}
        self.home: str | None = None if ctx.args.ios_home == "relative" else ctx.args.ios_home
        self.logs: list[tuple[str, Path]] = []    # (container path, local copy)
        self._copied: dict[str, float] = {}
        self.tag = f"e2e-{ctx.run_id}-{role}"

    # --- paths
    def rel(self, *parts: str) -> str:
        return "/".join(parts)

    def abs(self, rel: str) -> str:
        if self.ctx.args.ios_home == "relative" or not self.home:
            return rel
        return f"{self.home.rstrip('/')}/{rel}"

    def data_rel(self, inst: str) -> str:
        return f"Library/{self.tag}-{inst}"

    def data_dir(self, inst: str) -> str:
        return self.abs(self.data_rel(inst))

    def path_args(self, inst: str, n: int) -> list[str]:
        rel = f"tmp/{self.tag}-{inst}-{n}.log"
        self.logs.append((rel, self.ctx.work / f"ios-{self.role}-{inst}-{n}.log"))
        return [f"--device-name=iPhone-{self.role}-{inst}", f"--test-log={self.abs(rel)}",
                f"--log-file={self.abs(f'tmp/{self.tag}-{inst}-core.log')}"]

    def _ticket_rel(self, inst: str) -> str:
        return f"tmp/{self.tag}-{inst}-ticket.txt"

    def ticket_arg(self, inst: str) -> str:
        return f"--ticket-out={self.abs(self._ticket_rel(inst))}"

    # --- lifecycle
    def prepare(self) -> None:
        if not self.ctx.args.no_preflight and self.dev.locked():
            raise DeviceLocked("iPhone is locked (lockState passcodeRequired=true); its owner has to unlock it")
        self.ensure_installed(self.bundle, self.ctx.args.ios_hooks_app)

    def ensure_installed(self, bundle: str, path: Path) -> None:
        if bundle in self.installed:
            return
        if self.ctx.args.skip_install:
            if not self.dev.app(bundle):
                raise Fail(f"{bundle} is not installed on the iPhone (--skip-install)")
        else:
            if not path.exists():
                raise Fail(f"iOS app not found: {path}")
            self.dev.install(path)
            note(f"iPhone: installed {path.name} ({bundle})")
        self._urls.pop(bundle, None)   # an install moves the app to a new path
        self.installed.add(bundle)

    def _launch(self, args: list[str], bundle: str | None = None) -> None:
        """Ends any running instance first (ours by PID, with a timeout, and
        checks the process list), then `devicectl device process launch`
        WITHOUT --terminate-existing and WITHOUT --console:
        * --terminate-existing hung while ending an instance left from an
          earlier run (seen by the iOS engineer; the same launch without it
          returned at once), and after such a state every call on the app's
          data container timed out;
        * with --console devicectl attaches to the app and iOS kills the
          release build with SIGKILL about a second after launch.
        Launching an app that is still running would only bring it to the
        front with the OLD arguments, hence the check. The app's output comes
        only from its --test-log file."""
        bundle = bundle or self.bundle
        self.end_all(bundle)
        r = self.dev.run("device", "process", "launch", bundle, "--", *args, timeout=60)
        self.cur_pid = (r.get("process") or {}).get("processIdentifier")
        self.cur_bundle = bundle

    def url(self, bundle: str) -> str | None:
        if bundle not in self._urls:
            self._urls[bundle] = (self.dev.app(bundle) or {}).get("url")
        return self._urls[bundle]

    def running(self, bundle: str | None = None) -> list[int]:
        """PIDs of `bundle` (default the dev app) in the device's process list."""
        url = (self.url(bundle or self.bundle) or "").rstrip("/")
        if not url:
            return []
        return [p["processIdentifier"] for p in self.dev.processes()
                if (p.get("executable") or "").startswith(url + "/") and "processIdentifier" in p]

    def _end(self, pids: list[int], bundle: str) -> None:
        for pid in pids:
            self.dev.terminate(pid, kill=False)
        if wait_until(lambda: not set(pids) & set(self.running(bundle)), 10, 1) is not None:
            return
        for pid in set(pids) & set(self.running(bundle)):
            self.dev.terminate(pid, kill=True)
        if wait_until(lambda: not set(pids) & set(self.running(bundle)), 10, 1) is None:
            raise Fail(f"could not end {bundle} (pid {pids}) on the iPhone")

    def end_all(self, bundle: str) -> None:
        """No instance of `bundle` may run before a launch: ours is ended by
        its PID; one we did not start (left from an earlier run, or started
        by hand) is ended too, and said so."""
        pids = self.running(bundle)
        foreign = [p for p in pids if p != self.cur_pid]
        if foreign:
            note(f"iPhone: ending {bundle} instance(s) {foreign} that this run did not start")
        if pids:
            self._end(pids, bundle)

    def pid(self, bundle: str | None = None) -> int | None:
        """The process this script launched last, if it still runs."""
        bundle = bundle or self.bundle
        if not self.cur_pid or self.cur_bundle != bundle:
            return None
        return self.cur_pid if self.cur_pid in self.running(bundle) else None

    def kill(self) -> None:
        """Hard kill (SIGKILL) of our instance, as a crash or iOS would."""
        pid = self.pid()
        if pid:
            self.dev.terminate(pid, kill=True)
            if wait_until(lambda: pid not in self.running(), 10, 1) is None:
                raise Fail(f"iPhone: pid {pid} still runs after SIGKILL")
        self._refresh(force=True)

    def stop(self) -> None:
        pid = self.pid() if self.launches else None
        if pid:
            self._end([pid], self.bundle)
        self._refresh(force=True)

    # --- logs: the --test-log file in the container, copied out (throttled)
    def _refresh(self, force: bool = False) -> None:
        if not self.logs:
            return
        rel, local = self.logs[-1]
        now = time.monotonic()
        if not force and now - self._copied.get(rel, 0) < self.ctx.args.ios_poll:
            return
        self._copied[rel] = now
        tmp = local.with_suffix(".tmp")
        if self.dev.copy_from(self.bundle, rel, tmp, timeout=30):
            tmp.replace(local)

    def all_log(self) -> str:
        self._refresh()
        return "".join(p.read_text(encoding="utf-8", errors="replace") for _, p in self.logs if p.exists())

    def core_log(self) -> str:
        local = self.ctx.work / f"ios-{self.role}-{self.inst}-core.log"
        self.dev.copy_from(self.bundle, f"tmp/{self.tag}-{self.inst}-core.log", local, timeout=60)
        return local.read_text(encoding="utf-8", errors="replace") if local.exists() else ""

    def read_ticket(self) -> str | None:
        local = self.ctx.work / f"ticket-ios-{self.role}-{self.inst}.txt"
        if self.dev.copy_from(self.bundle, self._ticket_rel(self.inst), local, timeout=20):
            return local.read_text(encoding="utf-8").strip() or None
        return None

    # --- received files: <data dir>/downloads unless the hook says otherwise
    def _dl_rel(self, name: str) -> str:
        saved = self.saved_path(name)
        if saved and self.home and saved.startswith(self.home):
            return saved[len(self.home):].lstrip("/")
        m = re.match(r"(?:/private)?/var/mobile/Containers/Data/Application/[0-9A-Fa-f-]{36}/(.+)", saved or "")
        if m:
            return m.group(1)
        found = self._find_received(name)
        return found or f"{self.data_rel(self.inst)}/files/received/{name}"

    def _received_dir(self) -> str:
        # docs/design.md 14.2: <data dir>/files/received/<author>-<seq>/<name>
        return f"{self.data_rel(self.inst)}/files/received"

    def _find_received(self, name: str) -> str | None:
        """Container-relative path of a received file (or its .fbpart), found
        by name anywhere under files/received."""
        for f in self.dev.files(self.bundle, self._received_dir(), recurse=True):
            if _file_name(f) == name:
                rel = f.get("relativePath") if isinstance(f.get("relativePath"), str) else None
                if rel:
                    rel = rel.lstrip("/")
                    return rel if rel.startswith(self._received_dir()) else f"{self._received_dir()}/{rel}"
        return None

    def _sizes(self, subdir: str) -> dict[str, int]:
        return {_file_name(f): _file_size(f) for f in self.dev.files(self.bundle, subdir, recurse=True)}

    def file_size(self, name: str) -> int:
        return self._sizes(self._received_dir()).get(name, -1)

    def part_size(self, name: str) -> int:
        return self._sizes(self._received_dir()).get(f"{name}.fbpart", -1)

    def file_sha(self, name: str) -> str:
        local = self.ctx.work / "ios-received" / f"{self.role}-{name}"
        if not self.dev.copy_from(self.bundle, self._dl_rel(name), local, timeout=90):
            return "missing"
        return sha256(local)

    # --- normal build
    def security(self) -> tuple[bool, list[str]]:
        a = self.ctx.args
        details: list[str] = []

        def strings(app: Path) -> list[str] | None:
            binary = app / "Frameworks" / "App.framework" / "App"
            if not binary.exists():
                return None
            data = binary.read_bytes()
            return [s for s in HOOK_STRINGS if s.encode() in data]

        in_default, in_hooks = strings(a.ios_default_app), strings(a.ios_hooks_app)
        details.append(f"iPhone: hook strings in the normal app: {in_default}; in the dev app: "
                       f"{None if in_hooks is None else len(in_hooks)}/{len(HOOK_STRINGS)}")
        self.ensure_installed(IOS_PROD_ID, a.ios_default_app)
        evil = f"e2e-evil-{self.ctx.run_id}"
        args = [f"--data-dir=Documents/{evil}", "--auto-accept", "--log-timeline", f"--ticket-out=tmp/{evil}.txt",
                f"--test-log=tmp/{evil}.log", "--send-generated=evil.bin:1:1"]
        self._launch(args, bundle=IOS_PROD_ID)
        time.sleep(15)
        running = self.pid(IOS_PROD_ID) is not None
        found = []
        for sub in ("Documents", "tmp", "Library"):
            for f in self.dev.files(IOS_PROD_ID, sub, recurse=True):
                n = json.dumps(f)
                if evil in n or "evil.bin" in n:
                    found.append(_file_name(f))
        pid = self.pid(IOS_PROD_ID)
        if pid:
            self._end([pid], IOS_PROD_ID)
        # The normal app has no launch-argument channel at all (the Swift side
        # exists only in the dev flavor), so there is no "ignoring" line to
        # look for; relative paths are the same input the dev app honours.
        details.append(f"iPhone normal app: running after 15 s={running}, files from the launch options="
                       f"{found or 'none'}")
        ok = in_default == [] and bool(in_hooks) and running and not found
        return ok, details

    def evidence(self) -> list[Path]:
        out = [p for _, p in self.logs]
        out += list(self.ctx.work.glob(f"ios-{self.role}-*-core.log"))
        return out

    def cleanup(self) -> None:
        # Test data stays in the dev app's own container (it holds nothing else).
        if self.dev.unresponsive:
            note("iPhone: devicectl not answering; the app instance this run started may still be running")
            return
        try:
            self.stop()
        except Fail as e:
            note(f"iPhone cleanup: {e}")

    def evidence_core(self) -> None:
        """Copies each instance's core log out for the evidence."""
        for inst in ("main", "host2", "join2"):
            if self.dev.unresponsive:
                return
            local = self.ctx.work / f"ios-{self.role}-{inst}-core.log"
            try:
                self.dev.copy_from(self.bundle, f"tmp/{self.tag}-{inst}-core.log", local, timeout=60)
            except Fail:
                pass


# ----------------------------------------------------------------- run context
class Ctx:
    def __init__(self, args):
        self.args = args
        self.work: Path = args.work
        self.run_id = dt.datetime.now().strftime("%H%M%S")
        kinds = args.combo.split("-")
        make = {"mac": MacSide, "ios": IosSide, "android": AndroidSide}
        self.a: Side = make[kinds[0]](self, "A")
        self.b: Side = make[kinds[1]](self, "B")
        if kinds[0] == kinds[1]:   # mac-mac: a local check of the stage logic
            self.a.label, self.b.label = f"{self.a.label}-A", f"{self.b.label}-B"
        self.results: list[dict] = []
        self.prepared = False

    def prepare(self) -> None:
        if not self.prepared:
            self.a.prepare()
            self.b.prepare()
            self.prepared = True

    def name(self, stem: str, mib: int) -> str:
        n = f"{stem}-{self.run_id}-{mib}M.bin"
        for s in (self.a, self.b):
            if isinstance(s, AndroidSide):
                s.note_file(n)
        return n

    def ab(self) -> str:
        return f"{self.a.label}->{self.b.label}"

    def ba(self) -> str:
        return f"{self.b.label}->{self.a.label}"


def record(ctx: Ctx, stage: str, ok: bool, t0: float, paths: list[str], details: list[str]) -> None:
    secs = time.monotonic() - t0
    ctx.results.append({"stage": stage, "ok": bool(ok), "seconds": round(secs, 1), "paths": paths,
                        "details": details, "combo": ctx.args.combo})
    for d in details:
        note(f"  {stage}: {d}")
    note(f"RESULT {stage}: {'PASS' if ok else 'FAIL'} ({secs:.0f} s; path {', '.join(paths) or '?'})")


def usable_ticket(ctx: Ctx, ticket: str, issuer: Side, details: list[str]) -> str:
    """As in e2e_mac_android.py: records what the ticket lets the joiner dial;
    with --ticket-relay=patch a ticket without a relay URL gets the issuer's
    home relay (reported as WORKAROUND)."""
    info = ticket_info(ticket)
    details.append(f"{issuer.label} ticket: relay={'yes' if info['relay'] else 'NO'}, {info['addrs']} direct "
                   f"addresses ({info['public_addrs']} public)")
    if ctx.args.ticket_drop_direct:
        details.append("DIAGNOSTIC: direct addresses removed from the ticket (--ticket-drop-direct)")
        ticket = ticket_with_relay(ticket, None, drop_direct=True)
    if info["relay"] or ctx.args.ticket_relay == "off":
        return ticket
    relay = wait_until(issuer.home_relay, 30, 2)
    if not relay:
        details.append(f"{issuer.label} reported no home relay within 30 s; ticket left as is")
        return ticket
    details.append(f"WORKAROUND: ticket had no relay URL; added the {issuer.label}'s home relay {relay}")
    return ticket_with_relay(ticket, relay)


def state_paths(ctx: Ctx) -> list[str]:
    return [f"{s.label} sees {'>'.join(s.states()) or '?'}" for s in (ctx.a, ctx.b)]


# ----------------------------------------------------------------- stages
def pair(ctx: Ctx, stage: str, host: Side, joiner: Side, host_inst: str, join_inst: str) -> None:
    t0 = time.monotonic()
    details: list[str] = []
    ctx.prepare()
    host_text = f"hello_{joiner.label}_from_{host.label}_你好_{ctx.run_id}" if host.kind != "android" else \
        f"hello_{joiner.label}_from_{host.label}_{ctx.run_id}"
    join_text = f"hello_{host.label}_from_{joiner.label}_{ctx.run_id}"
    joiner.stop()
    host.launch(host_inst, fresh=True, ticket_out=True, auto_accept=True, send_text=host_text)
    ticket = wait_until(host.read_ticket, 90, 1)
    if not ticket:
        raise Fail(f"{host.label} wrote no ticket")
    ticket = usable_ticket(ctx, ticket, host, details)
    t_join = time.monotonic()
    joiner.launch(join_inst, fresh=True, join=ticket, send_text=join_text)
    wait_until(lambda: joiner.joined() or joiner.join_error(), ctx.args.short_timeout, 1)
    ms = joiner.joined()
    paired = ms is not None and wait_until(host.accepted, 60, 1)
    details.append(f"paired={bool(paired)} {joiner.label} joined={ms is not None} "
                   f"(join call {ms or '?'} ms, {time.monotonic() - t_join:.0f} s from launch)")
    if joiner.join_error():
        details.append(f"{joiner.label} join failed: {joiner.join_error()}")
    texts = paired and wait_until(lambda: host.got_text(join_text) and joiner.got_text(host_text),
                                  ctx.args.short_timeout, 1)
    details.append(f"text both ways={bool(texts)}")
    record(ctx, stage, bool(paired and texts), t0, state_paths(ctx), details)


def stage_pair_ab(ctx: Ctx) -> None:
    pair(ctx, "pair_ab", ctx.a, ctx.b, "main", "main")


def stage_pair_ba(ctx: Ctx) -> None:
    pair(ctx, "pair_ba", ctx.b, ctx.a, "host2", "join2")


def stage_files(ctx: Ctx) -> None:
    t0 = time.monotonic()
    a, b, mib = ctx.a, ctx.b, ctx.args.file_mb
    details: list[str] = []
    ab, ba = ctx.name("ab", mib), ctx.name("ba", mib)
    a.launch(send_gen=(ab, mib, 21))
    b.launch(send_gen=(ba, mib, 22))
    ok = wait_until(lambda: b.done(ab) and a.done(ba), ctx.args.timeout, 2)
    d1, d2 = b.done(ab), a.done(ba)
    details += [fmt_done(b.label, ab, d1), fmt_done(a.label, ba, d2)]
    h1 = compare(ctx.ab(), sha256(generated_file(ctx.work / "src" / ab, mib, 21)), b.file_sha(ab), details)
    h2 = compare(ctx.ba(), sha256(generated_file(ctx.work / "src" / ba, mib, 22)), a.file_sha(ba), details)
    paths = [f"{ctx.ab()} {d1['via'] if d1 else '?'}", f"{ctx.ba()} {d2['via'] if d2 else '?'}"]
    record(ctx, "files", bool(ok and h1 and h2), t0, paths, details)


def resume(ctx: Ctx, stage: str, sender: Side, receiver: Side, seed: int) -> None:
    t0 = time.monotonic()
    a = ctx.args
    details: list[str] = []
    direction = f"{sender.label}->{receiver.label}"
    name = ctx.name(f"resume-{sender.role}{receiver.role}".lower(), a.resume_mb)
    size = a.resume_mb << 20
    receiver.launch()
    sender.launch(send_gen=(name, a.resume_mb, seed))
    reached = wait_until(lambda: receiver.part_size(name) > size * a.kill_at or receiver.file_size(name) == size,
                         a.timeout, 0.5)
    ok = False
    if not reached:
        details.append(f"no partial file appeared on the {receiver.label}")
    elif receiver.file_size(name) == size:
        details.append("the download finished before it could be interrupted; use a larger --resume-mb")
    else:
        receiver.kill()
        time.sleep(2)
        kept = receiver.part_size(name)
        details.append(f"killed the {receiver.label} app with {kept} of {size} bytes in {name}.fbpart")
        t1 = time.monotonic()
        receiver.launch()
        details.append(resumed_note(lambda: receiver.part_size(name), lambda: receiver.file_size(name) == size, kept))
        done = wait_until(lambda: receiver.file_size(name) == size, a.timeout, 2)
        details.append(f"finished={bool(done)} {time.monotonic() - t1:.0f} s after the restart")
        ok = bool(done) and compare(direction, sha256(generated_file(ctx.work / "src" / name, a.resume_mb, seed)),
                                    receiver.file_sha(name), details)
    d = wait_until(lambda: receiver.done(name), 30 if ok else 1, 2)
    details.append(fmt_done(receiver.label, name, d))
    record(ctx, stage, ok, t0, [f"{direction} {d['via'] if d else '?'}"], details)


def stage_resume_ab(ctx: Ctx) -> None:
    resume(ctx, "resume_ab", ctx.a, ctx.b, 23)


def stage_resume_ba(ctx: Ctx) -> None:
    resume(ctx, "resume_ba", ctx.b, ctx.a, 24)


def stage_security(ctx: Ctx) -> None:
    t0 = time.monotonic()
    ok, details = True, []
    for s in (ctx.a, ctx.b):
        if s.kind in ("ios", "android"):
            s.stop()
            r, d = s.security()
            ok = ok and r
            details += d
    record(ctx, "security", ok, t0, [], details)


STAGES = {"pair_ab": stage_pair_ab, "files": stage_files, "resume_ab": stage_resume_ab,
          "resume_ba": stage_resume_ba, "pair_ba": stage_pair_ba, "security": stage_security}


# ----------------------------------------------------------------- evidence
def write_evidence(ctx: Ctx, dest: Path) -> None:
    dest.mkdir(parents=True, exist_ok=True)
    files: list[Path] = []
    for s in (ctx.a, ctx.b):
        if isinstance(s, IosSide):
            s.evidence_core()
        files += s.evidence()
    for f in files:
        if not f.exists() or not f.is_file():
            continue
        lines = [mask(l) for l in f.read_text(encoding="utf-8", errors="replace").splitlines()
                 if base._KEEP.search(l) or "local addr" in l or "ignoring launch options" in l]
        (dest / f"{f.stem}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


def main() -> int:
    hooks = APP_DIR / "build" / "hooks"
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--combo", choices=COMBOS, default="mac-ios", help="A-B (A issues the first ticket)")
    ap.add_argument("--stages", default=",".join(ALL_STAGES), help="comma-separated, from: " + ",".join(ALL_STAGES))
    ap.add_argument("--udid", default="82137520-76EA-57A2-8CB9-97911852ABB6", help="iPhone (devicectl identifier)")
    ap.add_argument("--ios-hooks-app", type=Path, default=hooks / "ios" / "Runner.app",
                    help="iOS dev app with test hooks (.app)")
    ap.add_argument("--ios-default-app", type=Path, default=hooks / "ios-default" / "Runner.app",
                    help="normal iOS app (.app), for `security`")
    ap.add_argument("--ios-home", default="relative",
                    help="relative (default: the dev app resolves test paths against its container) or the container's "
                         "absolute path")
    ap.add_argument("--ios-poll", type=float, default=3.0, help="seconds between copies of the iPhone test log")
    ap.add_argument("--serial", default="41130DLJH001A7", help="Pixel (adb serial)")
    ap.add_argument("--adb", default=shutil.which("adb") or "adb")
    ap.add_argument("--hooks-apk", type=Path, default=hooks / "app-release-hooks.apk")
    ap.add_argument("--default-apk", type=Path, default=hooks / "app-release-default.apk")
    ap.add_argument("--mac-app", type=Path, default=hooks / "macos" / "FerryBeam.app")
    ap.add_argument("--mac-launch", choices=["exec", "open"], default="exec")
    ap.add_argument("--work", type=Path, default=Path(tempfile.gettempdir()) / "fb-e2e-ios")
    ap.add_argument("--evidence", type=Path, help="filtered, masked logs (default <work>/evidence)")
    ap.add_argument("--file-mb", type=int, default=2, help="size of the files in `files` (MiB)")
    ap.add_argument("--resume-mb", type=int, default=4, help="size of the files in the resume stages (MiB)")
    ap.add_argument("--kill-at", type=float, default=0.25, help="interrupt when this share has arrived")
    ap.add_argument("--timeout", type=float, default=420,
                    help="seconds to wait for a transfer step (relay: 2-4 MiB take 60-160 s)")
    ap.add_argument("--short-timeout", type=float, default=120,
                    help="seconds to wait for joining and for texts (normally a few seconds)")
    ap.add_argument("--log-directives", default=DEFAULT_LOG)
    ap.add_argument("--ticket-relay", choices=["patch", "off"], default="patch")
    ap.add_argument("--ticket-drop-direct", action="store_true")
    ap.add_argument("--skip-install", action="store_true", help="use the builds already on the phones")
    ap.add_argument("--keep", action="store_true", help="keep Pixel app data and the Mac test data")
    ap.add_argument("--no-preflight", action="store_true", help="skip the unlocked / Wi-Fi checks")
    args = ap.parse_args()

    stages = [s.strip() for s in args.stages.split(",") if s.strip()]
    unknown = [s for s in stages if s not in STAGES]
    if unknown:
        ap.error(f"unknown stage(s): {unknown}")
    if NEEDS_PAIRING & set(stages) and "pair_ab" not in stages:
        stages.append("pair_ab")
    stages = [s for s in ALL_STAGES if s in stages]
    args.work = args.work.resolve()
    for p in ("mac_app", "hooks_apk", "default_apk", "ios_hooks_app", "ios_default_app"):
        setattr(args, p, getattr(args, p).expanduser().resolve())
    if args.work.exists():
        shutil.rmtree(args.work)
    (args.work / "src").mkdir(parents=True)
    base._summary_path = args.work / "summary.txt"
    ctx = Ctx(args)
    note(f"e2e_ios: combo={args.combo} (A={ctx.a.label}, B={ctx.b.label}) stages={','.join(stages)} work={args.work}")

    aborted = None
    try:
        paired = True
        for s in stages:
            note(f"=== {s}")
            t0 = time.monotonic()
            if s in NEEDS_PAIRING and not paired:
                record(ctx, s, False, t0, [], ["skipped: pair_ab failed"])
                continue
            try:
                STAGES[s](ctx)
            except (InstallFail, DeviceLocked, DeviceUnresponsive) as e:
                record(ctx, s, False, t0, [], [f"aborted: {e}"])
                aborted = str(e)
                break
            except Fail as e:
                record(ctx, s, False, t0, [], [f"aborted: {e}"])
            if s == "pair_ab":
                paired = ctx.results[-1]["ok"]
    except KeyboardInterrupt:
        aborted = "interrupted"
        note("interrupted")
    finally:
        for s in (ctx.a, ctx.b):
            try:
                s.cleanup()
            except Exception as e:  # cleanup must go on
                note(f"cleanup {s.label}: {e!r}")
        dest = args.evidence or (args.work / "evidence")
        try:
            write_evidence(ctx, dest)
        except Exception as e:
            note(f"evidence: {e!r}")
        if not args.keep:
            shutil.rmtree(args.work / "src", ignore_errors=True)
            shutil.rmtree(args.work / "ios-received", ignore_errors=True)
        (args.work / "summary.json").write_text(json.dumps({"combo": args.combo, "aborted": aborted,
                                                            "results": ctx.results}, ensure_ascii=False, indent=2),
                                                encoding="utf-8")
        note(f"evidence (masked) in {dest}; raw logs in {args.work}")
        for r in ctx.results:
            print(f"RESULT {r['stage']}: {'PASS' if r['ok'] else 'FAIL'} {r['seconds']} s  {'; '.join(r['paths'])}")
    ok = bool(ctx.results) and all(r["ok"] for r in ctx.results) and not aborted
    print("OVERALL: PASS" if ok else "OVERALL: FAIL")
    if aborted and "locked" in aborted:
        print("iPhone is locked: ask its owner to unlock it, then run again")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
