#!/usr/bin/env python3
"""Merge the published 13.0.0 description, the routes only the source shows, and the 12.4-only operations
into spec/openapi.json. Adds x-origin, x-source, x-policies, x-delimiter, x-used-by."""
import json, re, copy
J = lambda p: json.load(open(p))
dev, stable, routes, usage = J("source/jellyfin-openapi-13.0.0-dev.json"), J("source/jellyfin-openapi-12.4.json"), J("source/routes-both.json"), J("source/client-usage.json")["used"]
M = ("get", "post", "put", "delete", "patch", "head")
norm = lambda p: re.sub(r"\{\w+\}", "{}", p).lower().rstrip("/")
out = copy.deepcopy(dev); P = out["paths"]; S = out["components"]["schemas"]
for k, v in stable["components"]["schemas"].items(): S.setdefault(k, copy.deepcopy(v))
in13 = {(r["method"], norm(r["path"])) for r in J("source/routes.json")}; in124 = {(r["method"], norm(r["path"])) for r in J("source/routes-12.4.json")}
byn = {(r["method"], norm(r["path"])): r for r in routes}
stable_keys = {(m.upper(), norm(p)) for p, v in stable["paths"].items() for m in v if m in M}
BASIC = {"Guid": dict(type="string", format="uuid"), "int": dict(type="integer", format="int32"), "long": dict(type="integer", format="int64"),
         "bool": dict(type="boolean"), "string": dict(type="string"), "float": dict(type="number", format="float"), "double": dict(type="number", format="double"),
         "decimal": dict(type="number", format="double"), "DateTime": dict(type="string", format="date-time"), "Version": dict(type="string")}
odd = set()
def schema(t):
    t = t.strip().rstrip("?")
    if t.endswith("[]"): return dict(type="array", items=schema(t[:-2]))
    if g := re.match(r"(?:IReadOnlyList|IReadOnlyCollection|IEnumerable|List)<(.+)>$", t): return dict(type="array", items=schema(g[1]))
    if t.startswith("Dictionary<"): return dict(type="object", additionalProperties=dict(type="string"))
    if t in BASIC: return dict(BASIC[t])
    if t in S: return {"$ref": f"#/components/schemas/{t}"}
    odd.add(t); return dict(type="string", description=f"one of the {t} names")
KIND = dict(ProducesPlaylistFile="application/x-mpegURL", ProducesVideoFile="video/*", ProducesAudioFile="audio/*", ProducesImageFile="image/*")
def published(controller, action, method):
    r = next((r for r in routes if r["controller"] == controller and r["action"] == action and r["method"] == method and not r["hidden"]), None) \
        or next((r for r in routes if r["controller"] == controller and r["action"] == action and not r["hidden"]), None)
    return r and dev["paths"][next(p for p in dev["paths"] if norm(p) == norm(r["path"]) and r["method"].lower() in dev["paths"][p])][r["method"].lower()], r
for r in routes:
    key = (r["method"], norm(r["path"])); m = r["method"].lower()
    same = [p for p in P if norm(p) == key[1]]
    if key not in in13 and key in stable_keys: continue  # published in 12.4: copied below
    path = next((p for p in same if m in P[p]), (same + [r["path"]])[0]); op = P.get(path, {}).get(m); target = None
    if op is None:
        base, target = published(r["controller"], r["delegates_to"], r["method"]) if r["delegates_to"] else (None, None)
        op = dict(tags=[base["tags"][0] if base else {"DynamicHls": "Hls", "HlsSegment": "Hls"}.get(r["controller"], r["controller"])],
                  summary=(base["summary"].rstrip(".") + " (older address).") if base else re.sub(r"(?<!^)([A-Z])", lambda x: " " + x[1].lower(), r["action"]) + ".",
                  operationId=("Head" if m == "head" else "") + r["action"], parameters=[])
        for p in r["params"]:
            if p["where"] == "body":
                op["requestBody"] = dict(required=p["required"], content={"application/json": dict(schema=schema(p["type"]))}); continue
            q = {"name": p["name"], "in": p["where"] or "query", "schema": schema(p["type"])}
            if q["in"] == "path": q["required"] = True
            elif p["required"]: q["required"] = True
            if p["default"] and p["default"] not in ("null", "default"): q["schema"]["default"] = {"true": True, "false": False}.get(p["default"], p["default"].strip('"').split(".")[-1])
            op["parameters"].append(q)
        op["responses"] = copy.deepcopy(base["responses"]) if base else {str(c): dict(description={200: "Success", 204: "No content", 404: "Not found"}.get(c, "")) for c in r["codes"]}
        if not base and r["file_kind"]: op["responses"]["200"]["content"] = {KIND[r["file_kind"][0]]: {}}
        if r["access"]:
            op["security"] = [dict(CustomAuthentication=[a if a != "Default" else "DefaultAuthorization" for a in dict.fromkeys(r["access"])])]
            for c, d in (("401", "Unauthorized"), ("403", "Forbidden")): op["responses"].setdefault(c, dict(description=d))
        if r["obsolete"]: op["deprecated"] = True
        op["x-origin"] = "plugin" if r["plugin"] else "source-only" if key in in13 else "12.4-source-only"
        if target: op["x-same-as"] = f'{target["method"]} {target["path"]}'
        P.setdefault(path, {})[m] = op
    else: op["x-origin"] = "published"
    op["x-in-12.4"] = key in in124; op["x-in-13"] = key in in13
    op["x-source"] = f'{r["file"]}:{r["line"]}'
    if r["method"] == "GET" and r["action"] == "GetPluginImage": op.pop("security", None); op["x-note"] = "The published file asks for an administrator; the source allows anyone (checked live)."
    d = {p["name"].lower(): p["delimiter"] for p in r["params"] if p["delimiter"]}
    for q in op.get("parameters", []):
        if q["name"].lower() in d: q["x-delimiter"] = d[q["name"].lower()]
for p, v in stable["paths"].items():
    for m, op in v.items():
        if m in M and (m.upper(), norm(p)) not in in13:
            op = copy.deepcopy(op); op["x-origin"] = "12.4-only"; op["x-in-12.4"] = True; op["x-in-13"] = False; P.setdefault(p, {})[m] = op
def refs(o):
    if isinstance(o, dict):
        for k, v in o.items():
            if k == "$ref" and v.startswith("#/components/schemas/"): yield v.rsplit("/", 1)[1]
            else: yield from refs(v)
    elif isinstance(o, list):
        for v in o: yield from refs(v)
while missing := {n for n in refs(out) if n not in S}:
    for n in missing: S[n] = copy.deepcopy(stable["components"]["schemas"][n])
used = {(k.split()[0], norm(k.split()[1])): v for k, v in usage.items()}
NAMED = {"livetv", "network", "branding", "encoding", "metadata", "xbmcmetadata"}
for p, v in P.items():
    for m, op in v.items():
        if m not in M: continue
        u = set(used.get((m.upper(), norm(p)), {}))
        if norm(p) == "/system/configuration/{}" or (norm(p).startswith("/system/configuration/") and norm(p).rsplit("/", 1)[1] in NAMED): u.add("web")
        if op.get("tags") == ["Hls"] and ("master.m3u8" in p or "main.m3u8" in p or "/hls1/" in p): u.add("web")
        op["x-used-by"] = sorted(u)
out["info"].update(title="Jellyfin-compatible API", version="0.1.0-draft", description="Draft. Jellyfin 13.0.0-dev (commit 17c3d43) as published, plus routes found only in its source, plus operations only in 12.4 or its source.")
json.dump(out, open("spec/openapi.json", "w"), indent=1, ensure_ascii=False)
print("operations", sum(m in M for v in P.values() for m in v), "schemas", len(S), "| types without a schema:", sorted(odd))
