"""Maakt docs/EISENMATRIX.md uit het register, de status en de echte testnamen. Faalt bij een gat of dubbele regel."""
import collections, pathlib, re, subprocess, sys
R = pathlib.Path(__file__).resolve().parent.parent
reg = [l.split("|") for l in (R / "docs/register.txt").read_text().splitlines()]
st = {p[0]: p[1:] for p in (l.split("|") for l in (R / "docs/status.txt").read_text().splitlines() if l and l[0] != "#")}
want = [f"F{i:03}" for i in range(1, 122)]
assert [r[0] for r in reg] == want, "register moet precies F001 t/m F121 zijn"
assert list(st) == want, "status moet precies F001 t/m F121 zijn"
phone = "geslaagd" if "--telefoon-geslaagd" in sys.argv else "gebouwd"
where = {"planner": "domain/planner.rs", "agenda": "domain/schedule.rs", "recepten": "domain/catalog.rs", "producten": "api.rs", "prijzen": "domain/pricing.rs", "meldingen": "jobs.rs", "dieetregels": "domain/planner.rs", "voorkeuren": "domain/planner.rs", "budget": "domain/planner.rs", "kassabon": "domain/text.rs", "voorraad": "events.rs", "android": "", "winkelronde": "events.rs", "webbeheer": "../web/app.js", "accounts": "api.rs", "taken": "jobs.rs", "slimme hulp": "ai.rs", "server": "main.rs", "v3": "v3.rs", "back-up": "backup.rs"}
tests = collections.defaultdict(list)
for f in ("kern.rs", "server.rs"):
    s = (R / "server/tests" / f).read_text()
    for m in re.finditer(r"#\[(?:tokio::)?test[^\n]*\n(?:\s*///[^\n]*\n)*(?:async )?fn (\w+)", s):
        body = s[m.end():].split("\n}\n")[0]
        ids = re.findall(r"f(\d{3})", m[1]) + re.findall(r"\bF(\d{3})\b", body)
        for i in dict.fromkeys(ids):
            tests["F" + i].append(m[1])
s = (R / "android/app/src/test/java/nl/leon/food/CoreTest.kt").read_text()
for m in re.finditer(r"fun (f(\d{3})_\w+)", s):
    tests["F" + m[2]].append("CoreTest." + m[1])
def commit(d):
    p = [R / "android/app/src/main"] if d == "android" else [R / "server/src" / where[d]]
    return subprocess.run(["git", "log", "-1", "--format=%h", "--", *map(str, p)], cwd=R, capture_output=True, text=True).stdout.strip()
kind = {"S": "standaard", "P": "plus", "V": "V3"}
out, n = [], collections.Counter()
for i, k, title, crit in reg:
    d, status, note = st[i]
    status = phone if status == "@T" else status
    assert status in ("open", "gebouwd", "geslaagd", "mislukt", "extern geblokkeerd"), i
    if status == "geslaagd" and d != "android" and i != "F095":
        assert tests[i], f"{i} heet geslaagd zonder test"
    n[status] += 1
    src = "android/app/src/main" if d == "android" else ("server/web/app.js" if d == "webbeheer" else "server/src/" + where[d])
    ts = "<br>".join(f"`{t}`" for t in dict.fromkeys(tests[i])) or ("telefoonproef" if d == "android" else "browserproef" if d == "webbeheer" else "geen")
    out.append(f"| {i} | {kind[k]} | {title} | {crit} | {d} | `{src}` | {ts} | {note or 'automatische test'} | {commit(d)} | {status} |")
head = f"""# Eisenmatrix F001–F121

Gemaakt met `scripts/eisenmatrix.py`. **{n['geslaagd']} geslaagd, {n['gebouwd']} gebouwd, {n['extern geblokkeerd']} extern geblokkeerd, {n['mislukt']} mislukt, {n['open']} open.**

- **geslaagd**: het gedrag is aangetoond met een automatische test of emulatorproef. Prijzen in tests zijn verzonnen.
- **gebouwd**: de functie werkt in delen, maar het beslissende bewijs ontbreekt nog; de kolom Bewijs zegt wat.
- **extern geblokkeerd**: er is iets nodig buiten dit project. Een nageboötste koppeling telt nooit als echte koppeling.

Geen enkele functie is al beproefd op een echte telefoon, een echte TrueNAS of met twee volledige weken echte prijzen.

| Nr. | Soort | Functie | Test volgens het bouwplan | Ontwerp | Implementatie | Test | Bewijs | Commit | Status |
|---|---|---|---|---|---|---|---|---|---|
""".replace("nageboötste", "nagebootste")
(R / "docs/EISENMATRIX.md").write_text(head + "\n".join(out) + "\n")
print(dict(n))
