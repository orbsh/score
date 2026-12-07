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

# A run that uses `rand` is only comparable when the sequence starts in the same place;
# the CLI takes the seed from the driver, so every run here gets the same one. It changes
# nothing for programs that never touch `rand`.
SEED = ["--seed", "7"]

# `bound` is a method-table example: it names `recall`, which only a host layer provides.
# The CLI's stack is `std` + `rand` + `ask`, so this one refusing is the CLI being honest —
# asserted below as an expected failure rather than counted as a defect.
EXPECTED_FAIL = {"bound": "no method `recall`"}

# `roll` shows the other half of the same fact. What the example promises holds: a value
# that already fired is in the journal and is not re-rolled on replay. What cannot hold is
# a draw that happens AFTER a resume matching the uninterrupted run — the generator lives
# in the host's `rand` collection, is not journaled, and starts again from the seed. `--seed`
# makes a straight run repeatable; it cannot make a stepped run equal to it.
HOST_STATE = {"roll": "the rand generator is the host's: a draw after a resume starts from the seed again"}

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

    ins = [x for pair in INPUTS.get(name, []) for x in ("--in", pair)] + SEED
    rc, straight, _, err = run(["run", str(path), "--journal", j] + ins)
    if rc != 0:
        detail = (err or "").strip()
        if name in EXPECTED_FAIL and EXPECTED_FAIL[name] in detail:
            return {"name": name, "status": "expected-failure", "detail": EXPECTED_FAIL[name]}
        return {"name": name, "status": "run-failed", "detail": detail[:200]}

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
    if not same and name in HOST_STATE:
        status = "host-state"
    elif same and complete_ok:
        status = "ok"
    elif same:
        status = "complete-journal-left-work"
    else:
        status = "differs"
    return {
        "name": name,
        "status": status,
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
        mark = {
            "ok": ".",
            "differs": "D",
            "host-state": "H",
            "complete-journal-left-work": "L",
        }.get(r["status"], "!")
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