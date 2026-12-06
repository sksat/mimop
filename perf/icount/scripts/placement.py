#!/usr/bin/env python3
"""Wall-time A/B of essiun-icount workloads across several function placements.

A single link of the emulator is one sample of the code layout: the fused
loops are sensitive to alignment and micro-op cache placement (DESIGN.md
§10.13), so a wall-time difference from one binary can be layout noise.
This script links each source tree with the linker's section shuffling at
several seeds, runs the trees alternately on one pinned CPU and reports the
user-CPU-time ratio per placement together with the mean and spread.

usage: placement.py build --tree NAME=DIR ... --out OUT [--seeds 0,1,2,3,4] [--linker mold|lld] [--jobs N]
       placement.py run --out OUT --fw-dir FW --workload ID[:TICKS] ... [--runs 5] [--cpu 3] [--amount N]

Seed 0 is the unshuffled link. The first --tree is the reference in `run`.
"""
import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
from pathlib import Path


def shuffle_arg(linker, seed):
    if seed == 0:
        return []
    # mold takes a bare seed; lld takes a section glob and a seed.
    value = str(seed) if linker == "mold" else f"*={seed}"
    return ["-C", f"link-arg=-Wl,--shuffle-sections={value}"]


def build(args):
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    seeds = [int(s) for s in args.seeds.split(",")]
    trees = dict(t.split("=", 1) for t in args.tree)
    for name, tree in trees.items():
        for seed in seeds:
            # `cargo rustc` passes the flags to the final crate only, so the
            # dependencies are reused and only the (thin-LTO) link is redone.
            cmd = ["cargo", "rustc", "--locked", "--profile", "profiling", "-p", "essiun-icount",
                   "--bin", "essiun-icount", "-j", str(args.jobs), "--",
                   "-C", f"link-arg=-fuse-ld={args.linker}"] + shuffle_arg(args.linker, seed)
            print("+", name, seed, " ".join(cmd), file=sys.stderr, flush=True)
            subprocess.run(cmd, cwd=tree, check=True)
            # Cargo resolves a relative CARGO_TARGET_DIR against its cwd (the tree).
            target = Path(tree) / os.environ.get("CARGO_TARGET_DIR", "target")
            shutil.copy2(target / "profiling" / "essiun-icount", out / f"{name}-{seed}")
    (out / "meta.json").write_text(json.dumps({"trees": list(trees), "seeds": seeds}))


def user_time(binary, cpu, workload, fw, amount):
    workload, _, own = workload.partition(":")
    amount = int(own) if own else amount
    cmd = ["taskset", "-c", str(cpu), binary, "run", "--workload", workload, "--fw-dir", fw]
    if amount:
        cmd += ["--amount", str(amount)]
    before = os.times()
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL)
    after = os.times()
    return after.children_user - before.children_user


def run(args):
    out = Path(args.out)
    meta = json.loads((out / "meta.json").read_text())
    trees, seeds = meta["trees"], meta["seeds"]
    ref = trees[0]
    report = {}
    for workload in args.workload:
        times = {(t, s): [] for t in trees for s in seeds}
        for _ in range(args.runs):
            for seed in seeds:
                for tree in trees:
                    times[(tree, seed)].append(
                        user_time(str(out / f"{tree}-{seed}"), args.cpu, workload, args.fw_dir, args.amount))
        print(f"== {workload}")
        report[workload] = {}
        for tree in trees:
            ratios = []
            cells = []
            for seed in seeds:
                ref_med = statistics.median(times[(ref, seed)])
                med = statistics.median(times[(tree, seed)])
                ratios.append(med / ref_med - 1)
                cells.append(f"s{seed} {med:.3f}s {100 * ratios[-1]:+.1f}%")
            mean = statistics.mean(ratios)
            report[workload][tree] = {"mean": mean, "per_seed": ratios}
            print(f"  {tree:>12}: mean {100 * mean:+.1f}% "
                  f"[{100 * min(ratios):+.1f}..{100 * max(ratios):+.1f}]  " + "; ".join(cells))
        sys.stdout.flush()
    if args.json:
        Path(args.json).write_text(json.dumps(report, indent=1))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build")
    b.add_argument("--tree", action="append", required=True)
    b.add_argument("--out", required=True)
    b.add_argument("--seeds", default="0,1,2,3,4")
    b.add_argument("--linker", default="mold", choices=["mold", "lld"])
    b.add_argument("--jobs", type=int, default=4)
    r = sub.add_parser("run")
    r.add_argument("--out", required=True)
    r.add_argument("--fw-dir", required=True)
    r.add_argument("--workload", action="append", required=True)
    r.add_argument("--runs", type=int, default=5)
    r.add_argument("--cpu", type=int, default=3)
    r.add_argument("--amount", type=int, default=0)
    r.add_argument("--json")
    args = p.parse_args()
    build(args) if args.cmd == "build" else run(args)


if __name__ == "__main__":
    main()
