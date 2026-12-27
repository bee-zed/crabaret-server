#!/usr/bin/env python3
"""Read every HTTP route from the Jellyfin server source (facts only: method, path, access, parameters).

usage: extract_routes.py <jellyfin source dir> > source/routes.json
"""
import json, re, sys, pathlib

ROOT = pathlib.Path(sys.argv[1])
FILES = sorted((ROOT / "Jellyfin.Api/Controllers").glob("*.cs")) + [
    ROOT / "MediaBrowser.Providers/Plugins/Tmdb/Api/TmdbController.cs"]
CONST = dict(re.findall(r'const string (\w+) = "([^"]+)"', (ROOT / "MediaBrowser.Common/Api/Policies.cs").read_text()))


def split_top(s, sep=","):
    out, depth, cur, quoted = [], 0, "", False
    for c in s:
        if c == '"': quoted = not quoted
        if not quoted:
            if c in "([{<": depth += 1
            if c in ")]}>": depth -= 1
        if c == sep and depth == 0 and not quoted: out.append(cur); cur = ""
        else: cur += c
    return out + ([cur] if cur.strip() else [])


def balanced(text, start, o="(", c=")"):
    depth = 0
    for i in range(start, len(text)):
        if text[i] == o: depth += 1
        elif text[i] == c:
            depth -= 1
            if depth == 0: return i
    raise ValueError("unbalanced")


def attrs(block):
    """attributes in a run of [A, B(..)] lines -> [(name, args)]"""
    out, i = [], 0
    while (i := block.find("[", i)) >= 0:
        j = balanced(block, i, "[", "]")
        for a in split_top(block[i + 1:j]):
            m = re.match(r"\s*([\w.]+)\s*(?:\((.*)\))?\s*$", a, re.S)
            if m: out.append((m[1], m[2] or ""))
        i = j + 1
    return out


def access(cls, meth):
    pol = lambda aa: [CONST[m[1]] if (m := re.search(r"Policies\.(\w+)", v)) else (re.search(r'Roles\s*=\s*(.+)', v) or [0, "Default"])[1]
                      for n, v in aa if n == "Authorize"]
    if any(n == "AllowAnonymous" for n, _ in meth) or (any(n == "AllowAnonymous" for n, _ in cls)): return None
    return (pol(cls) + pol(meth)) or None


def params(sig):
    out = []
    for p in split_top(sig):
        p = p.strip()
        block = ""
        while p.startswith("["):
            j = balanced(p, 0, "[", "]"); block += p[:j + 1]; p = p[j + 1:].strip()
        aa = attrs(block)
        m = re.match(r"([\w.<>?,\[\] ]+?)\s+@?(\w+)(?:\s*=\s*(.+))?$", p, re.S)
        if not m: continue
        names = [n for n, _ in aa]
        where = next((w for a, w in (("FromRoute", "path"), ("FromQuery", "query"), ("FromBody", "body"), ("FromHeader", "header")) if a in names), None)
        if m[1] == "CancellationToken" or "FromServices" in names: continue
        binder = " ".join(v for n, v in aa if n == "ModelBinder")
        alias = next((x[1] for n, v in aa if n.startswith("From") and (x := re.search(r'Name\s*=\s*"(\w+)"', v))), m[2])
        out.append(dict(name=alias, type=m[1], where=where, default=m[3], required="Required" in names,
                        obsolete="ParameterObsolete" in names, delimiter="," if "Comma" in binder else "|" if "Pipe" in binder else None))
    return out


routes = []
for f in FILES:
    raw = f.read_text(encoding="utf-8-sig")
    text = re.sub(r"^\s*//.*$", "", raw, flags=re.M)
    cm = re.search(r"((?:^\s*\[.*\]\s*\n)*)^\s*public (?:sealed )?class (\w+)Controller\b", text, re.M)
    cls, name = attrs(cm[1]), cm[2]
    prefix = next((v.strip('"') for n, v in cls if n == "Route"), "[controller]")
    for m in re.finditer(r"((?:^[ \t]*\[[^\n]*\n(?:^[ \t]+[^\[\s/p}][^\n]*\n)*)+)^\s*public ([^(=;]+?) (\w+)\(", text[cm.end():], re.M):
        aa = attrs(m[1])
        http = [(n[4:].upper(), v) for n, v in aa if re.fullmatch(r"Http(Get|Post|Put|Delete|Head|Patch)", n)]
        if not http: continue
        s = cm.end() + m.end() - 1
        e = balanced(text, s)
        after = text[e + 1:e + 400]
        deleg = re.match(r"\s*=>\s*(?:await\s+)?(\w+)\(", after)
        for method, v in http:
            t = re.match(r'\s*"([^"]*)"', v)
            t = t[1] if t else ""
            path = t if t[:1] in "/~" and t else "/".join(x for x in (prefix, t) if x)
            path = "/" + path.lstrip("~/").replace("[controller]", name)
            path = re.sub(r"\{(\w+)(?::[^}]*|\?)?\}", r"{\1}", path)
            routes.append(dict(
                method=method, path=path, controller=name, action=m[3], returns=re.sub(r"\s+", " ", m[2]),
                line=raw[:raw.find(f" {m[3]}(")].count("\n") + 1, file=str(f.relative_to(ROOT)),
                access=access(cls, aa),
                hidden=any(n == "ApiExplorerSettings" for n, _ in cls + aa), obsolete=any(n == "Obsolete" for n, _ in cls + aa),
                delegates_to=deleg[1] if deleg else None,
                codes=sorted({int(x) for n, v2 in aa if n == "ProducesResponseType" for x in re.findall(r"Status(\d{3})", v2)}),
                file_kind=[n for n, _ in aa if n.startswith("Produces") and n.endswith("File")],
                plugin="Plugins/" in str(f), params=params(text[s + 1:e])))
json.dump(routes, sys.stdout, indent=1)
