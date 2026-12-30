#!/usr/bin/env python3
"""Run the three benchmark measurements of testing.md section 8 on the input
made by generate.py (one run at a time). The peak RSS is the largest sum over
lcm and its child processes (ADR-097), sampled with `ps`.

    python3 tests/benchmark/measure.py --lcm PATH/lcm --data /tmp/lcm-bench-1m \
        --out /tmp/lcm-bench-1m-run [--runs 1]

(a) source-only        lcm analyze --root DATA --source-list DATA/sources.list
(b) two configurations lcm analyze --root DATA --compile-commands alpha=...
                                                   --compile-commands beta=...
(c) (b) plus --db      the same with --db OUT/bench.db
(d) (b) plus --db and --cache-dir OUT/cache, the cache empty (first run)
(e) the same again, the cache as (d) left it (second run)
(f), (g) (a) with --cache-dir, first and second run

(a)-(c) run with --no-cache: the evaluation of NFR-003 is the first analysis
without the persistent cache, and the user's own cache directory is never used.
(d)-(g) are separate measurements of the cache (testing.md section 8). TMPDIR
is set to a fresh directory so temporary files can be sized. Writes
OUT/report.json and prints it. The data files, outputs, cache and database are
not committed.

    --jobs N     pass --jobs N to every run (default: the tool's own)
    --only a,b   run only these cases, by the letters above (d and e together;
                 f and g together)
"""
import argparse
import json
import os
import platform
import shutil
import subprocess
import threading
import time


def sh(*cmd):
    try:
        return subprocess.run(cmd, capture_output=True, text=True).stdout.strip()
    except OSError:
        return ""


def du(path):
    total = 0
    for root, _, names in os.walk(path):
        for n in names:
            try:
                total += os.path.getsize(os.path.join(root, n))
            except OSError:
                pass
    return total


def machine():
    sysctl = "/usr/sbin/sysctl"
    return {
        "cpu": sh(sysctl, "-n", "machdep.cpu.brand_string") or platform.processor(),
        "cores_physical": sh(sysctl, "-n", "hw.physicalcpu"),
        "cores_logical": sh(sysctl, "-n", "hw.logicalcpu"),
        "ram_bytes": sh(sysctl, "-n", "hw.memsize"),
        "os": "macOS %s (%s)" % (sh("sw_vers", "-productVersion"), platform.platform()),
    }


def tree_rss(root):
    """The RSS of each process of the tree under `root`, in bytes."""
    rows = [line.split() for line in sh("ps", "-A", "-o", "pid=,ppid=,rss=").splitlines()]
    children = {}
    for pid, ppid, rss in rows:
        children.setdefault(ppid, []).append(pid)
    rss_of = {pid: int(rss) * 1024 for pid, _, rss in rows}
    found, todo = [], [str(root)]
    while todo:
        pid = todo.pop()
        if pid in rss_of:
            found.append(rss_of[pid])
            todo += children.get(pid, [])
    return found


def run(name, argv, out, tmp_dir, tracked):
    stdout_path = os.path.join(out, name + ".json")
    shutil.rmtree(tmp_dir, ignore_errors=True)
    os.makedirs(tmp_dir)
    peak = {"tmp": 0, "rss": [0]}
    stop = threading.Event()

    def sample():
        while not stop.is_set():
            peak["tmp"] = max(peak["tmp"], du(tmp_dir) + sum(
                os.path.getsize(p) for p in tracked if os.path.exists(p)))
            time.sleep(0.2)

    def sample_rss(root):
        while not stop.is_set():
            peak["rss"] = max(peak["rss"], tree_rss(root), key=sum)
            time.sleep(0.1)

    env = dict(os.environ, TMPDIR=tmp_dir)
    start = time.monotonic()
    with open(stdout_path, "wb") as so:
        proc = subprocess.Popen(argv, stdout=so, env=env)
        samplers = [threading.Thread(target=sample),
                    threading.Thread(target=sample_rss, args=(proc.pid,))]
        for t in samplers:
            t.start()
        proc.wait()
    wall = time.monotonic() - start
    stop.set()
    for t in samplers:
        t.join()
    return {
        "name": name,
        "argv": argv,
        "exit_code": proc.returncode,
        "wall_seconds": wall,
        "peak_rss_bytes": sum(peak["rss"]),
        # lcm itself first, then its children.
        "peak_rss_bytes_each": peak["rss"],
        "stdout_bytes": os.path.getsize(stdout_path),
        "temp_bytes_peak_sampled": peak["tmp"],
        "stdout_path": stdout_path,
    }


def records(path):
    with open(path, "rb") as f:
        env = json.load(f)
    res = env.get("result") or {}
    files = res.get("files", [])
    functions = sum(len(f.get("functions", [])) for f in files)
    values = sum(len(f.get("values", [])) for f in files) + sum(
        len(fn.get("values", [])) for f in files for fn in f.get("functions", []))
    diag = {}
    for d in env.get("diagnostics", []):
        diag[d["code"]] = diag.get(d["code"], 0) + 1
    status = {}
    for f in files:
        status[f["analysis_status"]] = status.get(f["analysis_status"], 0) + 1
    cache = res.get("cache")
    return {"envelope_status": env.get("status"), "files": len(files), "cache": cache,
            "functions": functions, "metric_values": values,
            "file_status": status, "diagnostics": diag,
            "profiles": [p.get("id") or p.get("build_profile_id") for p in res.get("profiles", [])]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lcm", required=True)
    ap.add_argument("--data", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--runs", type=int, default=1)
    ap.add_argument("--jobs", type=int)
    ap.add_argument("--only")
    a = ap.parse_args()
    data, out = os.path.abspath(a.data), os.path.abspath(a.out)
    os.makedirs(out, exist_ok=True)
    manifest = json.load(open(os.path.join(data, "manifest.json")))
    cc = ["--compile-commands", "alpha=" + os.path.join(data, "alpha", "compile_commands.json"),
          "--compile-commands", "beta=" + os.path.join(data, "beta", "compile_commands.json")]
    base = [a.lcm, "analyze", "--root", data] + (["--jobs", str(a.jobs)] if a.jobs else [])
    db = os.path.join(out, "bench.db")
    cache_dir = os.path.join(out, "cache")
    source = ["--source-list", os.path.join(data, "sources.list")]
    db_files = [db, db + "-wal", db + "-shm", db + "-journal"]
    # (letter, name, argv, files to size and remove first, directories to size and remove first)
    # A letter group is removed before its first case only: e follows d, g follows f.
    plan = [
        ("a", "a_source_only", base + ["--no-cache"] + source, [], []),
        ("b", "b_two_profiles", base + ["--no-cache"] + cc, [], []),
        ("c", "c_two_profiles_db", base + ["--no-cache"] + cc + ["--db", db], db_files, []),
        ("d", "d_two_profiles_db_cache_first",
         base + ["--cache-dir", cache_dir] + cc + ["--db", db], db_files, [cache_dir]),
        ("e", "e_two_profiles_db_cache_second",
         base + ["--cache-dir", cache_dir] + cc + ["--db", db], db_files, None),
        ("f", "f_source_only_cache_first", base + ["--cache-dir", cache_dir] + source,
         [], [cache_dir]),
        ("g", "g_source_only_cache_second", base + ["--cache-dir", cache_dir] + source,
         [], None),
    ]
    only = set(a.only.split(",")) if a.only else None
    report = {"machine": machine(), "tool_version": sh(a.lcm, "--version"),
              "input": manifest, "jobs": a.jobs if a.jobs else "the tool's default (--jobs not given)",
              "runs": []}
    for n in range(a.runs):
        for letter, name, argv, tracked, fresh in plan:
            if only is not None and letter not in only:
                continue
            for p in tracked:
                if os.path.exists(p):
                    os.remove(p)
            for d in fresh or []:
                shutil.rmtree(d, ignore_errors=True)
            r = run(name, argv, out, os.path.join(out, "tmp"), tracked)
            r["run"] = n + 1
            r["records"] = records(r["stdout_path"]) if r["exit_code"] == 0 else None
            if tracked:
                r["db_bytes"] = sum(os.path.getsize(p) for p in tracked if os.path.exists(p))
            if "--cache-dir" in argv:
                r["cache_dir_bytes"] = du(cache_dir)
            report["runs"].append(r)
            print(name, n + 1, r["exit_code"], "%.1fs" % r["wall_seconds"], flush=True)
    with open(os.path.join(out, "report.json"), "w") as f:
        json.dump(report, f, indent=1)
        f.write("\n")
    print(json.dumps(report, indent=1))


if __name__ == "__main__":
    main()
