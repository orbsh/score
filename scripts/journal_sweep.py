#!/usr/bin/env python3
"""Every example, once straight through and once one firing at a time.

The question this answers is the one a corpus can answer and a single test cannot: does a
journal written one firing at a time replay to the same program output, for every example,
or only for the one the resume test happens to name.
"""
import json, os, pathlib, re, shutil, subprocess, sys, tempfile

SCORE = os.environ.get("SCORE", str(pathlib.Path(__file__).resolve().parent.parent / "target/debug/score"))
EX = pathlib.Path(__file__).resolve().parent.parent / "examples"
# The examples say how to run themselves in a `# 跑它：` line; these are those values.
INPUTS = {
    "entry": ["budget=5"],
    "ledger": ['raw="a:2:3\n\nb:1:4"'],
    "lines": ['lines=[{"sku":"a","qty":2},{"sku":"b","qty":3}]'],
    "policy": ['order={"id":"o1","tier":{"variant":"Gold","fields":{}},"lines":[{"sku":"a","qty":2,"unit":30}]}'],
    "purchase": ['purchase={"sku":"a","qty":3,"buyer":{"name":"ann","vip":true}}'],
}

CLI_LINES = re.compile(r"^(journal:|resume:|ok \(|stopped \(|paused \(|suspended:|yield:|trace:)")


def run(args, timeout=60):
    p = subprocess.run([SCORE] + args, capture_output=True, text=True, timeout=timeout)
    out = [l for l in p.stdout.splitlines() if not CLI_LINES.match(l)]
    return p.returncode, "\n".join(out), p.stdout, p.stderr


def sweep_one(path, tmp):
    name = path.stem
    j = os.path.join(tmp, f"{name}.jrn")
    for stale in (j, j + ".0"):
        if os.path.exists(stale):
            os.remove(stale)

    ins = [x for pair in INPUTS.get(name, []) for x in ("--in", pair)]
    rc, straight, _, err = run(["run", str(path), "--journal", j] + ins)
    if rc != 0:
        return {"name": name, "status": "run-failed", "detail": (err or "").strip()[:200]}

    # a journal that was never asked to stop is a complete run: resuming it must do nothing
    rc2, resumed, raw, err2 = run(["run", str(path), "--resume", j] + ins)
    left = [l for l in raw.splitlines() if l.startswith(("print:", "yield:"))]
    complete_ok = rc2 == 0 and not left

    # now the same program one firing at a time: budget 1, resume until it says it is done
    jb = os.path.join(tmp, f"{name}.step.jrn")
    for stale in (jb, jb + ".0"):
        if os.path.exists(stale):
            os.remove(stale)
    rc3, first, _, err3 = run(["run", str(path), "--journal", jb, "--budget", "1"] + ins)
    if rc3 != 0:
        return {"name": name, "status": "budget-failed", "detail": (err3 or "").strip()[:200]}
    pieces = [first]
    rounds = 1
    while rounds < 800:
        rc4, out4, raw4, err4 = run(["run", str(path), "--resume", jb] + ins)
        if rc4 != 0:
            return {"name": name, "status": "resume-failed", "detail": (err4 or "").strip()[:200]}
        pieces.append(out4)
        rounds += 1
        if "ok (" in raw4 or "stopped (" in raw4:
            break

    stepped = "\n".join(p for p in pieces if p)
    same = stepped == straight
    return {
        "name": name,
        "status": "ok" if same and complete_ok else ("differs" if not same else "complete-journal-left-work"),
        "rounds": rounds,
        "straight": straight,
        "stepped": stepped,
        "complete_ok": complete_ok,
    }


def main():
    tmp = tempfile.mkdtemp(prefix="sweep-")
    paths = sorted(EX.glob("*.score"))
    rows = []
    for p in paths:
        r = sweep_one(p, tmp)
        rows.append(r)
        mark = {"ok": ".", "differs": "D", "complete-journal-left-work": "L"}.get(r["status"], "!")
        print(mark, r["name"], r.get("rounds", ""), flush=True)
    shutil.rmtree(tmp, ignore_errors=True)

    ok = [r for r in rows if r["status"] == "ok"]
    print(f"\n{len(ok)}/{len(rows)} replay identically")
    for r in rows:
        if r["status"] != "ok":
            print(f"\n== {r['name']}: {r['status']}")
            if "detail" in r:
                print("   ", r["detail"])
            else:
                print("    straight:", json.dumps(r["straight"])[:200])
                print("    stepped: ", json.dumps(r["stepped"])[:200])


if __name__ == "__main__":
    main()