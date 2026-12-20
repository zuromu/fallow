"""hosted.py <project> <ledger|same-files> <loops>: rows of one project. `main` and `v4` run in turn on this machine.

Peak RSS and wall time: <loops> runs (10 in the ledger method), all threads, median.
Instructions: up to 3 Cachegrind runs with one thread. A hosted runner has no hardware counters.
A `-same` row gives `v4` the four test patterns that `main` ignores by default, so both builds read the same files.
"""
import json, os, re, shutil, statistics, subprocess, sys, time
project, rows, loops = sys.argv[1], sys.argv[2], int(sys.argv[3])
COMMANDS = {"ledger": ("dead-code", "bare"), "same-files": ("bare", "bare-same", "audit", "audit-same")}[rows]
SAME = "/tmp/same-files.json"
json.dump({"duplication": {"ignore": ["**/*.test.*", "**/*.spec.*", "**/__tests__/**", "**/__mocks__/**"]}}, open(SAME, "w"))
BIN = {n: "/tmp/bin/" + n for n in ("main", "v4")}
base = {k: os.environ[k] for k in ("PATH", "HOME")} | dict(LC_ALL="C", CI="1", NO_COLOR="1", DO_NOT_TRACK="1", FALLOW_SUGGESTIONS="off",
        FALLOW_UPDATE_CHECK="off", FALLOW_TELEMETRY="0")
def run(who, command, state, prefix=(), extra=()):
    env = base | {"FALLOW_CACHE_DIR": f"/tmp/cache/{command}-{who}"}
    name = command.removesuffix("-same")
    scope = {"bare": [], "dead-code": ["dead-code"], "audit": ["audit", "--base", "HEAD~10"]}[name]
    config = ["--config", SAME] if command != name and who == "v4" else []
    args = [*prefix, BIN[who], *scope, *config, "--quiet", "--format", "json", "--root", "/tmp/p",
            *(["--no-cache"] if state == "cold" else []), *extra]
    with open("/tmp/report.json", "wb") as out:
        start = time.perf_counter()
        child = subprocess.Popen(args, env=env, stdout=out, stderr=subprocess.DEVNULL)
        _, status, usage = os.wait4(child.pid, 0)
        wall = (time.perf_counter() - start) * 1000
    child.returncode = os.waitstatus_to_exitcode(status)
    assert child.returncode in (0, 1), (args, child.returncode)
    json.load(open("/tmp/report.json", "rb"))
    return wall, usage.ru_maxrss / 1024
for command in COMMANDS:
    for state in ("cold", "warm"):
        shutil.rmtree("/tmp/cache", ignore_errors=True)
        for who in BIN:
            run(who, command, state)
        got = {who: {"instructions_G": [], "rss_MiB": [], "wall_ms": []} for who in BIN}
        for turn in range(loops):
            for who in (list(BIN) if turn % 2 == 0 else list(BIN)[::-1]):
                wall, rss = run(who, command, state)
                got[who]["wall_ms"].append(wall)
                got[who]["rss_MiB"].append(rss)
        for turn in range(min(3, loops)):
            for who in (list(BIN) if turn % 2 == 0 else list(BIN)[::-1]):
                run(who, command, state, ["valgrind", "--tool=cachegrind", "--cache-sim=no", "--cachegrind-out-file=/dev/null", "--log-file=/tmp/cg"], ["--threads", "1"])
                got[who]["instructions_G"].append(int(re.search(r"I +refs: +([\d,]+)", open("/tmp/cg").read())[1].replace(",", "")) / 1e9)
        for metric in got["main"]:
            a, b = (statistics.median(got[w][metric]) for w in BIN)
            spread = " / ".join(f"{min(got[w][metric]):.2f} to {max(got[w][metric]):.2f}" for w in BIN)
            print(f"ROW | {project} | {command} | {state} | {metric} | {a:.2f} | {b:.2f} | {(b / a - 1) * 100:+.1f}% | {spread} |", flush=True)
