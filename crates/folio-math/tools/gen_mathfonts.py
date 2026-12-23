#!/usr/bin/env python3
"""Generates crates/folio-math/data/mathfonts/<setup>.txt: the math font setups of
the math font packages (newtxmath, mathptmx, mathpazo, newpxmath, txfonts,
pxfonts, libertinust1math, kpfonts, acmart's libertine + newtxmath), SPEC §6.5.

Each setup is what pdflatex has after the package's .sty ran: the symbol fonts
(\\DeclareSymbolFont/\\SetSymbolFont, read from \\mv@normal and \\mv@bold), the
math alphabets (\\DeclareMathAlphabet/\\SetMathAlphabet/
\\DeclareSymbolFontAlphabet), the font of every family at every math size
(\\DeclareMathSizes and the .fd size functions, read as \\fontname\\textfont N
...), the \\skewchar and the \\fontdimen parameters of families 2 and 3 (which
TeX's Appendix G reads), the \\mathcode/\\delcode tables, and the meaning of
every math symbol command (\\DeclareMathSymbol remaps). A probe document per
setup is run through pdflatex and its log is parsed; folio reads the result
at run time (folio-math src/setup.rs) and never needs TeX for it.

Usage (needs pdflatex and the packages): python3 tools/gen_mathfonts.py [SETUP..]
"""
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "data", "mathfonts")

# name -> (documentclass line, preamble). The preamble loads the package the
# way papers do, after amsmath and amssymb (a document that does not load
# amssymb cannot use its symbols, and the package redefines what it
# provides); `acmart` is the class itself (aamas.cls has the same font
# block: libertine, zi4, newtxmath[libertine]).
AMS = r"\usepackage{amsmath,amssymb}"
SETUPS = {
    "newtx": (r"\documentclass{article}", AMS + r"\usepackage{newtxtext}\usepackage{newtxmath}"),
    "newtxmath": (r"\documentclass{article}", AMS + r"\usepackage{newtxmath}"),
    "acmart": (r"\documentclass[sigconf]{acmart}", ""),
    "newtx-libertine": (r"\documentclass{article}",
                        AMS + r"\usepackage[T1]{fontenc}\usepackage{libertine}"
                        r"\usepackage[libertine]{newtxmath}"),
    "mathptmx": (r"\documentclass{article}", AMS + r"\usepackage{mathptmx}"),
    "mathpazo": (r"\documentclass{article}", AMS + r"\usepackage{mathpazo}"),
    "newpx": (r"\documentclass{article}",
              AMS + r"\usepackage{newpxtext}\usepackage{newpxmath}"),
    "newpxmath": (r"\documentclass{article}", AMS + r"\usepackage{newpxmath}"),
    "txfonts": (r"\documentclass{article}", AMS + r"\usepackage{txfonts}"),
    "pxfonts": (r"\documentclass{article}", AMS + r"\usepackage{pxfonts}"),
    "libertinust1math": (r"\documentclass{article}",
                         AMS + r"\usepackage{libertine}\usepackage{libertinust1math}"),
    "kpfonts": (r"\documentclass{article}", AMS + r"\usepackage{kpfonts}"),
}

# Text sizes whose math sizes and fonts are recorded (the standard size
# commands of 10/11/12pt classes, acmart's 9pt and a few more).
SIZES = ["5", "6", "7", "8", "9", "10", "10.95", "11", "12", "14.4", "17.28",
         "20.74", "24.88"]

ALPHABETS = ["mathrm", "mathbf", "mathit", "mathsf", "mathtt", "mathcal",
             "mathbb", "mathfrak", "mathscr", "mathnormal", "mathbbm"]

# Composite commands folio's math builder knows (src/build.rs `composite` and
# friends): their meaning decides whether the package made them one glyph.
COMPOSITES = """agt alt int oint intop ointop iint iiint iiiint idotsint neq ne notin
cong mapsto longmapsto longrightarrow longleftarrow Longrightarrow Longleftarrow
longleftrightarrow Longleftrightarrow iff implies impliedby hookrightarrow
hookleftarrow bowtie models doteq hbar surd colon And ldots cdots vdots ddots
dots dotsc dotsb dotsm dotsi dotso mathellipsis bmod mathstrut lbrack rbrack
lvert rvert lVert rVert vcentcolon dag ddag S P sqrtsign widehat widetilde
overrightarrow overleftarrow relbar Relbar joinrel mapstochar lhook rhook
ldotp cdotp sum prod coprod bigvee bigwedge biguplus bigcap bigcup bigotimes
bigoplus bigodot bigsqcup not owns ni in leq geq le ge to gets iiiint
lbrace rbrace langle rangle vert Vert backslash lfloor rfloor lceil rceil
prime hat check tilde acute grave dot ddot breve bar vec mathring
""".split()

# \mathinner{\X}: one glyph as an inner atom (libertinust1math's \cdots)
INNER = re.compile(r'^(?:\\long )?macro:->\\mathinner\s*\{\\([A-Za-z@]+)\s*\}\s*$')
DECL = re.compile(r"\\[A-Za-z@]*Declare(?:Math(?:Symbol|Delimiter|Accent|Radical))"
                  r"\s*\{?\s*\\([A-Za-z]+)")
# math parameters a package may set (mathptmx: the muskips)
PARAMS = ["thinmuskip", "medmuskip", "thickmuskip", "scriptspace", "nulldelimiterspace",
          "delimiterfactor", "delimitershortfall"]

# the limits convention a wrapper gives an operator (amsmath: \slimits@ is
# \displaylimits, \ilimits@ \nolimits unless `intlimits`)
LIMITS = {"kp@slimits": "normal", "kp@ilimits": "nolimits", "slimits@": "normal", "displaylimits": "normal", "ilimits@": "nolimits",
          "nolimits": "nolimits", "limits": "limits", "nmlimits@": "normal"}
WRAPPERS = {"kp@slimits", "kp@ilimits", "DOTSB", "DOTSI", "DOTSX", "slimits@", "ilimits@", "nolimits",
            "limits", "displaylimits", "protect", "relax", "nmlimits@",
            # keep: libertinust1math: \checkmark is \ensuremath{\checkmarkmath}
            "ensuremath"}


def base_names():
    """Command names of the CM tables (src/symbols_gen.rs)."""
    path = os.path.join(HERE, "..", "src", "symbols_gen.rs")
    text = open(path, encoding="utf-8").read()
    return set(re.findall(r'^\s*\("([A-Za-z]+)", Def::', text, re.M))


def run_tex(dirpath, body_lines, cls, preamble):
    doc = "\n".join([
        cls,
        preamble,
        r"\makeatletter",
        r"\begin{document}",
        r"\makeatletter",
        *body_lines,
        r"\end{document}",
    ])
    tex = os.path.join(dirpath, "probe.tex")
    with open(tex, "w", encoding="latin-1") as f:
        f.write(doc + "\n")
    env = dict(os.environ, max_print_line="100000", error_line="254", half_error_line="238")
    subprocess.run(["timeout", "300", "pdflatex", "-interaction=batchmode", "probe.tex"],
                   cwd=dirpath, env=env, stdin=subprocess.DEVNULL,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
    raw = open(os.path.join(dirpath, "probe.log"), "rb").read()
    return raw.decode("latin-1")


def loaded_files(log):
    return re.findall(r"\(([^()\s]+\.(?:sty|cls|ltx))", log)


def probe_lines(names):
    L = []
    # symbol fonts and alphabets of both versions
    for v in ("normal", "bold"):
        L.append(r"{\def\getanddefine@fonts#1#2{\typeout{@SF " + v +
                 r" \expandafter\@gobble\string#1 \the#1 \expandafter\@gobble\string#2}}"
                 r"\def\install@mathalphabet#1#2{\def\select@group##1##2##3{\typeout{@AL " + v +
                 r" \expandafter\@gobble\string#1 \expandafter\@gobble\string##3}}#2}"
                 r"\csname mv@" + v + r"\endcsname}")
    for a in ALPHABETS:
        L.append(r"\typeout{@AM " + a + r" \expandafter\meaning\csname " + a +
                 r"\endcsname}")
        L.append(r"\typeout{@AI " + a + r" \expandafter\meaning\csname " + a +
                 r"\space\endcsname}")
    # math sizes and the fonts of all families
    for s in SIZES:
        L.append(r"{\fontsize{" + s + "}{" + s + r"}\selectfont\setbox0\hbox{$"
                 r"\xdef\@tmp{\tf@size\space\sf@size\space\ssf@size}$}\typeout{@SZ " + s +
                 r" \@tmp}}")
        for v, sw in (("n", ""), ("b", r"\boldmath")):
            fams = []
            for n in range(16):
                for which in ("textfont", "scriptfont", "scriptscriptfont"):
                    fams.append("\\fontname\\" + which + " " + str(n) + "|\\the\\skewchar\\" +
                                which + " " + str(n) + ";")
            dims = []
            for fam, cnt in ((2, 22), (3, 13)):
                for which in ("textfont", "scriptfont", "scriptscriptfont"):
                    dims.append("@" + str(fam) + which[0] + " \\fontname\\" + which + str(fam) + " " +
                                "".join(r"\space\the\fontdimen" + str(k) + "\\" + which + str(fam) + " "
                                        for k in range(1, cnt + 1)) + ";")
            L.append(r"{\fontsize{" + s + "}{" + s + r"}\selectfont" + sw +
                     r"\setbox0\hbox{$\xdef\@tmp{" + "".join(fams) + r"}\xdef\@tmpd{" +
                     "".join(dims) + r"}$}\typeout{@FF " + v + " " + s +
                     r" \@tmp}\typeout{@FD " + v + " " + s + r" \@tmpd}}")
    # math parameters (inside math: \everymath may set them)
    L.append(r"\setbox0\hbox{$\xdef\@tmp{" + "".join(
        p + "=\\the\\" + p + ";" for p in PARAMS) + r"}$}\typeout{@MP \@tmp}")
    # mathcodes and delcodes
    L.append(r"\count@=0 \loop\typeout{@MC \the\count@\space\the\mathcode\count@\space"
             r"\the\delcode\count@}\advance\count@ 1 \ifnum\count@<256 \repeat")
    for n in sorted(names):
        L.append(r"\typeout{@SY " + n + r" \expandafter\meaning\csname " + n + r"\endcsname}")
        L.append(r"\typeout{@SP " + n + r" \expandafter\meaning\csname " + n +
                 r"\space\endcsname}")
    return L


def alphabet_font_lines(shapes, sizes):
    L = []
    for sh in sorted(shapes):
        enc, fam, ser, shp = sh.split("/")
        for s in sorted(sizes, key=float):
            L.append(r"{\fontsize{" + s + "}{" + s + r"}\usefont{" + enc + "}{" + fam + "}{" + ser +
                     "}{" + shp + r"}\typeout{@AF " + sh + " " + s +
                     r" \fontname\font|\the\skewchar\font|\expandafter\string\the\font}}")
    return L


NUM = r'("[0-9A-F]+|\d+)'
PRIM = [
    ("c", re.compile(r'^\\mathchar\s*' + NUM + r'\s*$')),
    ("l", re.compile(r'^(?:\\protected )?(?:\\long )?macro:->\\delimiter\s*' + NUM + r'\s*(?:\\relax\s*)?$')),
    ("r", re.compile(r'^(?:\\long )?macro:->\\radical\s*' + NUM + r'\s*(?:\\relax\s*)?$')),
    ("a", re.compile(r'^(?:\\long )?macro:->\\mathaccent\s*' + NUM + r'\s*(?:\\relax\s*)?$')),
    # \def\widehat#1{\mathaccent"0362{#1}} (newtxmath)
    ("a", re.compile(r'^(?:\\long )?macro:#1->\\mathaccent\s*' + NUM + r'\s*\{#1\}\s*$')),
    ("l", re.compile(r'^\\delimiter\s*' + NUM + r'\s*$')),
]
# amsfonts' \checkmark, \maltese, \yen, \circledR: `\mathhexbox{F}CC`, an \hbox of
# `$\mathchar"FCC$` (an ordinary symbol in a formula)
HEXBOX = re.compile(r'^(?:\\protected )?macro:->\\mathhexbox\s*\{?([0-9A-F])\}?\s*([0-9A-F]{2})\s*$')
ACCV = re.compile(r'^(?:\\long )?macro:->\\mathaccentV\s*\{[A-Za-z]+\}([0-9A-F]{3})\s*$')
DELIMPRIM = re.compile(r'^\\delimiter\s*"([0-9A-F]+)\s*$')


def prim(meaning):
    """A primitive symbol definition: (kind, hex) or None."""
    m = meaning.strip()
    for kind, rx in PRIM:
        g = rx.match(m)
        if g:
            v = g.group(1)
            return kind, (v[1:] if v.startswith('"') else f"{int(v):X}")
    g = ACCV.match(m)
    if g:
        return "a", "7" + g.group(1)
    g = HEXBOX.match(m)
    if g:
        return "c", g.group(1) + g.group(2)
    g = DELIMPRIM.match(m)
    if g:
        return "l", g.group(1)
    return None


def body_tokens(meaning):
    m = re.match(r"^(?:\\protected )?(?:\\long )?macro:->(.*)$", meaning.strip())
    if not m:
        return None
    return re.findall(r"\\([A-Za-z@]+)|(\S)", m.group(1))


def generate(name):
    cls, preamble = SETUPS[name]
    names = base_names() | set(COMPOSITES)
    with tempfile.TemporaryDirectory() as d:
        log = run_tex(d, [r"\typeout{@FILES}"], cls, preamble)
        for path in loaded_files(log):
            try:
                text = open(path, encoding="latin-1").read()
            except OSError:
                continue
            names |= set(DECL.findall(text))
        names = {n for n in names if "@" not in n} | {"|", "@cdots", "r@@t", "@x@sqrt"} | set(ALPHABETS)
        meanings, inner = {}, {}
        for _ in range(4):
            log = run_tex(d, probe_lines(names), cls, preamble)
            if "@SY" not in log:
                raise SystemExit(f"{name}: probe failed (see {d}/probe.log)")
            meanings = dict(re.findall(r"^@SY (\S+) (.*)$", log, re.M))
            inner = dict(re.findall(r"^@SP (\S+) (.*)$", log, re.M))
            new = set()
            for n, mn in list(meanings.items()):
                if mn.startswith("macro:->\\protect"):
                    mn = inner.get(n, mn)
                toks = body_tokens(mn)
                if toks:
                    for cs, _ch in toks:
                        if cs and cs not in WRAPPERS and cs not in names:
                            new.add(cs)
            if not new:
                break
            names |= new
        sf = re.findall(r"^@SF (\w+) sym(\S+) (\d+) (\S+)$", log, re.M)
        al = re.findall(r"^@AL (\w+) (\S+)\s+(\S+)$", log, re.M)
        am = dict(re.findall(r"^@AM (\S+) (.*)$", log, re.M))
        ai = dict(re.findall(r"^@AI (\S+) (.*)$", log, re.M))
        sz = re.findall(r"^@SZ (\S+) (\S+) (\S+) (\S+)$", log, re.M)
        ff = re.findall(r"^@FF (\w) (\S+) (.*)$", log, re.M)
        fd = re.findall(r"^@FD (\w) (\S+) (.*)$", log, re.M)
        mcodes = re.findall(r"^@MC (\d+) (-?\d+) (-?\d+)$", log, re.M)
        # alphabet fonts: \usefont at every math size
        shapes = {s for (_v, _a, s) in al}
        msizes = {x for row in sz for x in row[1:]}
        alog = run_tex(d, alphabet_font_lines(shapes, msizes), cls, preamble)
        af = re.findall(r"^@AF (\S+) (\S+) (.*)\|(-?\d+)\|\\(\S+)$", alog, re.M)
        mp = re.findall(r"^@MP (.*)$", log, re.M)

    out = [f"# folio math font setup `{name}` (SPEC §6.5): generated by tools/gen_mathfonts.py",
           "# from pdflatex; do not edit by hand. `probe` is the document the data comes from.",
           f"probe {cls}{preamble}"]
    syms = {}
    for v, sname, num, shape in sf:
        syms.setdefault(sname, [num, None, None])[1 if v == "normal" else 2] = shape
    for sname, (num, n, b) in sorted(syms.items(), key=lambda x: int(x[1][0])):
        out.append(f"symfont {num} {sname} {n} {b or n}")
    alph = {}
    for v, a, shape in al:
        alph.setdefault(a, [None, None])[0 if v == "normal" else 1] = shape
    for a in ALPHABETS:
        if a in alph:
            n, b = alph[a]
            out.append(f"alphabet {a} shape {n or b} {b or n}")
            continue
        mn = am.get(a, "undefined")
        if mn.startswith("macro:->\\protect"):
            mn = ai.get(a, mn)
        toks = body_tokens(mn) or []
        if len(toks) == 1 and toks[0][0] in alph:
            n, b = alph[toks[0][0]]
            out.append(f"alphabet {a} shape {n or b} {b or n}")
            continue
        g = re.search(r"\\sym([A-Za-z-]+)", mn)
        if g:
            out.append(f"alphabet {a} sym {g.group(1)}")
    for row in sz:
        out.append("size " + " ".join(row))
    seen = set()
    for v, s, rest in ff:
        text_size = next(r for r in sz if r[0] == s)
        ents = rest.split(";")[:-1]
        for n in range(16):
            for k in range(3):
                font, skew = ents[3 * n + k].rsplit("|", 1)
                if font == "nullfont":
                    continue
                msize = text_size[1 + k]
                key = (v, n, msize)
                if key in seen:
                    continue
                seen.add(key)
                tfm, at = (font.split(" at ") + [""])[:2]
                out.append(f"font {v} {n} {msize} {tfm} {at.removesuffix('pt') or '-'} {skew}")
    dseen = set()
    for v, s, rest in fd:
        for ent in rest.split(";")[:-1]:
            tfm_at = ent.split(None, 1)[1]
            m = re.match(r"^(\S+)(?: at (\S+)pt)? (.*)$", tfm_at)
            if not m:
                raise SystemExit(f"bad dimen entry: {ent!r}")
            tfm, at, vals = m.group(1), m.group(2) or "-", m.group(3).split()
            key = (tfm, at)
            if key in dseen:
                continue
            dseen.add(key)
            out.append(f"dimen {tfm} {at} " + " ".join(x.removesuffix("pt") for x in vals))
    aseen = set()
    for shape, s, font, skew, ident in af:
        tfm, at = (font.split(" at ") + [""])[:2]
        if (shape, s) in aseen:
            continue
        aseen.add((shape, s))
        # the identifier NFSS gave the font (`OT1/ptm/b/n/10` for a substituted bx)
        out.append(f"afont {shape} {s} {tfm} {at.removesuffix('pt') or '-'} {skew} {ident}")
    for ent in (mp[0].split(";")[:-1] if mp else []):
        k, v = ent.split("=", 1)
        out.append(f"param {k} {v}")
    for c, m, dl in mcodes:
        c, m, dl = int(c), int(m), int(dl)
        initex_m = (0x7100 + c) if chr(c).isascii() and chr(c).isalpha() else (
            (0x7000 + c) if chr(c).isdigit() else c)
        initex_d = 0 if c == ord(".") else -1
        if m != initex_m:
            out.append(f"mathcode {c} {m:X}")
        if dl != initex_d:
            out.append(f"delcode {c} {dl:X}" if dl >= 0 else f"delcode {c} -1")
    for n in sorted(meanings):
        mn = meanings[n]
        direct = True
        seen_names = set()
        cur = n
        limits = ""
        while True:
            if mn.startswith("macro:->\\protect"):
                mn = inner.get(cur, mn)
            p = prim(mn)
            if p:
                out.append(f"sym {n} {'d' if direct else 'r'} {p[0]} {p[1]}{limits}")
                break
            gi = INNER.match(mn.strip())
            if gi and gi.group(1) in meanings and not limits:
                limits = " inner"
                cur = gi.group(1)
                mn = meanings[cur]
                direct = False
                continue
            toks = body_tokens(mn)
            if not toks:
                break
            for cs, _ch in toks:
                if cs in LIMITS and not limits:
                    limits = " " + LIMITS[cs]
            rest = [cs for cs, ch in toks if not (cs and cs in WRAPPERS) and not (not cs and ch in "{}")]
            if len(rest) != 1 or not rest[0] or rest[0] in seen_names:
                break
            seen_names.add(cur)
            cur = rest[0]
            if cur not in meanings:
                break
            mn = meanings[cur]
            direct = False
    # \joinrel's kern (newtxmath: -2.5mu)
    jr = meanings.get("joinrel", "")
    if jr.startswith("macro:->\\protect"):
        jr = inner.get("joinrel", jr)
    g = re.search(r"\\mkern\s*(-?[\d.]+)mu", jr)
    if g:
        out.append(f"joinrel {g.group(1)}")
    # PSNFSS's \hbar: a \rlap'ed \char22 of family 0 lowered .03em before h
    hb = inner.get("hbar", "")
    if "\\rlap" in hb and "\\char 22" in hb and "sym hbar" not in "\n".join(out):
        out.append("hbar psnfss")
    # plain's \hbar {\mathchar'26\mkern-9mu h}, mathpazo's with other kerns
    g = re.match(r"^(?:\\long )?macro:->\{(?:\\mkern\s*(-?[\d.]+)mu)?\\mathchar\s*'26\s*"
                 r"\\mkern\s*(-?[\d.]+)muh\s*\}", meanings.get("hbar", ""))
    if g:
        out.append(f"hbarkerns {g.group(1) or '0'} {g.group(2)}")
    # amsmath's \r@@t kerns and raise (txfonts: 6mu, .68, -9mu) and a kern
    # \sqrt puts before the radical (txfonts' \@x@sqrt: 3mu)
    g = re.search(r"\\mkern\s*(-?[\d.]+)mu\s*\\raise\s*([\d.]+)\\dimen@.*?"
                  r"\\mkern\s*(-?[\d.]+)mu", meanings.get("r@@t", ""))
    if g:
        out.append(f"root {g.group(1)} {g.group(2)} {g.group(3)}")
    g = re.search(r"\\mkern\s*(-?[\d.]+)mu\s*\\box", meanings.get("@x@sqrt", ""))
    if g:
        out.append(f"sqrtkern {g.group(1)}")
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, f"{name}.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(out) + "\n")
    print(f"{name}: {len(out)} lines")


def main():
    which = sys.argv[1:] or list(SETUPS)
    for name in which:
        generate(name)


if __name__ == "__main__":
    sys.exit(main())
