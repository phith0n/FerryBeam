#!/usr/bin/env python3
"""FerryBeam command line smoke test (real network, several local instances).

Usage (from the repository root, after `cargo build --release -p ferrybeam-cli`):

    python crates/ferrybeam-cli/smoke/smoke.py [--bin target/release/ferrybeam.exe]
        [--big-mb 150] [--only 1,2,3] [--keep]

Each instance is a separate `--data-dir` with its own `ferrybeam run` process;
the scenarios drive them with one-shot commands over the local channel.
Scenarios:
  1 pairing           A creates a ticket, B joins, A accepts; member lists match
  2 text              text both ways; timelines identical
  3 big file          > 100 MB random file, hash compare, time and throughput
  4 resume            kill the receiver mid-transfer, restart, transfer resumes
  5 directory         nested directory kept inside the data dir; export rebuilds structure, hashes compare
  6 policies          Offline / DirectOnly behaviour (as far as testable locally)
  7 removal           C joins, A removes C, C can no longer sync
  8 one-shot          A without `run`: text / send (exits after B downloaded) / ticket --yes + join
  9 leave             E joins, E leaves; A and B stop listing E, E ends up alone
Scenarios 2-9 need 1. Only the Python standard library is used.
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
            shown = args[0] if args and args[0] == "join" else " ".join(map(str, args))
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


def pair(host, joiner):
    t = host.cmd("ticket")[1]["ticket"]
    log(f"{joiner.name} joins {host.name}")
    p = joiner.popen_cmd("join", t)
    req = wait_until(lambda: [r for r in host.cmd("requests")[1]["requests"]], 60,
                     f"pairing request on {host.name}")[0]
    host.cmd("accept", req["request_id"])
    out, err = p.communicate(timeout=180)
    if p.returncode != 0:
        raise Fail(f"join failed ({p.returncode}): {out.strip()} (stderr in work dir)")
    return req, json.loads(out.strip().splitlines()[-1])


def members(inst):
    c = inst.cmd("devices")[1]
    return c["id"], sorted(m["id"] for m in c["members"]), c


def paths_seen(inst, since):
    seen = {}
    for e in inst.evs("transfer_progress", since):
        if e["state"] == "downloading" or e["state"] == "done":
            seen[e["path"]] = seen.get(e["path"], 0) + 1
    return seen


# ---------------------------------------------------------------- scenarios

def s1_pairing(ctx):
    A, B = ctx["A"], ctx["B"]
    req, joined = pair(A, B)
    assert req["name"] == "smoke-B", req
    wait_until(lambda: members(A)[:2] == members(B)[:2] and len(members(A)[1]) == 2, 30,
               "member lists equal")
    cid, ids, ca = members(A)
    _, _, cb = members(B)
    st_a = {m["name"]: m["state"] for m in ca["members"] if not m["is_self"]}
    wait_until(lambda: all(m["state"] != "offline" for m in members(B)[2]["members"] if not m["is_self"]),
               30, "B connected to A")
    st_b = {m["name"]: m["state"] for m in members(B)[2]["members"] if not m["is_self"]}
    return f"circle {cid[:10]}, members {[i[:10] for i in ids]}, A sees {st_a}, B sees {st_b}, join synced={joined['synced']}"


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
    B.cmd("set", "--relay-policy", "direct-only")
    assert B.cmd("settings")[1]["relay_policy"] == "direct_only"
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
    pair(A, C)
    wait_until(lambda: len(members(B)[1]) == 3 and len(members(C)[1]) == 3, 60, "3 members everywhere")
    cid = C.device_id()
    tid = C.cmd("text", "C before removal")[1]["id"]
    wait_until(lambda: A.cmd("item", tid, check=False)[0] == 0 and B.cmd("item", tid, check=False)[0] == 0,
               30, "C's text reaches A and B")
    since = time.time()
    A.cmd("remove", cid)
    wait_until(lambda: len(members(B)[1]) == 2, 30, "B drops C")
    wait_until(lambda: any(e.get("code") == "removed_from_circle" for e in C.evs("error", since)), 60,
               "C learns it was removed")
    c_circle = members(C)
    if len(c_circle[1]) != 1 or c_circle[0] == members(A)[0]:
        raise Fail(f"C still in A's circle: {c_circle}")
    after = C.cmd("text", "C after removal")[1]["id"]
    time.sleep(10)
    leaked = [x.name for x in (A, B) if x.cmd("item", after, check=False)[0] == 0]
    if leaked:
        raise Fail(f"text written after removal reached {leaked}")
    # Also: A's timeline still shows the pre-removal text (cut-off preserved it)
    kept = A.cmd("item", tid, check=False)[0] == 0
    return (f"C removed; B dropped C, C got removed_from_circle and is alone in a new circle; "
            f"C's post-removal text not on A/B after 10s; pre-removal text kept on A: {kept}")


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
    if out["synced"] is not True:
        raise Fail(f"one-shot text not confirmed: {out}")
    wait_until(lambda: B.cmd("item", out["id"], check=False)[0] == 0, 10, "B has one-shot text")
    notes.append(f"text: synced=true in {dt:.2f}s")
    src = work / "src" / "oneshot.bin"
    digest = random_file(src, 40 << 20)
    t = time.time()
    # Default one-shot send: stays online until every online member has downloaded, then exits by itself.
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
    if p.returncode != 0 or res["synced"] is not True or res["all_downloaded"] is not True:
        raise Fail(f"one-shot send exited {p.returncode}: {out}")
    if t_exit - t_done > 10:
        raise Fail(f"one-shot send exited {t_exit - t_done:.1f}s after B finished")
    notes.append(f"send (default): 40 MiB downloaded by B, sender exited on its own {time.time() - t:.1f}s after start "
                 f"(≤{t_exit - t_done:.1f}s after B done), all_downloaded=true")
    # One-shot pairing on both sides: A `ticket --yes`, D `join`.
    tp = A.popen_cmd("ticket", "--yes", "--timeout", "60")
    try:
        first = json.loads(tp.stdout.readline())
        code, joined = D.cmd("join", first["ticket"], timeout=120, check=False)
        out, err = tp.communicate(timeout=60)
        if code != 0:
            raise Fail(f"D join exited {code}: {joined}; A ticket exited {tp.returncode}: {out.strip()}")
    finally:
        if tp.poll() is None:
            tp.kill()
            tp.wait()
    final = json.loads(out.strip().splitlines()[-1])
    if tp.returncode != 0 or not final["accepted"]:
        raise Fail(f"one-shot ticket: {tp.returncode} {out}")
    if len(joined["circle"]["members"]) != 3:
        raise Fail(f"D sees {len(joined['circle']['members'])} members")
    notes.append(f"ticket --yes / join (both one-shot): accepted, D sees 3 members, join synced={joined['synced']}, "
                 f"ticket synced={final['synced']}")
    t = time.time()
    A.cmd("devices")
    notes.append(f"one-shot `devices` with peers: {time.time() - t:.2f}s")
    A.start()
    return "; ".join(notes)


def s9_leave(ctx):
    A, B, E = ctx["A"], ctx["B"], ctx["E"]
    E.start()
    pair(A, E)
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


SCENARIOS = [
    ("1 pairing", s1_pairing), ("2 text", s2_text), ("3 big file", s3_big), ("4 resume", s4_resume),
    ("5 directory", s5_dir), ("6 policies", s6_policies), ("7 removal", s7_removal),
    ("8 one-shot", s8_oneshot), ("9 leave", s9_leave),
]


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=str(DEFAULT_BIN))
    ap.add_argument("--big-mb", type=int, default=150)
    ap.add_argument("--only", default="1,2,3,4,5,6,7,8,9")
    ap.add_argument("--keep", action="store_true", help="keep the work directory")
    ap.add_argument("--work", help="work directory (default: a new temp dir)")
    args = ap.parse_args()
    only = {int(x) for x in args.only.split(",")} | {1}
    work = Path(args.work) if args.work else Path(tempfile.mkdtemp(prefix="fb-smoke-"))
    work.mkdir(parents=True, exist_ok=True)
    log(f"binary {args.bin}; work dir {work}")
    inst = {n: Instance(n, work, args.bin) for n in ("A", "B", "C", "E")}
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
                    if i.name in ("A", "B") and i.proc is None:
                        i.start()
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
