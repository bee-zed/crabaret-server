#!/usr/bin/env python3
"""Find design problems in spec/openapi.json. Prints each finding with the operations it covers."""
import json, collections
d = json.load(open("spec/openapi.json")); M = ("get", "post", "put", "delete", "patch", "head"); S = d["components"]["schemas"]
O = [(m.upper(), p, o) for p, v in d["paths"].items() for m, o in v.items() if m in M]
def ok(o): return next(((c, r) for c, r in o["responses"].items() if c[0] == "2"), (None, {}))
def rs(o): return next((x["schema"] for x in ok(o)[1].get("content", {}).values() if x.get("schema")), None)
def ref(s): return (s or {}).get("$ref", "").rsplit("/", 1)[-1]
def is_list(o):
    s = rs(o) or {}; return s.get("type") == "array" or "Items" in S.get(ref(s), {}).get("properties", {}) and "TotalRecordCount" in S.get(ref(s), {}).get("properties", {})
names = lambda o: {q["name"].lower() for q in o.get("parameters", [])}
F = {}
F["origin"] = collections.Counter(o["x-origin"] for *_, o in O); F["used by"] = dict(web=sum("web" in o["x-used-by"] for *_, o in O), android=sum("android" in o["x-used-by"] for *_, o in O), neither=sum(not o["x-used-by"] for *_, o in O))
F["not in 12.4's published file"] = [f"{m} {p}" for m, p, o in O if not o["x-in-12.4"] and o["x-origin"] == "published"]
F["open to anyone"] = [f"{m} {p}" for m, p, o in O if not o.get("security")]
L = [(p, o) for m, p, o in O if m == "GET" and is_list(o)]
F["lists"] = len(L); F["lists with no limit"] = [p for p, o in L if "limit" not in names(o)]
F["200 with no described body"] = [f"{m} {p}" for m, p, o in O if m != "HEAD" and "200" in o["responses"] and not o["responses"]["200"].get("content")]
F["JSON body with no schema"] = [f"{m} {p}" for m, p, o in O if m != "HEAD" and any("json" in c and not x.get("schema") for r in o["responses"].values() for c, x in r.get("content", {}).items())]
F["takes input, no 400 described"] = sum("400" not in o["responses"] and bool(o.get("parameters") or o.get("requestBody")) for *_, o in O)
F["id in path, no 404 described"] = sum("{" in p and "404" not in o["responses"] for _, p, o in O)
F["over 40 parameters"] = [f"{m} {p} ({len(o['parameters'])})" for m, p, o in O if len(o.get("parameters", [])) > 40 and m != "HEAD"]
F["request body with no schema"] = [f"{m} {p}" for m, p, o in O if "requestBody" in o and not any(c.get("schema") for c in o["requestBody"].get("content", {}).values())]
F["deprecated"] = [f"{m} {p}" for m, p, o in O if o.get("deprecated")]
F["changes made by POST that replace a record"] = sum(m == "POST" and (o.get("operationId", "").startswith("Update")) for m, p, o in O)
F["duplicate operation names"] = [k for k, v in collections.Counter(o.get("operationId") for *_, o in O).items() if v > 1]
F["secret in the query"] = [f"{m} {p} {sorted(names(o) & {'password','pw','token','secret','apikey','pin'})}" for m, p, o in O if names(o) & {"password", "pw", "token", "secret", "apikey", "pin"}]
print(json.dumps(F, indent=1))
