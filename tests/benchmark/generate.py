#!/usr/bin/env python3
"""Deterministic 1M-physical-LOC benchmark input (testing.md section 8, ADR-015).

    python3 tests/benchmark/generate.py --out /tmp/lcm-bench-1m [--seed 1]
        [--loc 1000000] [--tus 3000] [--headers 300]

Same arguments, same bytes. Standard library only; no system headers and no
external sources (the generated C declares its own types), so the input
analyses identically on every host. Nothing here is committed output: write
under /tmp.

Layout of OUT:
  include/h0000.h ...     shared headers: object/function-like and nested
                          macros, `#if CFG_*` blocks, inline functions
  src/dNN/t00000.c ...    translation units; log-normal sizes (many small
                          files, a few very large ones)
  sources.list            every .c and .h, root-relative, one per line
                          (source-only input: each path counted once)
  alpha/compile_commands.json, beta/compile_commands.json
                          the .c files compiled with -DCFG_A=1 / -DCFG_B=1;
                          the `#if` arms differ, so E differs between them
  manifest.json           the arguments and the exact counts
"""
import argparse
import json
import math
import os
import random

TYPES = """\
#ifndef LCM_BENCH_COMMON_H
#define LCM_BENCH_COMMON_H
typedef unsigned int u32;
typedef int i32;
typedef unsigned char u8;
int ext_a(int);
int ext_b(int, int);
int ext_c(const u8 *, u32);
extern int bench_err;
extern u32 bench_state;
#endif
"""


class Gen:
    def __init__(self, rng, macros):
        self.rng = rng
        self.macros = macros  # (name, arity) of function-like macros in scope
        self.counter = 0

    def expr(self, depth=0):
        r = self.rng
        k = r.randrange(10)
        v = r.choice(["a", "b", "c", "n"])
        if k < 3 or depth > 1:
            return "%s %s %d" % (v, r.choice(["<", ">", "==", "!="]), r.randrange(100))
        if k < 5:
            return "(%s) && (%s)" % (self.expr(depth + 1), self.expr(depth + 1))
        if k < 6:
            return "(%s) || (%s)" % (self.expr(depth + 1), self.expr(depth + 1))
        if k < 8 and self.macros:
            m, arity = r.choice(self.macros)
            args = ", ".join(r.choice(["a", "b", "c", str(r.randrange(50))]) for _ in range(arity))
            return "%s(%s) > %d" % (m, args, r.randrange(10))
        return "ext_a(%s) != 0" % v

    def simple(self, ind):
        r = self.rng
        k = r.randrange(7)
        pad = "    " * ind
        if k == 0:
            return [pad + "n += ext_b(a, %d);" % r.randrange(9)]
        if k == 1:
            return [pad + "c = (a > b) ? a - b : b - a;"]
        if k == 2:
            return [pad + "bench_state ^= (u32)(n + %d);" % r.randrange(1000)]
        if k == 3 and self.macros:
            m, arity = r.choice(self.macros)
            args = ", ".join(r.choice(["a", "b", "c"]) for _ in range(arity))
            return [pad + "n = %s(%s);" % (m, args)]
        if k == 4:
            return [pad + "CHK(n %% %d);" % (r.randrange(7) + 2)]
        return [pad + "n++;"]

    def block(self, ind, depth):
        r = self.rng
        pad = "    " * ind
        out = []
        for _ in range(r.randrange(1, 4)):
            k = r.randrange(12) if depth < 3 else 0
            if k < 3:
                out += self.simple(ind)
            elif k < 6:
                out.append(pad + "if (%s) {" % self.expr())
                out += self.block(ind + 1, depth + 1)
                if r.randrange(3) == 0:
                    out.append(pad + "} else {")
                    out += self.block(ind + 1, depth + 1)
                out.append(pad + "}")
            elif k == 6:
                out.append(pad + "for (c = 0; c < %d; c++) {" % (r.randrange(8) + 1))
                out += self.block(ind + 1, depth + 1)
                out.append(pad + "}")
            elif k == 7:
                out.append(pad + "while (%s) {" % self.expr())
                out += self.block(ind + 1, depth + 1)
                out.append(pad + "    n--;")
                out.append(pad + "}")
            elif k == 8:
                out.append(pad + "switch (a %% %d) {" % (r.randrange(4) + 2))
                for case in range(r.randrange(2, 5)):
                    out.append(pad + "case %d:" % case)
                    out += self.simple(ind + 1)
                    out.append(pad + "    break;")
                out.append(pad + "default:")
                out.append(pad + "    break;")
                out.append(pad + "}")
            elif k == 9:
                out.append("#if defined(CFG_A)")
                out.append(pad + "if (%s) {" % self.expr())
                out += self.block(ind + 1, depth + 1)
                out.append(pad + "}")
                out.append("#elif defined(CFG_B)")
                out.append(pad + "for (c = 0; c < %d; c++) {" % (r.randrange(5) + 1))
                out += self.simple(ind + 1)
                out.append(pad + "}")
                out.append("#else")
                out.append(pad + "n++;")
                out.append("#endif")
            elif k == 10:
                out.append(pad + "if (%s) {" % self.expr())
                out.append(pad + "    return %d;" % r.randrange(5))
                out.append(pad + "}")
            else:
                out += self.simple(ind)
        return out

    def function(self, name, static):
        r = self.rng
        head = "%sint %s(int a, int b)" % ("static " if static else "", name)
        out = [head, "{", "    int c = 0;", "    int n = a + b;"]
        out += self.block(1, 0)
        out.append("    return n + c;")
        out.append("}")
        return out


def make_headers(rng, count, per_header):
    """Shared headers; returns {path: lines} and the macro table."""
    macros = []  # every function-like macro defined so far (for nesting)
    visible = {}  # header file name -> macros usable once it is included
    headers = {}
    for h in range(count):
        guard = "LCM_BENCH_H%04d_H" % h
        lines = ["#ifndef " + guard, "#define " + guard, '#include "common.h"']
        local = []
        reach = []
        if h:
            inner = rng.randrange(h)
            lines.append('#include "h%04d.h"' % inner)  # nested includes
            reach = visible["h%04d.h" % inner]
        for m in range(max(2, per_header // 12)):
            name = "M%04d_%02d" % (h, m)
            kind = rng.randrange(4)
            if kind == 0:
                lines.append("#define %s_K %d" % (name, rng.randrange(1000)))
            elif kind == 1:
                lines.append("#define %s(x, y) ((x) > (y) ? (x) : (y))" % name)
                local.append((name, 2))
            elif kind == 2 and reach:
                inner, arity = rng.choice(reach)
                args = ", ".join(["(x)"] + ["(y)"] * (arity - 1))
                lines.append("#define %s(x, y) (%s(%s) + (y))" % (name, inner, args))
                local.append((name, 2))
            else:
                lines.append("#define %s(x) ((x) & 0xff)" % name)
                local.append((name, 1))
        lines.append("#if defined(CFG_A)")
        lines.append("#define H%04d_MODE 1" % h)
        lines.append("#elif defined(CFG_B)")
        lines.append("#define H%04d_MODE 2" % h)
        lines.append("#else")
        lines.append("#define H%04d_MODE 0" % h)
        lines.append("#endif")
        g = Gen(rng, reach + local)
        visible["h%04d.h" % h] = reach + local
        macros.extend(local)
        for i in range(max(1, per_header // 40)):
            lines += ["static inline " + l if j == 0 else l for j, l in
                      enumerate(g.function("hf%04d_%d" % (h, i), False))]
        lines.append("#endif")
        headers["include/h%04d.h" % h] = lines
    headers["include/common.h"] = TYPES.splitlines()
    headers["include/chk.h"] = [
        "#ifndef LCM_BENCH_CHK_H", "#define LCM_BENCH_CHK_H", '#include "common.h"',
        "#define CHK(x) do { if (x) { bench_err++; } } while (0)",
        "#endif"]
    return headers, visible


def sizes(rng, n, total, lo=30, hi=40000):
    """Log-normal sizes (many small files, a few huge ones) summing to total."""
    raw = [math.exp(rng.gauss(0.0, 1.6)) for _ in range(n)]
    scale = total / sum(raw)
    out = [min(hi, max(lo, int(x * scale))) for x in raw]
    for _ in range(50):
        diff = total - sum(out)
        if diff == 0:
            break
        free = [i for i in range(n) if lo < out[i] < hi]
        if not free:
            break
        step = diff // len(free) or (1 if diff > 0 else -1)
        for i in free:
            out[i] = min(hi, max(lo, out[i] + step))
            diff = total - sum(out)
            if diff == 0:
                break
    out[out.index(max(out))] += total - sum(out)  # exact
    return out


def make_tu(rng, index, budget, header_names, macros_by_header):
    inc = rng.sample(header_names, min(len(header_names), rng.randrange(2, 8)))
    lines = ['#include "common.h"', '#include "chk.h"']
    macros = []
    for h in inc:
        lines.append('#include "%s"' % h)
        macros += macros_by_header[h]
    lines.append("int bench_err;")
    lines.append("u32 bench_state;")
    g = Gen(rng, macros)
    count = 0
    while True:
        fn = g.function("f%05d_%d" % (index, count), count % 3 != 0)
        if len(lines) + len(fn) + 1 > budget:
            break
        lines.append("")
        lines += fn
        count += 1
    while len(lines) < budget:
        lines.append("/* filler */")
    return lines[:budget]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--loc", type=int, default=1_000_000)
    ap.add_argument("--tus", type=int, default=3000)
    ap.add_argument("--headers", type=int, default=300)
    a = ap.parse_args()
    out = os.path.abspath(a.out)
    rng = random.Random(a.seed)

    header_loc = a.loc // 10
    hdrs, macros_by_header = make_headers(rng, a.headers,
                                          max(40, header_loc // max(1, a.headers)))
    hdr_total = sum(len(v) for v in hdrs.values())
    names = sorted(n for n in hdrs if os.path.basename(n).startswith("h"))
    names = [os.path.basename(n) for n in names]

    tu_budget = max(a.tus * 30, a.loc - hdr_total)
    budgets = sizes(rng, a.tus, tu_budget)
    files = dict(hdrs)
    tus = []
    for i, b in enumerate(budgets):
        path = "src/d%02d/t%05d.c" % (i % 40, i)
        files[path] = make_tu(rng, i, b, names, macros_by_header)
        tus.append(path)

    total = 0
    for path in sorted(files):
        full = os.path.join(out, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w", newline="\n") as f:
            f.write("\n".join(files[path]) + "\n")
        total += len(files[path])
    with open(os.path.join(out, "sources.list"), "w", newline="\n") as f:
        f.write("".join(p + "\n" for p in sorted(files)))
    for profile, flag in (("alpha", "-DCFG_A=1"), ("beta", "-DCFG_B=1")):
        os.makedirs(os.path.join(out, profile), exist_ok=True)
        entries = [{"directory": out, "file": os.path.join(out, t),
                    "arguments": ["clang", "-c", "-I" + os.path.join(out, "include"),
                                  flag, os.path.join(out, t)]} for t in sorted(tus)]
        with open(os.path.join(out, profile, "compile_commands.json"), "w") as f:
            json.dump(entries, f, indent=1)
            f.write("\n")
    manifest = {"seed": a.seed, "loc_requested": a.loc, "files": len(files),
                "translation_units": len(tus), "headers": len(hdrs),
                "physical_loc": total, "profiles": ["alpha", "beta"],
                "largest_tu_loc": max(len(files[t]) for t in tus),
                "smallest_tu_loc": min(len(files[t]) for t in tus)}
    with open(os.path.join(out, "manifest.json"), "w") as f:
        json.dump(manifest, f, indent=1)
        f.write("\n")
    print(json.dumps(manifest))


if __name__ == "__main__":
    main()
