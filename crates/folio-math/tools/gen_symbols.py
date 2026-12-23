#!/usr/bin/env python3
"""Generates crates/folio-math/src/symbols_gen.rs from the LaTeX sources.

Reads the \\DeclareMathSymbol, \\DeclareMathDelimiter, \\DeclareMathAccent and
\\DeclareMathRadical declarations of fontmath.ltx (the LaTeX kernel's math
setup, which itself follows plain.tex), amsfonts.sty, amssymb.sty and
amsmath.sty, and writes them as sorted Rust tables (SPEC §6.5).

Usage: python3 tools/gen_symbols.py > src/symbols_gen.rs
"""
import re
import subprocess
import sys


def kpse(name):
    return subprocess.check_output(["kpsewhich", name], text=True).strip()


CLASSES = {
    "\\mathord": 0, "\\mathop": 1, "\\mathbin": 2, "\\mathrel": 3,
    "\\mathopen": 4, "\\mathclose": 5, "\\mathpunct": 6, "\\mathalpha": 7,
}
FAMS = {"operators": 0, "letters": 1, "symbols": 2, "largesymbols": 3,
        "AMSa": 4, "AMSb": 5}


def strip_comments(text):
    out = []
    for line in text.split("\n"):
        i = 0
        while True:
            j = line.find("%", i)
            if j < 0:
                break
            if j > 0 and line[j - 1] == "\\":
                i = j + 1
                continue
            line = line[:j]
            break
        out.append(line)
    return "\n".join(out)


def code(s):
    s = s.strip()
    if s.startswith('"'):
        return int(s[1:], 16)
    if s.startswith("`"):
        c = s[1:]
        if c.startswith("\\"):
            c = c[1:]
        return ord(c)
    if s.startswith("'"):
        return int(s[1:], 8)
    return int(s)


G = r"\{([^{}]*)\}"
WS = r"\s*"
SYM = re.compile(r"\\(?:ams@)?DeclareMathSymbol" + WS + G + WS + G + WS + G + WS + G)
DELIM = re.compile(r"\\(?:ams@)?DeclareMathDelimiter" + WS + r"(\{[^{}]*\}|\\@backslashchar)"
                   + WS + G + WS + G + WS + G + WS + G + WS + G)
ACCENT = re.compile(r"\\DeclareMathAccent" + WS + G + WS + G + WS + G + WS + G)
RADICAL = re.compile(r"\\DeclareMathRadical" + WS + G + WS + G + WS + G + WS + G + WS + G)
LET = re.compile(r"\\(?:global\\)?let\\([A-Za-z]+)\\([A-Za-z]+)")
# amsfonts' text-or-math symbols: `\edef\checkmark{\noexpand\mathhexbox{\hexnumber@\symAMSa}58}`
# is `\hbox{$\mathchar"0458$}`, an ordinary symbol in a formula.
HEXBOX = re.compile(r"\\edef\\([A-Za-z]+)\{\\noexpand\\mathhexbox\{\\hexnumber@\\sym(\w+)\}([0-9A-Fa-f]{2})\}")


def name_of(s):
    s = s.strip()
    if s.startswith("{"):
        s = s[1:-1].strip()
    if s == "\\@backslashchar":
        return ("char", "\\")
    if s.startswith("\\"):
        return ("cmd", s[1:])
    return ("char", s)


def parse(path, cmds, chars, skip=()):
    text = strip_comments(open(path, encoding="latin-1").read())
    text = text.replace("\\expandafter\\DeclareMathDelimiter\\@backslashchar",
                        "\\DeclareMathDelimiter{\\@backslashchar}")
    events = []
    for m in SYM.finditer(text):
        events.append((m.start(), "sym", m.groups()))
    for m in DELIM.finditer(text):
        events.append((m.start(), "delim", m.groups()))
    for m in ACCENT.finditer(text):
        events.append((m.start(), "accent", m.groups()))
    for m in RADICAL.finditer(text):
        events.append((m.start(), "radical", m.groups()))
    for m in LET.finditer(text):
        events.append((m.start(), "let", m.groups()))
    for m in HEXBOX.finditer(text):
        events.append((m.start(), "sym", ("\\" + m.group(1), "\\mathord", m.group(2), '"' + m.group(3))))
    events.sort()
    for _, kind, g in events:
        if kind == "let":
            new, old = g
            if old in cmds and new not in skip:
                cmds[new] = cmds[old]
            continue
        if any("#" in x for x in g):
            continue
        kind_name = name_of(g[0])
        if kind_name[1] in skip:
            continue
        if kind == "sym":
            cls, fam, ch = CLASSES[g[1].strip()], FAMS[g[2].strip()], code(g[3])
            d = f"Def::Sym(mc({cls}, {fam}, 0x{ch:02X}))"
        elif kind == "delim":
            cls = CLASSES[g[1].strip()]
            f1, c1, f2, c2 = FAMS[g[2].strip()], code(g[3]), FAMS[g[4].strip()], code(g[5])
            d = f"Def::Delim(dc({cls}, {f1}, 0x{c1:02X}, {f2}, 0x{c2:02X}))"
        elif kind == "accent":
            cls, fam, ch = CLASSES[g[1].strip()], FAMS[g[2].strip()], code(g[3])
            d = f"Def::Accent(mc({cls}, {fam}, 0x{ch:02X}))"
        else:
            f1, c1, f2, c2 = FAMS[g[1].strip()], code(g[2]), FAMS[g[3].strip()], code(g[4])
            d = f"Def::Radical(dc(0, {f1}, 0x{c1:02X}, {f2}, 0x{c2:02X}))"
        if kind_name[0] == "cmd":
            # a delimiter also defines the character's mathcode only for chars
            cmds[kind_name[1]] = d
        else:
            prev = chars.get(kind_name[1])
            if kind == "delim":
                chars[kind_name[1]] = ("delim", d, prev[1] if prev and prev[0] == "sym" else None)
            elif prev and prev[0] == "delim":
                # \DeclareMathSymbol after \DeclareMathDelimiter for the same
                # char changes only the mathcode (e.g. `<`, `/`)
                chars[kind_name[1]] = ("delim", prev[1], d)
            else:
                chars[kind_name[1]] = ("sym", d)


def rust_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def rust_char(c):
    if c in ("\\", "'"):
        return "'\\" + c + "'"
    return "'" + c + "'"


def main():
    base_cmds, base_chars = {}, {}
    parse(kpse("fontmath.ltx"), base_cmds, base_chars)
    # amsmath's delimiters (only declared when \vert is not a \delimiter; with
    # the CM fonts \lvert is \vert's code with class 4, \rvert with class 5)
    base_cmds["lvert"] = "Def::Delim(dc(4, 2, 0x6A, 3, 0x0C))"
    base_cmds["rvert"] = "Def::Delim(dc(5, 2, 0x6A, 3, 0x0C))"
    base_cmds["lVert"] = "Def::Delim(dc(4, 2, 0x6B, 3, 0x0D))"
    base_cmds["rVert"] = "Def::Delim(dc(5, 2, 0x6B, 3, 0x0D))"
    ams_text = open(kpse("amsmath.sty"), encoding="latin-1").read()
    for m in SYM.finditer(ams_text):
        k = name_of(m.group(1))
        base_cmds[k[1]] = (f"Def::Sym(mc({CLASSES[m.group(2).strip()]}, "
                           f"{FAMS[m.group(3).strip()]}, 0x{code(m.group(4)):02X}))")
    ams_cmds, ams_chars = {}, {}
    parse(kpse("amsfonts.sty"), ams_cmds, ams_chars)
    parse(kpse("amssymb.sty"), ams_cmds, ams_chars)

    out = []
    out.append("// @generated by tools/gen_symbols.py from fontmath.ltx, amsmath.sty,")
    out.append("// amsfonts.sty and amssymb.sty (TeX Live). Do not edit by hand.")
    out.append("")
    out.append("use crate::symbols::{dc, mc, Def};")
    out.append("")
    out.append("/// Kernel (`fontmath.ltx`) and amsmath math symbols, sorted by name.")
    out.append("pub(crate) const BASE: &[(&str, Def)] = &[")
    for k in sorted(base_cmds):
        out.append(f"    ({rust_str(k)}, {base_cmds[k]}),")
    out.append("];")
    out.append("")
    out.append("/// amsfonts/amssymb symbols (override [`BASE`] when amssymb is loaded), sorted.")
    out.append("pub(crate) const AMS: &[(&str, Def)] = &[")
    for k in sorted(ams_cmds):
        out.append(f"    ({rust_str(k)}, {ams_cmds[k]}),")
    out.append("];")
    out.append("")
    out.append("/// Mathcodes (and delcodes) of characters from `fontmath.ltx`, sorted.")
    out.append("/// `(char, mathcode, delcode)`.")
    out.append("pub(crate) const CHARS: &[(char, Def, Option<Def>)] = &[")
    for c in sorted(base_chars):
        v = base_chars[c]
        if v[0] == "sym":
            out.append(f"    ({rust_char(c)}, {v[1]}, None),")
        else:
            delim, sym = v[1], v[2]
            if sym is None:
                # the mathcode is the delimiter's class and small variant
                m = re.match(r"Def::Delim\(dc\((\d+), (\d+), (0x\w+),", delim)
                sym = f"Def::Sym(mc({m.group(1)}, {m.group(2)}, {m.group(3)}))"
            out.append(f"    ({rust_char(c)}, {sym}, Some({delim})),")
    out.append("];")
    print("\n".join(out))


if __name__ == "__main__":
    sys.exit(main())
