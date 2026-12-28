"""Speelt telefoon B: voegt brood toe en vinkt hetzelfde eerste product af als telefoon A offline deed."""
import json, sys, urllib.request, uuid
B = sys.argv[1]
tok = None
def c(m, p, b=None):
    r = urllib.request.Request(B + "/api/v1" + p, method=m, data=None if b is None else json.dumps(b).encode(), headers={"content-type": "application/json", **({"authorization": "Bearer " + tok} if tok else {})})
    return json.load(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r))
tok = c("POST", "/login", {"username": "Leon", "password": "proefwachtwoord", "client": "android"})["token"]
if sys.argv[2] == "actie":
    t = c("GET", "/week")["trip"]
    ev = lambda op, e, p: c("POST", "/events", {"event_id": str(uuid.uuid4()), "device_id": "telefoon-b", "entity_id": e, "operation": op, "payload": p})
    ev("toevoegen", None, {"text": "1 brood"})
    ev("afvinken", t["items"][0]["id"], {})
else:
    t = c("GET", "/week")["trip"]
    first = [i for i in t["items"] if i["state"] == "gepakt"]
    bread = [i for i in t["items"] if "brood" in i["line"]["name"].lower()]
    assert len(first) == 1, f"verwacht 1 afgevinkt product, gevonden {len(first)}"
    assert len(bread) >= 1, "brood ontbreekt"
    print("goed: 1 keer afgevinkt, brood staat op de lijst")
