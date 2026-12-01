"""Summarize uninstrumented timing and the separately collected work and heap probes."""
from collections import defaultdict
from pathlib import Path
from statistics import median
import sys


def timing(path):
    groups = defaultdict(list)
    runtime = "native"
    for line in path.read_text().splitlines():
        if line.startswith("WASM bytes "):
            runtime = "wasm"
        if line.startswith("sample "):
            _, fixture, variant, _, *values = line.split()
            groups[runtime, fixture, variant].append(tuple(map(float, values)))
    print("Timing in microseconds, medians across alternating pairs")
    for (runtime, fixture, variant), samples in groups.items():
        build_wall, clip_wall, build_cpu, clip_cpu = map(median, zip(*samples))
        total_wall = [row[0] + row[1] for row in samples]
        total_cpu = [row[2] + row[3] for row in samples]
        print(
            f"{runtime:6s} {fixture:15s} {variant:8s} n={len(samples):2d} "
            f"wall(build/clip/total)={build_wall:.2f}/{clip_wall:.2f}/{median(total_wall):.2f} "
            f"cpu(build/clip/total)={build_cpu:.2f}/{clip_cpu:.2f}/{median(total_cpu):.2f} "
            f"cpu_total_range={min(total_cpu):.2f}..{max(total_cpu):.2f}"
        )
        if variant == "indexed":
            baseline = groups[runtime, fixture, "baseline"]
            assert len(baseline) == len(samples)
            wall_ratios = [(a[0] + a[1]) / (b[0] + b[1]) for a, b in zip(baseline, samples)]
            print(f"  paired_wall_ratio_baseline_over_indexed={median(wall_ratios):.3f}")
            base_cpu = median(a[2] + a[3] for a in baseline)
            # Node's thread CPU clock is quantized at roughly 1 ms on this host.
            if runtime == "native" or min(base_cpu, median(total_cpu)) >= 3000:
                ratios = [
                    (a[2] + a[3]) / (b[2] + b[3]) for a, b in zip(baseline, samples)
                    if a[2] + a[3] > 0 and b[2] + b[3] > 0
                ]
                print(f"  paired_cpu_ratio_baseline_over_indexed={median(ratios):.3f}")



def work(path):
    runtime = "native"
    pending = []
    for line in path.read_text().splitlines():
        if line.startswith("WASM bytes "):
            runtime = "wasm"
        if line.startswith(("predicate parity ", "fixture ", "parity ")):
            print(runtime, line)
        if line.startswith("fixture "):
            assert not pending
        if line.startswith(("counts ", "heap ")):
            pending.append(line)
        if line.startswith("parity "):
            baseline, base_heap, indexed, index_heap = pending
            keys = ["input_triangles", "without_outline", "hole_aabb_tests", "direct_triangles",
                    "intersections", "differences", "containment_calls", "ray_queries",
                    "near_queries", "cross_queries"]
            def value(line, key):
                return line.split(f" {key}: ")[1].split(",")[0]
            assert all(value(baseline, key) == value(indexed, key) for key in keys)
            for variant, counts, heap in [("baseline", baseline, base_heap), ("indexed", indexed, index_heap)]:
                print(variant, counts)
                print(variant, heap)
            pending.clear()
    assert not pending


if __name__ == "__main__":
    timing(Path(sys.argv[1]))
    print()
    work(Path(sys.argv[2]))
