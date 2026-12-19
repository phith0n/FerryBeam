#!/usr/bin/env python3
"""FerryBeam command line smoke test (real network, several local instances).

Usage (from the repository root, after `cargo build --release -p ferrybeam-cli`):

    python crates/ferrybeam-cli/smoke/smoke.py [--bin target/release/ferrybeam.exe]
        [--big-mb 150] [--only 1,2,3] [--keep]

Each instance is a separate `--data-dir` with its own `ferrybeam run` process;
the scenarios drive them with one-shot commands over the local channel.
Scenarios (messages go to "all devices" unless a scenario says otherwise):
  1 pairing           A creates a ticket, B uses it (A has no other device: nobody is asked); member lists match
  2 text              text both ways; timelines identical
  3 big file          > 100 MB random file, hash compare, time and throughput
  4 resume            kill the receiver mid-transfer, restart, transfer resumes
  5 directory         nested directory kept inside the data dir; export rebuilds structure, hashes compare
  6 policies          Offline / DirectOnly behaviour (as far as testable locally)
  7 removal           C joins, A removes C; C cannot send any more, A's later "all devices" text skips C
  8 one-shot          A without `run`: text / send (exits after B has the file) / ticket --yes + pair
  9 leave             E joins, E leaves; A and B stop listing E, E ends up alone
 10 to one device     A sends text and a file to B only; F (third member) has neither, `download` is not_found
 11 from a recipient  A sends a file to B and F; B downloads, A stops, F gets it from B; hashes equal
 12 offline recipient B offline, A texts B: waiting; B back: delivered
 13 delete            `delete` only here; `delete --everywhere` removes it on every device involved,
                      including one that was offline at the time
Scenarios 2-13 need 1; 10-13 pair a third instance F into A's circle when it is not a member yet.
Only the Python standard library is used.
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
DEFAULT_BIN = ROOT / "target" / "release" / ("ferrybeam.exe" if os.name == "nt" else "ferrybeam")

RESULTS = []  # (scenario, status, details)

# Never touch FerryBeam's official relay or server (every instance inherits
# this): an unset relay setting then means iroh's public relays and an unset
# server setting means no server.
os.environ["FERRYBEAM_NO_OFFICIAL_SERVICES"] = "1"


def log(msg):
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


class Fail(Exception):
    pass


def wait_until(fn, timeout, what, interval=0.3):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        last = fn()
        if last:
            return last
        time.sleep(interval)
    raise Fail(f"timed out after {timeout}s waiting for: {what} (last={last!r})")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(1 << 20)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def random_file(path, size):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        left = size
        while left:
            n = min(left, 8 << 20)
            f.write(os.urandom(n))
            left -= n
    return sha256(path)


class Instance:
    def __init__(self, name, work, binary):
        self.name = name
        self.dir = work / name
        self.bin = str(binary)
        self.proc = None
        self.events = []
        self.lock = threading.Lock()
        self.logf = None

    # one-shot command with --json; returns (exit code, parsed json)
    def cmd(self, *args, timeout=120, check=True):
        argv = [self.bin, "--data-dir", str(self.dir), "--json", *map(str, args)]
        p = subprocess.run(argv, capture_output=True, timeout=timeout, encoding="utf-8")
        lines = [l for l in p.stdout.splitlines() if l.strip()]
        data = json.loads(lines[-1]) if lines else None
        if check and p.returncode != 0:
            shown = args[0] if args and args[0] == "pair" else " ".join(map(str, args))
            raise Fail(f"{self.name}: `{shown}` exited {p.returncode}: {data} {p.stderr.strip()}")
        return p.returncode, data

    def popen_cmd(self, *args):
        argv = [self.bin, "--data-dir", str(self.dir), "--json", *map(str, args)]
        err = open(self.dir.parent / f"{self.name}-{args[0]}.err", "a", encoding="utf-8")
        return subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=err, encoding="utf-8")

    def start(self):
        self.logf = open(self.dir.parent / f"{self.name}-run.log", "a", encoding="utf-8")
        t0 = time.time()
        self.proc = subprocess.Popen(
            [self.bin, "--data-dir", str(self.dir), "--json", "run"],
            stdout=subprocess.PIPE, stderr=self.logf, encoding="utf-8",
        )
        threading.Thread(target=self._pump, args=(self.proc,), daemon=True).start()
        # Wait for the `started` line instead of polling with one-shot commands,
        # which would start a temporary node and compete for the data directory.
        proc = self.proc

        def started():
            if proc.poll() is not None:
                raise Fail(f"{self.name}: `run` exited with {proc.returncode} (see {self.name}-run.log)")
            return any(e.get("event") == "started" for e in self.evs(since=t0))
        wait_until(started, 30, f"{self.name} run started")
        if self.cmd("info")[1].get("daemon") is not True:
            raise Fail(f"{self.name}: one-shot command did not use the running process")

    def _pump(self, proc):
        for line in proc.stdout:
            self.logf.write(line)
            self.logf.flush()
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            ev["_t"] = time.time()
            with self.lock:
                self.events.append(ev)

    def evs(self, kind=None, since=0.0):
        with self.lock:
            return [e for e in self.events if (kind is None or e.get("event") == kind) and e["_t"] >= since]

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.cmd("stop", check=False)
            try:
                self.proc.wait(15)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.proc = None

    def kill(self):
        """Hard kill (TerminateProcess / SIGKILL): no graceful shutdown."""
        self.proc.kill()
        self.proc.wait()
        self.proc = None

    def device_id(self):
        return self.cmd("info")[1]["device"]["id"]

    def item(self, item_id):
        return self.cmd("item", item_id)[1]

    def timeline(self, limit=500):
        return self.cmd("timeline", "--limit", limit)[1]["items"]


def wait_done(inst, item_id, timeout):
    def check():
        it = inst.item(item_id)
        if it["state"] in ("failed", "source_unavailable"):
            raise Fail(f"{inst.name}: download of {item_id} failed: {it}")
        if it["state"] == "need_relay_confirm":
            log(f"{inst.name}: relay confirmation requested for {item_id}; allowing")
            inst.cmd("confirm-relay", item_id)
        return it if it["state"] == "done" else None
    return wait_until(check, timeout, f"{inst.name} download {item_id}", interval=0.5)


def pair(host, joiner, asked):
    """`joiner` (on its own) uses a ticket of `host`. `asked`: whether `host` has to
    confirm (it does when it has other devices already: the ticket is a text code)."""
    t = host.cmd("ticket")[1]["ticket"]
    log(f"{joiner.name} pairs with {host.name}")
    p = joiner.popen_cmd("pair", t)
    seen = []

    def step():
        for r in host.cmd("requests")[1]["requests"]:
            seen.append(r)
            host.cmd("accept", r["request_id"])
        return p.poll() is not None

    wait_until(step, 180, f"pairing of {joiner.name} with {host.name}", interval=0.3)
    out, err = p.communicate(timeout=30)
    if p.returncode != 0:
        raise Fail(f"pair failed ({p.returncode}): {out.strip()} (stderr in work dir)")
    if bool(seen) != asked:
        raise Fail(f"{host.name} was {'asked' if seen else 'not asked'} to confirm {joiner.name}; expected asked={asked}")
    return (seen[0] if seen else None), json.loads(out.strip().splitlines()[-1])


def members(inst):
    c = inst.cmd("devices")[1]
    return c["id"], sorted(m["id"] for m in c["members"]), c


def state_of(inst, device_id):
    """Connection state `inst` reports for member `device_id` (None: not a member)."""
    return next((m["state"] for m in members(inst)[2]["members"] if m["id"] == device_id), None)


def has(inst, item_id):
    return inst.cmd("item", item_id, check=False)[0] == 0


def lacks(inst, item_id):
    code, data = inst.cmd("item", item_id, check=False)
    if code == 0:
        return False
    if (data or {}).get("error", {}).get("code") != "not_found":
        raise Fail(f"{inst.name}: `item {item_id}` failed unexpectedly: {data}")
    return True


def delivery(inst, item_id, device_id):
    """State of the delivery of `inst`'s message `item_id` to `device_id`."""
    it = inst.item(item_id)
    return next((d["state"] for d in it["deliveries"] if d["device"] == device_id), None)


def third(ctx):
    """F as the third member of A's circle, running and connected to A and B."""
    A, B, F = ctx["A"], ctx["B"], ctx["F"]
    if F.proc is None:
        F.start()
    fid = F.device_id()
    if fid not in members(A)[1]:
        pair(A, F, asked=True)
        ctx["f_paired"] = True
    bid = B.device_id()
    wait_until(lambda: fid in members(B)[1], 60, "B lists F")
    wait_until(lambda: state_of(F, A.device_id()) not in (None, "offline") and state_of(F, bid) not in (None, "offline"),
               60, "F connected to A and B")
    return F


def paths_seen(inst, since):
    seen = {}
    for e in inst.evs("transfer_progress", since):
        if e["state"] == "downloading" or e["state"] == "done":
            seen[e["path"]] = seen.get(e["path"], 0) + 1
    return seen


# ---------------------------------------------------------------- scenarios

def s1_pairing(ctx):
    A, B = ctx["A"], ctx["B"]
    # A has no other device yet: nobody is asked.
    _, joined = pair(A, B, asked=False)
    wait_until(lambda: members(A)[:2] == members(B)[:2] and len(members(A)[1]) == 2, 30,
               "member lists equal")
    cid, ids, ca = members(A)
    _, _, cb = members(B)
    st_a = {m["name"]: m["state"] for m in ca["members"] if not m["is_self"]}
    wait_until(lambda: all(m["state"] != "offline" for m in members(B)[2]["members"] if not m["is_self"]),
               30, "B connected to A")
    st_b = {m["name"]: m["state"] for m in members(B)[2]["members"] if not m["is_self"]}
    return f"circle {cid[:10]}, members {[i[:10] for i in ids]}, A sees {st_a}, B sees {st_b}, A was not asked, pair synced={joined['synced']}"


def s2_text(ctx):
    A, B = ctx["A"], ctx["B"]
    a = A.cmd("text", "你好，来自 A")[1]["id"]
    b = B.cmd("text", "hello from B 🚀")[1]["id"]

    def same():
        ta = [(i["id"], i.get("text")) for i in A.timeline() if i["kind"] == "text"]
        tb = [(i["id"], i.get("text")) for i in B.timeline() if i["kind"] == "text"]
        ids = {x[0] for x in ta}
        return ta if ta == tb and a in ids and b in ids else None
    tl = wait_until(same, 30, "identical text timelines")
    return f"{len(tl)} text items identical on A and B (order and content)"


def s3_big(ctx):
    A, B, work, mb = ctx["A"], ctx["B"], ctx["work"], ctx["big_mb"]
    src = work / "src" / "big.bin"
    size = mb << 20
    log(f"creating {mb} MiB random file")
    digest = random_file(src, size)
    since = time.time()
    t0 = time.time()
    item_id = A.cmd("send", str(src))[1]["ids"][0]
    it = wait_done(B, item_id, 900)
    dt = time.time() - t0
    got = sha256(it["local_path"])
    if got != digest:
        raise Fail(f"hash mismatch: {got} != {digest}")
    rate = size / dt / (1 << 20)
    ctx["big_rate"] = rate
    return (f"{size} bytes, sha256 {digest[:16]}…, equal; {dt:.2f}s from send to done, "
            f"{rate:.1f} MiB/s, paths seen on B: {paths_seen(B, since)}, "
            f"relay_confirm_needed: {len(B.evs('relay_confirm_needed', since))}")


def s4_resume(ctx):
    A, B, work, mb = ctx["A"], ctx["B"], ctx["work"], ctx["big_mb"]
    size = max(mb, 300) << 20
    src = work / "src" / "resume.bin"
    log(f"creating {size >> 20} MiB random file")
    digest = random_file(src, size)
    since = time.time()
    item_id = A.cmd("send", str(src))[1]["ids"][0]

    def progressed():
        for e in B.evs("transfer_progress", since):
            if e["item"] == item_id and e["state"] == "downloading" and e["bytes_done"] >= size // 10:
                return e
        return None
    dl_dir = B.dir / "files" / "received"   # received files are kept inside the data directory
    ev = wait_until(progressed, 300, "B to receive 10%", interval=0.02)
    B.kill()
    log(f"killed B at event bytes_done={ev['bytes_done']}")
    parts = list(dl_dir.rglob("resume.bin*.fbpart"))
    if not parts:
        raise Fail(f"no .fbpart under {dl_dir}: {list(dl_dir.rglob('*'))}")
    part_size = parts[0].stat().st_size
    if part_size >= size:
        raise Fail(".fbpart already complete; cannot verify resume")
    log(f".fbpart after kill: {part_size} bytes")
    restart = time.time()
    B.start()
    it = wait_done(B, item_id, 900)
    after = [e for e in B.evs("transfer_progress", restart) if e["item"] == item_id]
    first_dl = next((e for e in after if e["state"] in ("downloading", "done")), None)
    got = sha256(it["local_path"])
    if got != digest:
        raise Fail(f"hash mismatch after resume: {got} != {digest}")
    first = first_dl["bytes_done"] if first_dl else None
    if first is None or first < part_size:
        raise Fail(f"progress after restart started at {first}, expected >= {part_size} (.fbpart)")
    if parts[0].exists():
        raise Fail(".fbpart left behind")
    return (f"{size} bytes; killed at event {ev['bytes_done']}, .fbpart {part_size} bytes; "
            f"first progress after restart {first} bytes (state {first_dl['state']}); "
            f"hash equal ({digest[:16]}…); restart→done {time.time() - restart:.2f}s; "
            f"sender id {'<' if A.device_id() < B.device_id() else '>'} receiver id")


def s5_dir(ctx):
    A, B, work = ctx["A"], ctx["B"], ctx["work"]
    root = work / "src" / "tree"
    files = {
        "a.txt": 10, "sub/b.bin": 300_000, "sub/deeper/c.txt": 1, "sub/deeper/空 格.md": 4096,
        "other/d.bin": 2 << 20, "zero.bin": 0,
    }
    want = {}
    for rel, n in files.items():
        want[rel] = random_file(root / rel, n)
    (root / "empty-dir").mkdir(exist_ok=True)
    ids = A.cmd("send", str(root))[1]["ids"]
    if len(ids) != len(files):
        raise Fail(f"expected {len(files)} items, got {len(ids)}")
    for i in ids:
        wait_done(B, i, 120)
    # Kept inside B's data directory, one folder per item; `export` rebuilds
    # the folder structure.
    for i in ids:
        it = B.cmd("item", i)[1]
        if not it.get("internal") or not Path(it["local_path"]).resolve().is_relative_to((B.dir / "files").resolve()):
            raise Fail(f"{i} is not kept inside the data directory: {it.get('local_path')}")
    out = work / "exported"
    B.cmd("export", *ids, "--to", str(out))
    base = out / "tree"
    got = {}
    for p in base.rglob("*"):
        if p.is_file():
            got[p.relative_to(base).as_posix()] = sha256(p)
    if got != want:
        raise Fail(f"structure differs: want {sorted(want)} got {sorted(got)}")
    usage = B.cmd("storage")[1]
    if usage["received_files"] < len(files) or usage["exported_files"] < len(files):
        raise Fail(f"storage usage does not count the files: {usage}")
    dry = B.cmd("cleanup", "--exported", "--dry-run")[1]["report"]
    if dry["files"] < len(files):
        raise Fail(f"cleanup --exported --dry-run counts {dry}")
    return (f"{len(files)} files in nested dirs kept inside B's data directory; export rebuilt the structure, "
            f"hashes identical; storage counts them; cleanup dry run {dry['files']} files")


def s6_policies(ctx):
    A, B, work = ctx["A"], ctx["B"], ctx["work"]
    notes = []
    info_a = A.cmd("info")[1]
    relay_a = info_a["device"]["relay_url"]
    if relay_a and "ferrybeam.com" in relay_a:
        raise Fail(f"Default: the official relay was used: {relay_a}")
    if info_a["server"]["configured"]:
        raise Fail(f"Default: a server is configured: {info_a['server']}")
    notes.append(f"Default: A relay_url={relay_a}")
    # DirectOnly on B (receiver): a file above the relay threshold must arrive over direct, no confirmation.
    B.cmd("set", "--slow-files", "never")
    assert B.cmd("settings")[1]["slow_files"] == "never"
    src = work / "src" / "do.bin"
    digest = random_file(src, 30 << 20)
    since = time.time()
    item_id = A.cmd("send", str(src))[1]["ids"][0]
    it = wait_done(B, item_id, 300)
    if sha256(it["local_path"]) != digest:
        raise Fail("DirectOnly: hash mismatch")
    p = paths_seen(B, since)
    if "relay" in p:
        raise Fail(f"DirectOnly: bytes reported on relay path: {p}")
    notes.append(f"DirectOnly(B) 30 MiB: done, paths {p}, confirm events "
                 f"{len(B.evs('relay_confirm_needed', since))}")
    B.cmd("set", "--slow-files", "10M")
    # Offline on both: no relay at all; pairing state recovers over direct addresses.
    A.cmd("set", "--relay-policy", "offline")
    B.cmd("set", "--relay-policy", "offline")
    ra = A.cmd("info")[1]["device"]["relay_url"]
    rb = B.cmd("info")[1]["device"]["relay_url"]
    if ra or rb:
        raise Fail(f"Offline: relay_url still set: {ra} {rb}")
    wait_until(lambda: [m["state"] for m in members(B)[2]["members"] if not m["is_self"]] == ["direct"],
               60, "B reconnects to A directly under Offline")
    tid = A.cmd("text", "offline policy text")[1]["id"]
    wait_until(lambda: B.cmd("item", tid, check=False)[0] == 0, 30, "text under Offline")
    src2 = work / "src" / "off.bin"
    d2 = random_file(src2, 25 << 20)
    since = time.time()
    fid = A.cmd("send", str(src2))[1]["ids"][0]
    it = wait_done(B, fid, 300)
    if sha256(it["local_path"]) != d2:
        raise Fail("Offline: hash mismatch")
    notes.append(f"Offline(A,B): relay_url null on both, reconnected direct, text + 25 MiB file ok, "
                 f"paths {paths_seen(B, since)}")
    A.cmd("set", "--relay-policy", "default")
    B.cmd("set", "--relay-policy", "default")
    wait_until(lambda: all(m["state"] != "offline" for m in members(B)[2]["members"] if not m["is_self"]),
               60, "reconnect after restoring Default")
    notes.append("relay path itself not exercised: two local instances always settle on a direct path")
    return "; ".join(notes)


def s7_removal(ctx):
    A, B, C = ctx["A"], ctx["B"], ctx["C"]
    C.start()
    req, _ = pair(A, C, asked=True)
    assert req["name"] == "smoke-C", req
    wait_until(lambda: len(members(B)[1]) == 3 and len(members(C)[1]) == 3, 60, "3 members everywhere")
    cid = C.device_id()
    tid = C.cmd("text", "C before removal")[1]["id"]
    wait_until(lambda: has(A, tid) and has(B, tid), 30, "C's text reaches A and B")
    sent = A.item(tid)
    if not sent["to_all"] or len(sent["recipients"]) != 2:
        raise Fail(f"C's text is not to all devices (A and B): {sent}")
    since = time.time()
    A.cmd("remove", cid)
    wait_until(lambda: len(members(B)[1]) == 2, 30, "B drops C")
    wait_until(lambda: any(e.get("code") == "removed_from_circle" for e in C.evs("error", since)), 60,
               "C learns it was removed")
    c_circle = members(C)
    if len(c_circle[1]) != 1 or c_circle[0] == members(A)[0]:
        raise Fail(f"C still in A's circle: {c_circle}")
    # C is alone now: there is nobody to send to.
    code, out = C.cmd("text", "C after removal", check=False)
    if code == 0 or out["error"]["code"] != "no_recipients":
        raise Fail(f"C could still send after removal: {code} {out}")
    # A's "all devices" text after the removal goes to B only and never reaches C.
    after = A.cmd("text", "A after removing C")[1]["id"]
    rcpt = [r["device"] for r in A.item(after)["recipients"]]
    if cid in rcpt:
        raise Fail(f"A's text after the removal lists C: {rcpt}")
    wait_until(lambda: has(B, after), 30, "B gets A's text")
    time.sleep(5)
    if has(C, after):
        raise Fail("A's text after the removal reached C")
    # Messages are not part of the member ledger: C's earlier text stays on A and B.
    if not (has(A, tid) and has(B, tid)):
        raise Fail("C's text from before the removal disappeared")
    return (f"C removed; B dropped C, C got removed_from_circle and is alone in a new circle; "
            f"C's `text` now fails with no_recipients; A's later all-devices text went to {len(rcpt)} device(s), "
            f"not C, and is not on C after 5s; C's pre-removal text kept on A and B")


def s8_oneshot(ctx):
    """One-shot commands without a running process on the sending side."""
    A, B, work = ctx["A"], ctx["B"], ctx["work"]
    D = Instance("D", work, A.bin)
    D.cmd("init", "--name", "smoke-D")
    A.stop()
    notes = []
    t = time.time()
    code, out = A.cmd("text", "one-shot text from A")
    dt = time.time() - t
    if out["delivered"] is not True:
        raise Fail(f"one-shot text not confirmed: {out}")
    wait_until(lambda: has(B, out["id"]), 10, "B has one-shot text")
    notes.append(f"text: delivered=true in {dt:.2f}s")
    src = work / "src" / "oneshot.bin"
    digest = random_file(src, 40 << 20)
    t = time.time()
    # Default one-shot send: stays online until every recipient has fetched the file, then exits by itself.
    p = A.popen_cmd("send", str(src), "--idle-timeout", "30")
    item_id = wait_until(lambda: next((i["id"] for i in B.timeline(5) if i.get("name") == "oneshot.bin"), None),
                         30, "B sees the one-shot file")
    try:
        it = wait_done(B, item_id, 60)
    except Fail as e:
        # Seen once in four runs and not reproduced since: record what the
        # sender claimed (did it exit early with all_downloaded=true, or
        # time out idle?) and where B's copy stands, so the next failure says
        # which side to look at.
        if p.poll() is None:
            p.kill()
        out, _ = p.communicate(timeout=10)
        raise Fail(f"{e}; one-shot sender exit={p.returncode} after {time.time() - t:.1f}s, "
                   f"stdout={out.strip()[-600:]!r}; B item={B.cmd('item', item_id, check=False)[1]}")
    t_done = time.time()
    if sha256(it["local_path"]) != digest:
        raise Fail("one-shot send: hash mismatch")
    out, err = p.communicate(timeout=60)
    t_exit = time.time()
    res = json.loads(out.strip().splitlines()[-1])
    if p.returncode != 0 or res["delivered"] is not True or res["all_downloaded"] is not True:
        raise Fail(f"one-shot send exited {p.returncode}: {out}")
    states = [d["state"] for d in res["items"][0]["deliveries"]]
    if states != ["delivered"]:
        raise Fail(f"one-shot send: delivery states {states}, expected ['delivered'] (B only)")
    if t_exit - t_done > 10:
        raise Fail(f"one-shot send exited {t_exit - t_done:.1f}s after B finished")
    notes.append(f"send (default): 40 MiB downloaded by B, sender exited on its own {time.time() - t:.1f}s after start "
                 f"(≤{t_exit - t_done:.1f}s after B done), all_downloaded=true, deliveries {states}")
    # One-shot pairing on both sides: A `ticket --yes`, D `pair`.
    tp = A.popen_cmd("ticket", "--yes", "--timeout", "60")
    try:
        first = json.loads(tp.stdout.readline())
        code, joined = D.cmd("pair", first["ticket"], timeout=120, check=False)
        out, err = tp.communicate(timeout=60)
        if code != 0:
            raise Fail(f"D pair exited {code}: {joined}; A ticket exited {tp.returncode}: {out.strip()}")
    finally:
        if tp.poll() is None:
            tp.kill()
            tp.wait()
    final = json.loads(out.strip().splitlines()[-1])
    if tp.returncode != 0 or not final["accepted"]:
        raise Fail(f"one-shot ticket: {tp.returncode} {out}")
    if len(joined["circle"]["members"]) != 3:
        raise Fail(f"D sees {len(joined['circle']['members'])} members")
    notes.append(f"ticket --yes / pair (both one-shot): accepted, D sees 3 members, pair synced={joined['synced']}, "
                 f"ticket synced={final['synced']}")
    t = time.time()
    A.cmd("devices")
    notes.append(f"one-shot `devices` with peers: {time.time() - t:.2f}s")
    A.start()
    return "; ".join(notes)


def s9_leave(ctx):
    A, B, E = ctx["A"], ctx["B"], ctx["E"]
    E.start()
    pair(A, E, asked=True)
    eid = E.device_id()
    wait_until(lambda: eid in members(A)[1] and eid in members(B)[1], 60, "A and B list E")
    t = time.time()
    out = E.cmd("leave")[1]
    dt = time.time() - t
    wait_until(lambda: eid not in members(A)[1] and eid not in members(B)[1], 60, "A and B drop E")
    wait_until(lambda: (lambda c: len(c[1]) == 1 and not c[2]["leaving"])(members(E)), 60, "E alone, not leaving")
    if members(E)[0] == members(A)[0]:
        raise Fail("E still has A's circle id")
    return (f"leave returned in {dt:.1f}s with leaving={out['leaving']}; A and B no longer list E; "
            f"E alone in a new circle, leaving=false")


def s10_to_one(ctx):
    A, B, work = ctx["A"], ctx["B"], ctx["work"]
    F = third(ctx)
    bid, fid = B.device_id(), F.device_id()
    tid = A.cmd("text", "only for B", "--to", "smoke-B")[1]["id"]
    src = work / "src" / "only-b.bin"
    digest = random_file(src, 1 << 20)
    mid = A.cmd("send", str(src), "--to", bid[:8])[1]["ids"][0]
    wait_until(lambda: has(B, tid), 30, "B has the text")
    it = wait_done(B, mid, 120)
    if sha256(it["local_path"]) != digest:
        raise Fail("hash mismatch on B")
    for x in (tid, mid):
        mine = A.item(x)
        if mine["to_all"] or [r["device"] for r in mine["recipients"]] != [bid]:
            raise Fail(f"A's message {x} is not to B only: {mine}")
    wait_until(lambda: delivery(A, tid, bid) == "delivered" and delivery(A, mid, bid) == "delivered", 30,
               "A sees text and file delivered")
    time.sleep(3)
    for x in (tid, mid):
        if not lacks(F, x):
            raise Fail(f"F has {x}")
    code, out = F.cmd("download", mid, check=False)
    if code == 0 or out["error"]["code"] != "not_found":
        raise Fail(f"F `download` of B's file: {code} {out}")
    f_ids = {i["id"] for i in F.timeline()}
    if f_ids & {tid, mid}:
        raise Fail("F's timeline lists B's messages")
    with_b = {i["id"] for i in A.cmd("timeline", "--with", "smoke-B")[1]["items"]}
    with_f = {i["id"] for i in A.cmd("timeline", "--with", "smoke-F")[1]["items"]}
    to_all = {i["id"] for i in A.cmd("timeline", "--to-all", "--limit", 500)[1]["items"]}
    if not {tid, mid} <= with_b or {tid, mid} & (with_f | to_all):
        raise Fail(f"scopes on A: with B {len(with_b)}, with F {len(with_f)}, to-all {len(to_all)}")
    return ("text + 1 MiB file to B only (`--to` by name and by id prefix): B has both (hash equal), "
            "A shows both delivered for B; F has neither, `item` and `download` give not_found; "
            "A's `timeline --with smoke-B` lists them, `--with smoke-F` and `--to-all` do not")


def s11_from_recipient(ctx):
    A, B, work = ctx["A"], ctx["B"], ctx["work"]
    F = third(ctx)
    bid, fid = B.device_id(), F.device_id()
    F.cmd("set", "--auto-download-limit", "0")   # F downloads only when told to
    try:
        src = work / "src" / "shared.bin"
        digest = random_file(src, 20 << 20)
        since = time.time()
        mid = A.cmd("send", str(src), "--to", "smoke-B", "--to", "smoke-F")[1]["ids"][0]
        it = wait_done(B, mid, 300)
        if sha256(it["local_path"]) != digest:
            raise Fail("hash mismatch on B")
        wait_until(lambda: has(F, mid) and F.item(mid)["state"] == "remote", 30, "F has the file message, not downloaded")
        # A file counts as delivered once the recipient has all of it; until then it is "sent".
        wait_until(lambda: delivery(A, mid, bid) == "delivered" and delivery(A, mid, fid) == "sent", 30,
                   "A: delivered to B, sent to F")
        aid = A.device_id()
        A.stop()
        wait_until(lambda: state_of(F, aid) == "offline", 30, "F sees A offline")
        t = time.time()
        F.cmd("download", mid, "--allow-relay", "--timeout", 300, timeout=330)
        dt = time.time() - t
        it = F.item(mid)
        if it["state"] != "done" or sha256(it["local_path"]) != digest:
            raise Fail(f"F's copy is wrong: {it}")
        served = [e for e in B.evs("upload_progress", since)
                  if e["item"] == mid and e["peer"] == fid and e["state"] == "done"]
        if not served:
            raise Fail("B did not report serving the file to F")
    finally:
        if A.proc is None:
            A.start()
        F.cmd("set", "--auto-download-limit", "none", check=False)
    # F tells the author once they are connected again.
    wait_until(lambda: delivery(A, mid, fid) == "delivered", 60, "A learns that F has the file")
    return (f"20 MiB to B and F; B downloaded from A; A stopped; F downloaded from B in {dt:.1f}s "
            f"(B reported the upload to F), hash equal; after A restarted its delivery to F became delivered")


def s12_offline_recipient(ctx):
    A, B = ctx["A"], ctx["B"]
    bid = B.device_id()
    B.stop()
    try:
        wait_until(lambda: state_of(A, bid) == "offline", 30, "A sees B offline")
        tid = A.cmd("text", "while B is offline", "--to", "smoke-B")[1]["id"]
        seen = [delivery(A, tid, bid)]
        time.sleep(3)
        seen.append(delivery(A, tid, bid))
        if any(st not in ("waiting", "mailed") for st in seen):
            raise Fail(f"delivery to an offline B: {seen}")
    finally:
        B.start()
    t = time.time()
    wait_until(lambda: delivery(A, tid, bid) == "delivered", 60, "delivered once B is back")
    dt = time.time() - t
    if B.item(tid)["text"] != "while B is offline":
        raise Fail("B's copy differs")
    return (f"B offline: A's delivery {' → '.join(seen)}; B back: delivered {dt:.1f}s after B's `run` was back up "
            f"(no server in the smoke test, so never `mailed`)")


def s13_delete(ctx):
    A, B = ctx["A"], ctx["B"]
    F = third(ctx)
    fid = F.device_id()
    m1 = A.cmd("text", "delete test: only here", "--to", "smoke-B", "--to", "smoke-F")[1]["id"]
    wait_until(lambda: has(B, m1) and has(F, m1), 30, "B and F have m1")
    out = B.cmd("delete", m1)[1]
    if out["everywhere"] is not False or not lacks(B, m1):
        raise Fail(f"B's local delete: {out}")
    time.sleep(3)
    if not (has(A, m1) and has(F, m1)):
        raise Fail("`delete` on B removed the message elsewhere")
    m2 = A.cmd("text", "delete test: everywhere", "--to", "smoke-B", "--to", "smoke-F")[1]["id"]
    wait_until(lambda: has(B, m2) and has(F, m2), 30, "B and F have m2")
    F.stop()
    try:
        wait_until(lambda: state_of(A, fid) == "offline", 30, "A sees F offline")
        out = A.cmd("delete", m2, "--everywhere")[1]
        if out["everywhere"] is not True or not lacks(A, m2):
            raise Fail(f"A's delete --everywhere: {out}")
        t = time.time()
        wait_until(lambda: lacks(B, m2), 30, "B drops m2")
        dt_b = time.time() - t
    finally:
        F.start()
    t = time.time()
    wait_until(lambda: lacks(F, m2), 60, "F (offline at the time) drops m2 once back")
    dt_f = time.time() - t
    if not has(F, m1) or not has(A, m1):
        raise Fail("m1 (deleted on B only) disappeared from A or F")
    return (f"`delete` on B: gone on B only (A and F keep it); `delete --everywhere` on A: gone on A, "
            f"on B after {dt_b:.1f}s, on F (offline at the time) {dt_f:.1f}s after its `run` was back up")


SCENARIOS = [
    ("1 pairing", s1_pairing), ("2 text", s2_text), ("3 big file", s3_big), ("4 resume", s4_resume),
    ("5 directory", s5_dir), ("6 policies", s6_policies), ("7 removal", s7_removal),
    ("8 one-shot", s8_oneshot), ("9 leave", s9_leave), ("10 to one device", s10_to_one),
    ("11 from a recipient", s11_from_recipient), ("12 offline recipient", s12_offline_recipient),
    ("13 delete", s13_delete),
]


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(DEFAULT_BIN))
    ap.add_argument("--big-mb", type=int, default=150)
    ap.add_argument("--only", default=",".join(str(i) for i in range(1, 14)))
    ap.add_argument("--keep", action="store_true", help="keep the work directory")
    ap.add_argument("--work", help="work directory (default: a new temp dir)")
    args = ap.parse_args()
    only = {int(x) for x in args.only.split(",")} | {1}
    work = Path(args.work) if args.work else Path(tempfile.mkdtemp(prefix="fb-smoke-"))
    work.mkdir(parents=True, exist_ok=True)
    log(f"binary {args.bin}; work dir {work}")
    inst = {n: Instance(n, work, args.bin) for n in ("A", "B", "C", "E", "F")}
    ctx = dict(inst, work=work, big_mb=args.big_mb)
    try:
        for n, i in inst.items():
            i.cmd("init", "--name", f"smoke-{n}")
        inst["A"].start()
        inst["B"].start()
        for name, fn in SCENARIOS:
            if int(name.split()[0]) not in only:
                continue
            log(f"=== {name}")
            t = time.time()
            try:
                detail = fn(ctx)
                RESULTS.append((name, "PASS", detail))
                log(f"PASS {name} ({time.time() - t:.1f}s): {detail}")
            except Exception as e:  # noqa: BLE001 - report and continue
                RESULTS.append((name, "FAIL", f"{type(e).__name__}: {e}"))
                log(f"FAIL {name}: {e}")
                if name.startswith("1 "):
                    break
                for i in inst.values():  # make sure daemons are back for the next scenario
                    wanted = i.name in ("A", "B") or (i.name == "F" and ctx.get("f_paired"))
                    if wanted and i.proc is None:
                        try:
                            i.start()
                        except Exception as e2:  # noqa: BLE001
                            log(f"restarting {i.name}: {e2}")
    finally:
        for i in inst.values():
            try:
                i.stop()
            except Exception as e:  # noqa: BLE001
                log(f"stopping {i.name}: {e}")
                if i.proc:
                    i.proc.kill()
            if i.logf:
                i.logf.close()
        if not args.keep:
            shutil.rmtree(work, ignore_errors=True)
        else:
            log(f"kept {work}")
    print("\n==== summary")
    for name, st, d in RESULTS:
        print(f"{st:4}  {name}: {d}")
    sys.exit(0 if RESULTS and all(r[1] == "PASS" for r in RESULTS) else 1)


if __name__ == "__main__":
    main()
