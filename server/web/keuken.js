// Alleen-lezen keukenscherm. De toegangscode staat achter # en gaat dus nooit mee in serverlogboeken.
const box = document.getElementById("k");
if (location.hash.length > 10) { localStorage.lfmKeuken = location.hash.slice(1); history.replaceState(null, "", "/keuken"); }
const el = (t, c, ...x) => { const e = document.createElement(t); if (c) e.className = c; e.append(...x); return e; };
const day = d => new Date(d + "T12:00").toLocaleDateString("nl-NL", { weekday: "long", day: "numeric", month: "long" });
let shown = null;
async function load() {
  try {
    const t = localStorage.lfmKeuken;
    const r = await fetch("/api/v1/kitchen", { headers: t ? { Authorization: "Bearer " + t } : {} });
    if (!r.ok) throw new Error((await r.json()).message);
    shown = await r.json();
    draw(shown, "");
  } catch (e) {
    draw(shown, shown ? "Geen verbinding. Dit overzicht is van " + new Date(shown.observed_at).toLocaleTimeString("nl-NL", { hour: "2-digit", minute: "2-digit" }) + "." : e.message);
  }
}
function draw(v, warn) {
  box.replaceChildren();
  if (warn) box.append(el("p", "warn", warn));
  if (!v) return;
  box.append(el("p", "muted", day(v.date)));
  if (v.today) {
    box.append(el("h1", "", v.today.name), el("p", "big", v.today.start ? "Begin om " + v.today.start + " · " + v.today.minutes + " min" : v.today.minutes + " min"));
    const r = v.today.recipe;
    if (r) box.append(el("div", "cols", el("section", "card", el("h2", "", "Nodig"), el("ul", "", ...r.ingredients.map(i => el("li", "", i.text + " " + i.name.toLowerCase())))), el("section", "card", el("h2", "", "Stappen"), el("ol", "", ...r.steps.map(s => el("li", "", s.text))))));
  } else box.append(el("h1", "", "Vandaag wordt er niet gekookt"));
  box.append(el("section", "card", el("h2", "", "Deze week"), el("ul", "plain", ...v.week.map(d => el("li", d.date === v.date ? "now" : "", day(d.date) + ": " + d.name)))));
  if (v.use_first.length) box.append(el("section", "card", el("h2", "", "Eerst opmaken"), el("ul", "", ...v.use_first.map(u => el("li", "", u.name + " (tot " + day(u.expires) + ")")))));
}
load();
setInterval(load, 60000);
