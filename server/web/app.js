// Webbeheer van Leon Food Manager. Alle tekst gaat via textContent; er komt nooit HTML van gebruikers in de pagina.
const $ = s => document.querySelector(s);
const main = $("#main"), dlg = $("#dlg");
function h(tag, a, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(a || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (["value", "checked", "disabled", "selected"].includes(k)) e[k] = v;
    else e.setAttribute(k, v === true ? "" : v);
  }
  e.append(...kids.flat(9).filter(x => x != null && x !== false));
  return e;
}
const eur = c => c == null ? "onbekend" : (c / 100).toLocaleString("nl-NL", { style: "currency", currency: "EUR" });
const cents = s => { s = String(s).trim().replace("€", "").replace(",", ".").trim(); if (!s) return null; if (!/^\d+(\.\d{1,2})?$/.test(s)) throw new Error("Vul een bedrag in zoals 12,50."); return Math.round(+s * 100); };
const money = c => c == null ? "" : (c / 100).toFixed(2).replace(".", ",");
const nl = (d, o = { weekday: "long", day: "numeric", month: "long" }) => new Date(d + "T12:00").toLocaleDateString("nl-NL", o);
const when = t => t ? new Date(t).toLocaleString("nl-NL", { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" }) : "nog nooit";
const qty = (q, u) => { let n = q / 1000; if (u === "g" && n >= 1000) { n /= 1000; u = "kg"; } if (u === "ml" && n >= 1000) { n /= 1000; u = "l"; } return n.toLocaleString("nl-NL", { maximumFractionDigits: 2 }) + (["piece", "stuk", "st"].includes(u) ? "x" : " " + u); };
const UNITS = { g: "gram", ml: "milliliter", piece: "stuks" };
const uid = () => crypto.randomUUID ? crypto.randomUUID() : "10000000-1000-4000-8000-100000000000".replace(/[018]/g, c => (+c ^ crypto.getRandomValues(new Uint8Array(1))[0] & 15 >> +c / 4).toString(16));
const DAYS = ["maandag", "dinsdag", "woensdag", "donderdag", "vrijdag", "zaterdag", "zondag"];
const ALLERGENS = [["gluten", "gluten"], ["schaal", "schaaldieren"], ["ei", "ei"], ["vis", "vis"], ["pinda", "pinda"], ["soja", "soja"], ["melk", "melk"], ["noten", "noten"], ["selderij", "selderij"], ["mosterd", "mosterd"], ["sesam", "sesam"], ["sulfiet", "sulfiet"], ["lupine", "lupine"], ["week", "weekdieren"]];
const allergenName = a => (ALLERGENS.find(x => x[0] === a) || [a, a])[1];
const DIETS = ["vegetarisch", "veganistisch", "pescotarisch", "halal"];
const MODES = { always: "Elke week", low_stock: "Als het bijna op is", offer_only: "Alleen bij een aanbieding", occasional: "Af en toe" };
const PER = { piece: "per verpakking", kg: "per kilo", liter: "per liter" };
let me = null, timer;

function toast(t) { const e = $("#toast"); e.textContent = t; e.classList.add("on"); clearTimeout(timer); timer = setTimeout(() => e.classList.remove("on"), 5000); }
async function api(m, p, b, raw) {
  let r;
  try {
    r = await fetch("/api/v1" + p, { method: m, headers: { "X-LFM": "1", ...(b !== undefined && !raw ? { "Content-Type": "application/json" } : {}) }, body: b === undefined ? undefined : raw ? b : JSON.stringify(b) });
  } catch { throw new Error("Geen verbinding met de server."); }
  const v = await r.json().catch(() => ({}));
  if (!r.ok) {
    if (r.status === 401 && me) { me = null; route(); }
    const e = v.error || v;
    const x = new Error((e.message || "Er ging iets mis.") + (e.details?.fouten ? " " + e.details.fouten.slice(0, 5).join(" ") : ""));
    x.status = r.status; throw x;
  }
  return v;
}
const get = p => api("GET", p), post = (p, b = {}) => api("POST", p, b), put = (p, b) => api("PUT", p, b), del = p => api("DELETE", p);
const event = (operation, entity_id, payload = {}) => post("/events", { event_id: uid(), device_id: "web", entity_id, operation, payload });
/** Knop met bezig-stand en nette fout. */
const btn = (t, f, c = "") => h("button", { type: "button", class: c, onclick: async ev => { const b = ev.currentTarget; b.disabled = true; try { await f(); } catch (e) { toast(e.message); } finally { b.disabled = false; } } }, t);
const card = (t, ...k) => h("section", { class: "card" }, t && h("h2", {}, t), ...k);
const tag = (t, w) => h("span", { class: "tag" + (w ? " w" : "") }, t);
let ids = 0;
function field(label, inp, hint) { const id = "f" + ++ids; inp.id = id; const x = hint && h("p", { class: "muted small", id: id + "h" }, hint); if (x) inp.setAttribute("aria-describedby", id + "h"); return h("div", { class: "grow" }, h("label", { for: id }, label), inp, x); }
const inp = (value = "", a = {}) => h("input", { value: value ?? "", ...a });
const sel = (opts, value) => h("select", {}, Object.entries(opts).map(([k, v]) => h("option", { value: k, selected: k === String(value ?? "") }, v)));
const chk = (label, checked) => { const i = h("input", { type: "checkbox", checked: !!checked }); const l = h("label", { class: "c" }, i, label); l.i = i; return l; };
const checks = (legend, list, on) => { const c = list.map(([k, t]) => [k, chk(t, on.includes(k))]); const f = h("fieldset", {}, h("legend", {}, legend), h("div", { class: "cols" }, c.map(x => x[1]))); f.get = () => c.filter(x => x[1].i.checked).map(x => x[0]); return f; };
function open(title, ...k) { dlg.replaceChildren(h("div", { class: "row" }, h("h2", { class: "grow" }, title), btn("Sluiten", () => dlg.close(), "s")), ...k.flat(9).filter(x => x != null && x !== false)); if (!dlg.open) dlg.showModal(); }
const sure = (t, yes, f) => open("Weet je het zeker?", h("p", {}, t), h("div", { class: "row" }, btn(yes, async () => { await f(); dlg.close(); }, "d")));
const form = (f, ...k) => h("form", { onsubmit: async e => { e.preventDefault(); const b = e.target.querySelector("button[type=submit]"); b.disabled = true; try { await f(); } catch (x) { let m = e.target.querySelector(".err"); if (!m) { m = h("p", { class: "err", role: "alert" }); b.before(m); } m.textContent = x.message; } finally { b.disabled = false; } } }, ...k);
const save = (t = "Opslaan") => h("p", {}, h("button", { class: "p", type: "submit" }, t));

// ---------- Aanmelden ----------
async function auth() {
  $("#top").replaceChildren();
  const s = await get("/setup");
  const code = new URLSearchParams(location.search).get("uitnodiging");
  const u = inp("", { autocomplete: "username", required: true }), p = inp("", { type: "password", autocomplete: s.needed || code ? "new-password" : "current-password", required: true }), c = inp(code || "", { autocomplete: "off", required: true });
  const done = async () => { history.replaceState(null, "", "/#vandaag"); await route(); };
  if (s.needed) return show(h("div", { class: "auth card" }, h("h1", {}, "Eerste installatie"), h("p", {}, "De installatiecode staat in het logboek van de app in TrueNAS en in config/installatiecode.txt."),
    form(async () => { await post("/setup", { code: c.value, username: u.value, password: p.value }); await done(); }, field("Installatiecode", c), field("Gebruikersnaam", u), field("Wachtwoord", p, "Minstens 10 tekens."), save("Beheerder aanmaken"))));
  if (code) return show(h("div", { class: "auth card" }, h("h1", {}, "Welkom"), h("p", {}, "Maak je eigen account. Je hoeft verder niets te doen; meldingen staan uit."),
    form(async () => { await post("/invite/accept", { code: c.value, username: u.value, password: p.value }); await done(); }, field("Uitnodigingscode", c), field("Gebruikersnaam", u), field("Wachtwoord", p, "Minstens 10 tekens."), save("Account maken"))));
  show(h("div", { class: "auth card" }, h("h1", {}, "Leon Food Manager"), form(async () => { await post("/login", { username: u.value, password: p.value }); await done(); }, field("Gebruikersnaam", u), field("Wachtwoord", p), save("Aanmelden")), h("p", {}, h("a", { href: "/?uitnodiging=%20" }, "Ik heb een uitnodigingscode"))));
}

// ---------- Navigatie ----------
const PAGES = { vandaag: ["Vandaag", today], week: ["Week", week], lijst: ["Boodschappen", list], voorraad: ["Voorraad", stock], recepten: ["Recepten", recipes], vast: ["Vaste producten", favs], prijzen: ["Prijzen", prices], uitgaven: ["Uitgaven", stats], instellingen: ["Instellingen", settings], beheer: ["Beheer", manage] };
const show = (...k) => main.replaceChildren(...k.flat(9).filter(Boolean));
async function route() {
  if (!me) { try { me = await get("/me"); } catch { return auth().catch(e => show(h("p", { class: "warn" }, e.message))); } }
  const k = PAGES[location.hash.slice(1)] ? location.hash.slice(1) : "vandaag";
  $("#top").replaceChildren(h("nav", { "aria-label": "Hoofdmenu" }, Object.entries(PAGES).filter(([p]) => p !== "beheer" || me.role === "beheerder").map(([p, v]) => h("a", { href: "#" + p, "aria-current": p === k ? "page" : null }, v[0]))));
  $("nav [aria-current]").scrollIntoView({ block: "nearest", inline: "center" });
  document.title = PAGES[k][0] + " · Leon Food Manager";
  const at = location.hash;
  // Verplichte bronvermelding op elk scherm waar deze gegevens kunnen staan.
  $("#credit").replaceChildren(...(me.credit ? [h("a", { href: me.credit.url, rel: "noopener", target: "_blank" }, me.credit.text)] : []));
  // Een trage oude pagina mag de nieuwe niet overschrijven.
  try { await PAGES[k][1](); if (location.hash !== at) return route(); } catch (e) { show(h("h1", {}, PAGES[k][0]), h("p", { class: "warn" }, e.message), btn("Opnieuw proberen", route)); }
}
addEventListener("hashchange", () => { route(); main.focus(); });
const chosen = w => w.plan?.advice.plans.find(p => p.store_id === w.plan.store_id);
async function replan() {
  const { job_id } = await post("/plans");
  toast("De week wordt berekend…");
  for (let i = 0; i < 120; i++) {
    await new Promise(r => setTimeout(r, 500));
    const j = await get("/jobs/" + job_id);
    if (j.status === "mislukt") throw new Error(j.error);
    if (j.status === "klaar") { toast(j.result.status === "voorstel" ? "Er staat een nieuw voorstel klaar." : "De week is berekend."); return route(); }
  }
  throw new Error("Berekenen duurt langer dan normaal. Kijk zo nog eens.");
}

function todo(w) {
  const s = [];
  if (!w.confirmed) s.push(h("li", {}, h("a", { href: "#instellingen" }, "Controleer de dieetregels"), " van iedereen. Tot die tijd is het weekplan een voorbeeld."));
  if (!w.stores.some(x => x.active)) s.push(h("li", {}, h("a", { href: "#prijzen" }, "Voeg winkels toe"), " en haal prijzen binnen."));
  else if (!w.plan) s.push(h("li", {}, h("a", { href: "#week" }, "Bereken de eerste week"), "."));
  return s.length ? card("Nog te doen", h("ol", {}, s)) : null;
}
function tipsCard(tips, after = route) {
  if (!tips.length) return null;
  return card("Voorraadtips", h("p", { class: "muted small" }, "Heel goedkoop en lang houdbaar. Je hoeft niets te kopen."), tips.map(t => h("div", { class: "item wrap" }, h("div", { class: "grow" }, h("strong", {}, `${t.count}x ${t.name}`), h("div", { class: "small" }, t.why), h("div", { class: "muted small" }, `${t.store_name} · ${t.place} · ${t.offer ? t.offer + " · " : ""}normaal ${eur(t.normal_cents)} per stuk`)), h("div", {}, h("div", { class: "price" }, eur(t.total_cents)), h("div", { class: "small" }, `${eur(t.saving_cents)} voordeel`)), btn("Op de lijst", async () => { await event("voorraadtip", null, { product_id: t.product_id, count: t.count }); toast(t.name + " staat op de lijst."); await after(); }, "s"))));
}

// ---------- Vandaag ----------
async function today() {
  const w = await get("/week"), c = chosen(w), d = c?.dinners.find(x => x.date === w.today), r = d && w.recipes[d.date];
  const done = d && w.cooked.some(x => x[0] === d.date && x[1] === d.recipe_id);
  const start = d?.shares.map(s => s.start_cooking).filter(Boolean).sort()[0];
  show(h("h1", {}, nl(w.today)), todo(w), w.plan?.demo && h("p", { class: "warn" }, "Dit is een voorbeeldweek. Je kunt pas vertrekken na controle van de dieetregels."),
    d ? card(null, h("p", { class: "big" }, d.name), h("p", {}, start ? `Begin om ${start}, klaar in ${d.minutes} minuten.` : `${d.minutes} minuten.`), h("p", { class: "muted" }, d.shares.map(s => s.name + (s.pct !== 100 ? ` (${s.pct}%)` : "") + (s.variant ? `: ${s.variant}` : "")).join(", ")),
      h("div", { class: "row" }, btn("Begin met koken", () => recipeView(r, d), "p"), btn("Vandaag iets anders", () => swapView(d.date)), done ? tag("Gekookt") : btn("Gekookt", async () => { await event("gekookt", null, { date: d.date, recipe_id: d.recipe_id }); toast("Voorraad bijgewerkt."); route(); })),
      done && rate(w, d)) : card(null, h("p", { class: "big" }, "Vandaag staat er geen gerecht gepland."), btn("Snel iets uit de kast", quick)),
    w.trip && h("p", { class: "warn" }, "Er loopt een winkelronde bij " + w.trip.store.name + ". ", h("a", { href: "#lijst" }, "Naar de lijst")),
    c && card("Boodschappen", h("p", {}, `${nl(c.shop_date)} bij ${c.store_name}, ongeveer `, h("span", { class: "price" }, eur(c.checkout_cents)), "."), h("p", { class: "muted small" }, w.plan.advice.reason)), tipsCard(w.stock_tips));
}
const rate = (w, d) => h("div", {}, h("h3", {}, "Hoe was het?"), w.eaters.map(e => h("div", { class: "row" }, h("span", { class: "grow" }, e.name), [["lekker", "Lekker"], ["prima", "Prima"], ["nooit_meer", "Nooit meer"]].map(([k, t]) => btn(t, async () => { await event("beoordelen", null, { eater_id: e.id, recipe_id: d.recipe_id, rating: k }); toast(`Bewaard voor ${e.name}.`); }, "s")))));
async function quick() { const l = await get("/emergency"); open("Snel uit de kast", l.length ? l.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, x.recipe.name), h("div", { class: "muted small" }, `${x.recipe.total_minutes} min` + (x.missing.length ? " · mist: " + x.missing.join(", ") : " · alles in huis"))), btn("Bekijken", () => recipeView(x.recipe), "s"))) : h("p", {}, "Er past nu niets bij de bevestigde voorraad en jullie regels.")); }
async function swapView(date) {
  const l = await get("/plan/options?date=" + date);
  open("Iets anders op " + nl(date), l.length ? l.map(o => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, o.name), h("div", { class: "muted small" }, `${o.minutes} min` + (o.missing ? ` · ${o.missing} prijzen ontbreken` : ""))), h("span", { class: "price" }, (o.difference_cents > 0 ? "+" : "") + eur(o.difference_cents)), btn("Kies", async () => { await post("/plan/swap", { date, recipe_id: o.recipe_id }); dlg.close(); toast("Alleen deze dag is aangepast."); route(); }, "s"))) : h("p", {}, "Er past geen ander gerecht binnen jullie regels."));
}
function recipeView(r, d) {
  if (!r) return toast("Dit recept is niet beschikbaar.");
  const n = r.per_portion;
  open(r.name, h("p", { class: "muted" }, `${r.total_minutes} min · ${r.servings} personen` + (n.kcal ? ` · per portie ongeveer ${n.kcal} kcal, ${n.protein_g} g eiwit, ${n.vegetables_g ?? "onbekend aantal"} g groente (schatting)` : "")), r.note && h("p", {}, r.note),
    h("h3", {}, "Nodig"), h("ul", {}, r.ingredients.map(i => h("li", {}, `${i.text} ${i.name.toLowerCase()}`, i.allergens.length ? h("span", { class: "muted small" }, ` (${i.allergens.map(allergenName).join(", ")})`) : null))), h("h3", {}, "Stappen"), h("ol", {}, r.steps.map(s => h("li", {}, s.text, " ", tag(s.minutes + " min")))),
    h("div", { class: "row" }, btn("Eenvoudiger", async () => { const v = await post("/recipes/simplify", { recipe_id: r.id }); open(r.name + ", eenvoudiger", h("ol", {}, v.steps.map(s => h("li", {}, s)))); }), btn("Aanpassen", () => adaptView(r)), btn("Er gaat iets mis", () => helpView(r))));
}
function adaptView(r) { const w = inp("", { placeholder: "zonder champignons, pittiger, sneller", required: true }), o = h("div"); open(r.name + " aanpassen", form(async () => { const v = await post("/recipes/adapt", { recipe_id: r.id, wish: w.value }); o.replaceChildren(h("p", {}, "Wijzigingen: " + v.changes.join(", ") + "."), h("ul", {}, v.view.ingredients.map(i => h("li", {}, i.text + " " + i.name.toLowerCase()))), btn("Bewaar als concept", async () => { await put("/docs/recept/" + uid(), { data: { status: "concept", recipe: v.recipe } }); toast("Staat bij Recepten als concept."); dlg.close(); })); }, field("Wat wil je anders?", w), save("Voorstel maken")), o); }
function helpView(r) { const s = sel({ aangebrand: "Aangebrand", te_zout: "Te zout", te_pittig: "Te pittig", te_dun: "Te dun", te_droog: "Te droog", niet_gaar: "Nog niet gaar", ontbreekt: "Er ontbreekt iets" }), o = h("div"); open("Hulp bij " + r.name, form(async () => { const v = await post("/cook-help", { recipe_id: r.id, problem: s.value }); o.replaceChildren(h("ul", {}, v.fix.map(x => h("li", {}, x))), v.emergency && h("p", {}, `Lukt het niet? Met wat er in huis is kan ${v.emergency.name} in ${v.emergency.minutes} minuten.`)); }, field("Wat gaat er mis?", s), save("Toon oplossing")), o); }

// ---------- Week ----------
async function week() {
  const w = await get("/week"), c = chosen(w), p = w.plan;
  if (!c) return show(h("h1", {}, "Week"), todo(w), card(null, h("p", {}, "Er is nog geen weekplan. Het plan wordt normaal vanzelf gemaakt op " + when(w.plan_at) + "."), btn("Nu berekenen", replan, "p")));
  const warn = [c.missing.length && `Geen prijs voor: ${c.missing.join(", ")}.`, c.stale.length && `Verouderde prijs voor ${c.stale.length} artikelen.`, c.estimated.length && `Geschatte prijs voor ${c.estimated.length} artikelen.`, !c.open && "Deze winkel is dan dicht.", ...c.notes].filter(Boolean);
  show(h("div", { class: "row" }, h("h1", { class: "grow" }, "Week vanaf " + nl(p.shop_date, { day: "numeric", month: "long" })), btn("Opnieuw berekenen", replan)), todo(w),
    p.demo && h("p", { class: "warn" }, "Voorbeeld: de dieetregels zijn nog niet bevestigd."),
    w.proposal && w.proposal !== p.id && h("p", { class: "warn" }, "Er is een nieuw voorstel. ", btn("Bekijken", () => proposal(w.proposal), "s")),
    card(null, h("div", { class: "row top" }, h("div", { class: "grow" }, h("p", { class: "big" }, c.store_name + " · ", h("span", { class: "price" }, eur(c.checkout_cents))), h("p", {}, p.advice.reason), p.advice.second_stop && h("p", {}, p.advice.second_stop), warn.map(x => h("p", { class: "warn small" }, x)),
      c.shortage && h("p", { class: "warn" }, `Je komt ${eur(c.shortage.cents)} tekort. ${c.shortage.solution || "Verhoog het bedrag of sla een dag over."}`), c.shortage && c.shortage.solution && btn("Dit toepassen", async () => { await post("/plan/fix"); toast("Toegepast."); route(); }, "p")),
    w.nutrition.length > 0 && card("Voedingsdoelen", w.nutrition.map(n => h("p", {}, h("strong", {}, n.name), ": ", [["kcal", "kcal"], ["protein_g", "g eiwit"], ["vegetables_g", "g groente"]].filter(k => n[k[0]].goal != null).map(k => `${n[k[0]].planned ?? "onbekend"} van ${n[k[0]].goal} ${k[1]}`).join(", "))), h("p", { class: "muted small" }, "Gemiddeld per avondmaaltijd, geschat per ingrediënt.")),
      h("div", { class: "row" }, btn("Waarom deze winkel?", compare), btn("Delen", async () => { const { text } = await get("/plan/share"); open("Week delen", h("pre", { style: "white-space:pre-wrap" }, text), btn("Kopiëren", () => copy(text), "p")); }))),
      w.month && h("p", { class: "muted small" }, `Maandbudget: nog ${eur(w.month.left_cents)}` + (w.month.per_shop_day_cents != null ? `, ongeveer ${eur(w.month.per_shop_day_cents)} per winkeldag.` : "."))),
    card("Gerechten", c.dinners.map(d => h("div", { class: "item wrap" }, h("div", { class: "grow" }, h("div", { class: "muted small" }, nl(d.date)), h("strong", {}, d.name), " ", d.locked && tag("Vast"), " ", d.from_stock && tag("Uit voorraad"), h("div", { class: "muted small" }, `${d.minutes} min · ${eur(d.cost_per_portion)} per portie` + (d.lunchbox ? ` · ${d.lunchbox} lunchportie(s)` : "") + (d.freeze ? ` · ${d.freeze} voor de vriezer` : ""))),
      h("div", { class: "row" }, btn("Recept", () => recipeView(w.recipes[d.date], d), "s"), btn("Wissel", () => swapView(d.date), "s"), btn(d.locked ? "Losmaken" : "Vastzetten", async () => { await post("/plan/lock", { date: d.date, locked: !d.locked }); route(); }, "s"), btn("Dag", () => dayView(d.date, w), "s"))))),
    card("Een andere dag aanpassen", h("div", { class: "row" }, Array.from({ length: 7 }, (_, i) => { const x = new Date(p.shop_date + "T12:00"); x.setDate(x.getDate() + i + 1); return x.toISOString().slice(0, 10); }).filter(d => !c.dinners.some(x => x.date === d)).map(d => btn(nl(d, { weekday: "short", day: "numeric" }), () => dayView(d, w), "s")))),
    groceries(c, w), tipsCard(w.stock_tips));
}
const copy = async t => { try { await navigator.clipboard.writeText(t); toast("Gekopieerd."); } catch { toast("Selecteer de tekst en kopieer die zelf."); } };
async function proposal(id) { const p = await get("/plans/" + id), c = p.advice.plans.find(x => x.store_id === p.store_id) || p.advice.plans[0]; open("Nieuw voorstel", h("p", {}, `${c.store_name}, ${eur(c.checkout_cents)}. ${p.advice.reason}`), h("ul", {}, c.dinners.map(d => h("li", {}, nl(d.date, { weekday: "long" }) + ": " + d.name))), btn("Overnemen", async () => { await post(`/plans/${id}/accept`); dlg.close(); route(); }, "p")); }
function groceries(c, w) {
  const dep = [...new Set(c.lines.map(l => l.department))];
  return card("Boodschappen", dep.map(k => h("div", {}, h("h3", {}, k), c.lines.filter(l => l.department === k).map(l => h("details", {}, h("summary", {}, h("span", { class: "grow" }, `${l.count}x ${l.name} `, l.offer && tag(l.offer), " ", l.quality !== "ok" && tag(l.quality, true)), h("span", { class: "price" }, eur(l.goods_cents - l.discount_cents + l.deposit_cents))),
    h("p", { class: "small" }, "Voor: " + l.uses.map(u => u.label + (u.date ? " (" + nl(u.date, { weekday: "short" }) + ")" : "")).join(", ")), h("p", { class: "muted small" }, `Nodig ${qty(l.needed, l.unit)}` + (l.from_stock ? `, waarvan ${qty(l.from_stock, l.unit)} in huis` : "") + `. Prijs ${eur(l.unit_cents)} van ${when(l.price_at)}, bron: ${l.price_source || "onbekend"}.`),
    (w.substitutes[l.key] || []).length ? h("p", { class: "small" }, "Alternatief: " + w.substitutes[l.key].map(a => `${a.name} (${eur(a.goods_cents - a.discount_cents + a.deposit_cents)})`).join(", ")) : null)))),
    h("p", { class: "small muted" }, "Verdeling: " + Object.entries(c.categories).map(([k, v]) => `${k} ${eur(v)}`).join(" · ")), c.deposit_cents ? h("p", { class: "small muted" }, "Inclusief statiegeld " + eur(c.deposit_cents) + ".") : null,
    h("div", { class: "row" }, btn("Iets toevoegen", addView), btn("Naar winkelmand", async () => { const x = await get("/plan/cart"); open("Lijst voor " + x.store, h("p", {}, x.note), h("textarea", { readonly: true }, x.text), h("div", { class: "row" }, btn("Kopieer lijst", () => copy(x.text), "p"), btn("Kopieer als CSV", () => copy(x.csv)))); })));
}
async function compare() {
  const [l, d] = await Promise.all([get("/plan/compare"), get("/plan/days")]);
  open("Dezelfde lijst bij elke winkel", h("div", { class: "scroll" }, h("table", {}, h("thead", {}, h("tr", {}, ["Winkel", "Kassa", "Met reis", "Bezorgen", "Compleet", ""].map(x => h("th", {}, x)))), h("tbody", {}, l.map(s => h("tr", {}, h("td", {}, s.store_name), h("td", { class: "n" }, eur(s.checkout_cents)), h("td", { class: "n" }, eur(s.all_in_cents)), h("td", { class: "n" }, s.delivery ? (s.delivery.total_cents == null ? "onder minimum" : eur(s.delivery.total_cents)) : "–"), h("td", {}, s.comparable ? "Ja" : `Nee: ${s.missing.length} zonder prijs, ${s.stale} oud`), h("td", {}, btn("Kies", async () => { await post("/plan/store", { store_id: s.store_id }); dlg.close(); route(); }, "s"))))))),
    h("p", { class: "small muted" }, "Alleen complete, actuele en vergelijkbare lijsten doen mee in het advies."), h("h3", {}, "Zelfde winkel, andere dag"), d.advice ? h("p", {}, d.advice) : h("ul", {}, d.days.map(x => h("li", {}, `${x.label}: ${eur(x.checkout_cents)}`))));
}
async function dayView(date, w) {
  const [s, o] = await Promise.all([get("/settings"), get("/docs/dag")]);
  const cur = o.find(x => x.data.date === date)?.data.day || s.data.week_a[(new Date(date + "T12:00").getDay() + 6) % 7];
  const cook = chk("Koken", cur.cook), busy = chk("Drukke avond, snel gerecht", cur.busy), g = inp(cur.guests.join(", "), { placeholder: "bijv. 100, 100, 50" }), max = inp(cur.max_minutes ?? "", { type: "number", min: 5 }), lb = inp(cur.lunchbox, { type: "number", min: 0 }), fr = inp(cur.freeze, { type: "number", min: 0 });
  const who = checks("Wie eet mee?", w.eaters.map(e => [e.id, e.name]), cur.eaters || w.eaters.map(e => e.id)), t = w.eaters.map(e => [e.id, inp(cur.times[e.id] || "", { type: "time" }), e.name]);
  open(nl(date), form(async () => {
    const eaters = who.get();
    await put("/docs/dag/" + uid(), { data: { date, day: { cook: cook.i.checked, busy: busy.i.checked, eaters: eaters.length === w.eaters.length ? null : eaters, guests: g.value.split(/[,;\s]+/).filter(Boolean).map(Number), max_minutes: max.value ? +max.value : null, lunchbox: +lb.value, freeze: +fr.value, times: Object.fromEntries(t.filter(x => x[1].value).map(x => [x[0], x[1].value])) } } });
    dlg.close(); toast("Alleen deze dag is aangepast."); route();
  }, cook, busy, who, h("div", { class: "row" }, t.map(x => field("Eettijd " + x[2], x[1]))), field("Gasten, portie in procenten", g, "Een kind eet bijvoorbeeld 50."), h("div", { class: "row" }, field("Hoogstens minuten", max), field("Extra lunchporties", lb), field("Extra voor vriezer", fr)), save()),
    btn("Terug naar het vaste schema", async () => { const x = o.find(x => x.data.date === date); if (x) await del("/docs/dag/" + x.id); dlg.close(); route(); }));
}
function addView() { const t = inp("", { required: true, placeholder: "bijv. 2 pakken melk" }); open("Iets toevoegen", form(async () => { const p = await post("/parse/speech", { text: t.value }); const v = await event("toevoegen", null, { text: t.value }); const u = p.items.filter(i => i.unclear).map(i => `${i.text}: ${i.unclear}`); toast(u.length ? u.join(" ") : "Toegevoegd."); dlg.close(); route(); return v; }, field("Eenmalige boodschap", t), save("Toevoegen"))); }

// ---------- Winkelronde ----------
async function list() {
  const w = await get("/week"), t = w.trip, c = chosen(w);
  if (!t) return show(h("h1", {}, "Boodschappen"), todo(w), c ? card(null, h("p", {}, `${nl(c.shop_date)} bij ${c.store_name}: ${c.total_lines} artikelen, verwacht ${eur(c.checkout_cents)}.`), h("p", { class: "muted small" }, "Vertrek legt lijst, prijzen en acties vast. Daarna verandert er niets meer vanzelf."), btn("Vertrek", async () => { await post("/trips", { plan_id: w.plan.id }); route(); }, "p")) : null, c && groceries(c, w), tipsCard(w.stock_tips));
  const dep = [...new Set([...t.store.departments, ...t.items.map(i => i.line.department)])].filter(d => t.items.some(i => i.line.department === d));
  const ev = async (op, i, p) => { await event(op, i.id, p); await route(); };
  show(h("h1", {}, t.store.name), dep.map(k => card(k, t.items.filter(i => i.line.department === k).map(i => { const on = i.state === "gepakt"; return h("div", { class: "item" + (on ? " done" : "") }, (() => { const x = h("input", { type: "checkbox", checked: on, "aria-label": i.line.name, onchange: () => ev(on ? "terugzetten" : "afvinken", i).catch(e => toast(e.message)) }); return x; })(), h("div", { class: "grow t" }, `${i.count}x ${i.line.name}`, " ", i.line.offer && tag(i.line.offer), " ", i.line.quality === "dieet" ? tag("past niet meer bij de dieetregels", true) : i.state === "uitverkocht" && tag("uitverkocht", true)), h("span", { class: "price" }, eur(i.line.unit_cents * i.count)), btn("Anders", () => itemView(t, i), "s")); }))),
    h("div", { class: "sticky row" }, h("div", { class: "grow" }, h("strong", {}, "In de kar: " + eur(t.taken_cents)), h("div", { class: "muted small" }, "Verwacht " + eur(t.expected_cents) + (w.budget_cents != null ? ` · budget ${eur(w.budget_cents)}` : ""))), btn("Toevoegen", addView), btn("Aankoop afronden", () => finish(t), "p")));
}
async function itemView(t, i) {
  const n = inp(i.count, { type: "number", min: 0 }), o = h("div", {}, "Alternatieven laden…");
  const go = async (op, p) => { await event(op, i.id, p); dlg.close(); route(); };
  open(i.line.name, h("div", { class: "row" }, field("Aantal", n), btn("Aantal opslaan", () => go("aantal", { count: +n.value }))), btn("Uitverkocht", () => go("uitverkocht")), h("h3", {}, "Vervangen door"), o);
  try { const v = await get(`/trips/${t.id}/items/${i.id}/alternatives`); o.replaceChildren(...(v.alternatives.length ? v.alternatives.map(a => h("div", { class: "item" }, h("div", { class: "grow" }, a.name), h("span", { class: "price" }, eur(a.goods_cents - a.discount_cents + a.deposit_cents)), btn("Kies", () => go("vervangen", { product_id: a.product_id }), "s"))) : [h("p", {}, "Geen veilig alternatief met bekende prijs.")])); } catch (e) { o.textContent = e.message; }
}
function finish(t) { const got = t.items.filter(i => i.state === "gepakt"), p = inp("", { inputmode: "decimal" }); open("Aankoop afronden", h("p", {}, "Alleen deze producten komen in de voorraad:"), h("ul", {}, got.map(i => h("li", {}, `${i.count}x ${i.line.name}`))), form(async () => { await event("aankoop", t.id, { paid_cents: cents(p.value) }); dlg.close(); toast("Aankoop geboekt."); location.hash = "voorraad"; route(); }, field("Betaald bedrag (mag leeg)", p), save("Afronden"))); }

// ---------- Voorraad ----------
async function stock() {
  const s = await get("/stock"), places = [...new Set(s.lots.map(l => l.lot.location))];
  show(h("h1", {}, "Voorraad"), tipsCard(s.tips), s.learned.length ? card("Opgemerkt", s.learned.map(l => h("p", {}, l.text, " ", btn("Instellen", () => favView({ group: l.group, name: l.name, mode: "low_stock", packs: 1, min_stock: 1 }), "s")))) : null,
    h("div", { class: "row", style: "margin-bottom:.9rem" }, btn("Voorraad toevoegen", () => lotAdd(s.groups), "p"), btn("Tekst van een kastfoto", () => shelf(s.groups))),
    places.length ? places.map(p => card(p[0].toUpperCase() + p.slice(1), s.lots.filter(l => l.lot.location === p).map(({ lot: l, text, days_left: d }) => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, l.name), " ", !l.certain && tag("niet zeker", true), h("div", { class: "muted small" }, text + (l.opened ? " · open" : "") + (l.expires ? ` · houdbaar tot ${nl(l.expires, { day: "numeric", month: "long" })}` : ""))), d != null && d <= 3 && tag(d < 0 ? "over datum" : d === 0 ? "vandaag op" : `nog ${d} dagen`, true), btn("Wijzig", () => lotView(l), "s"))))) : card(null, h("p", {}, "Nog geen voorraad. Wat je koopt en afvinkt komt hier vanzelf.")));
}
function lotView(l) { const q = inp(l.qty / 1000, { type: "number", min: 0, step: "any" }), e = inp(l.expires || "", { type: "date" }), p = sel({ koelkast: "Koelkast", vriezer: "Vriezer", voorraadkast: "Voorraadkast" }, l.location), c = chk("Dit klopt zeker", l.certain); open(l.name, form(async () => { const x = { qty: Math.round(+q.value * 1000), certain: c.i.checked }; if (e.value) x.expires = e.value; if (p.value !== l.location) x.location = p.value; await event("partij", l.id, x); dlg.close(); route(); }, h("div", { class: "row" }, field(`Hoeveel is er nog? (${UNITS[l.unit] || l.unit})`, q), field("Houdbaar tot", e), field("Plek", p)), c, save()), btn("Op", async () => { await event("partij", l.id, { qty: 0 }); dlg.close(); route(); })); }
const groupSel = (g, v) => sel({ "": "Kies…", ...Object.fromEntries([...g].sort((a, b) => a.name.localeCompare(b.name, "nl")).map(x => [x.slug, x.name])) }, v);
function lotAdd(g, v) { const s = groupSel(g, v), q = inp("", { type: "number", min: 0, step: "any", required: true }), e = inp("", { type: "date" }), p = sel({ voorraadkast: "Voorraadkast", koelkast: "Koelkast", vriezer: "Vriezer" }), u = h("span"); const f = () => { u.textContent = UNITS[g.find(x => x.slug === s.value)?.unit] || ""; }; s.onchange = f; f(); open("Voorraad toevoegen", form(async () => { const x = g.find(x => x.slug === s.value); if (!x) throw new Error("Kies een product."); await event("partij_toevoegen", null, { group: x.slug, name: x.name, qty: Math.round(+q.value * 1000), unit: x.unit, location: p.value, expires: e.value || null, certain: true }); dlg.close(); route(); }, field("Product", s), h("p", {}, "Hoeveelheid in ", u), field("Hoeveelheid", q), field("Plek", p), field("Houdbaar tot (mag leeg)", e), save("Toevoegen"))); }
function shelf(g) { const t = h("textarea"), o = h("div"); open("Tekst van een kastfoto", h("p", {}, "De Android-app leest foto's op de telefoon zelf. Plak hier eventueel de gelezen tekst."), form(async () => { const v = await post("/stock/shelf", { text: t.value }); o.replaceChildren(...(v.suggestions.length ? v.suggestions.map(x => h("div", { class: "item" }, h("span", { class: "grow" }, `${x.name} (gelezen: ${x.seen})`), btn("Klopt", () => lotAdd(g, x.group), "s"))) : [h("p", {}, "Niets herkend.")])); }, field("Tekst", t), save("Herkennen")), o); }

// ---------- Recepten ----------
async function recipes() {
  const [r, p, s] = await Promise.all([get("/recipes"), get("/proposals"), get("/docs/suggestie")]);
  show(h("div", { class: "row" }, h("h1", { class: "grow" }, "Recepten"), btn("Eigen recept toevoegen", recipeAdd, "p"), btn("Idee voorstellen", () => { const t = inp("", { required: true }); open("Idee voorstellen", form(async () => { await put("/docs/suggestie/" + uid(), { data: { text: t.value } }); dlg.close(); route(); }, field("Wat lijkt je lekker?", t), save())); })),
    p.length ? card("Opgemerkt uit de cijfers", p.map(x => h("p", {}, x.text, " ", btn("Ja, vermijden", async () => { const d = (await get("/docs/eter")).find(e => e.data.id === x.eater); await put("/docs/eter/" + x.eater, { data: { ...d.data, dislikes: [...d.data.dislikes, { slug: x.dislike, form: null }] }, base_version: d.version }); toast("Bewaard."); route(); }, "s")))) : null, s.length ? card("Ideeën", s.map(x => h("p", {}, `${x.data.by}: ${x.data.text}`))) : null,
    r.drafts.length ? card("Concepten", h("p", { class: "muted small" }, "Een concept komt pas in de planning na jouw controle."), r.drafts.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, x.recipe.name), (x.unclear || []).map(u => h("div", { class: "small err" }, u))), btn("Controleren", () => draftView(x), "s")))) : null,
    card(null, r.recipes.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, x.name), h("div", { class: "muted small" }, `${x.total_minutes} min · ${x.cuisine}` + (x.per_portion.kcal ? ` · ${x.per_portion.kcal} kcal` : "")), x.blocked.map(b => h("div", { class: "small err" }, b))), btn("Bekijken", () => recipeView(x), "s")))));
}
function recipeAdd() { const t = h("textarea", { placeholder: "Naam\n2 personen\n- 200 g spaghetti\n- 1 ui\nKook de pasta 10 minuten." }), u = inp("", { type: "url" }); open("Eigen recept", form(async () => { const x = await post("/recipes/import", u.value ? { url: u.value } : { text: t.value }); route(); draftView(x); }, field("Tekst", t), field("Of een link", u), save("Lezen"))); }
function draftView(x) {
  const r = structuredClone(x.recipe), n = inp(r.name), p = inp(r.servings, { type: "number", min: 1 }), i = h("textarea", {}, r.ingredients.map(a => `${a.slug} ${a.qty / 1000}`).join("\n")), s = h("textarea", {}, r.steps.map(a => `${a.kind} | ${a.minutes} | ${a.text}`).join("\n"));
  const open_ = (x.unclear || []).map(u => ({ u, c: chk(u, false) }));
  const send = async status => { r.name = n.value; r.servings = +p.value; r.ingredients = i.value.split("\n").filter(l => l.trim()).map(l => { const m = l.trim().split(/\s+/); return { slug: m[0], qty: Math.round(+m[1].replace(",", ".") * 1000) }; }); r.steps = s.value.split("\n").filter(l => l.trim()).map(l => { const m = l.split("|").map(y => y.trim()); return { kind: m[0], minutes: +m[1], text: m.slice(2).join("|") }; }); await put("/docs/recept/" + (x.id || x.recipe.id.replace(/^eigen-(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5")), { data: { status, recipe: r, unclear: open_.filter(o => !o.c.i.checked).map(o => o.u) } }); dlg.close(); toast(status === "actief" ? "Doet mee in de planning." : "Concept bewaard."); route(); };
  open("Recept controleren", open_.length ? h("div", { class: "warn small" }, h("p", {}, "Los elke regel op in de lijst hieronder en vink hem dan af."), open_.map(o => o.c)) : null, form(() => send("actief"), field("Naam", n), field("Personen", p), field("Ingrediënten", i, "Per regel: artikelnaam en hoeveelheid in gram, milliliter of stuks."), field("Stappen", s, "Per regel: prep, cook of parallel | minuten | tekst"), save("Goedkeuren voor planning")), btn("Als concept bewaren", () => send("concept")));
}

// ---------- Vaste producten ----------
async function favs() {
  const l = await get("/docs/favoriet");
  show(h("div", { class: "row" }, h("h1", { class: "grow" }, "Vaste producten"), btn("Toevoegen", () => favView({}), "p"), btn("Zin typen", ruleView)), h("p", { class: "muted" }, "Snacks, drinken en huishouden die vanzelf op de lijst komen."),
    card(null, l.length ? l.map(({ data: f, version }) => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, f.name), h("div", { class: "muted small" }, `${f.packs}x · ${MODES[f.mode]}` + (f.max_price ? ` · ${f.max_price.strict ? "onder" : "hoogstens"} ${eur(f.max_price.cents)} ${PER[f.max_price.per]}` : "") + (f.variants?.[0]?.flavour ? ` · ${f.variants[0].flavour}` : ""))), btn("Wijzig", () => favView(f, version), "s"))) : h("p", {}, "Nog geen vaste producten.")));
}
function ruleView() { const t = inp("", { required: true, placeholder: "Alleen naturel chips onder twee euro" }); open("Regel in gewone taal", form(async () => { const { draft: d } = await post("/parse/rule", { text: t.value }); await favView({ group: d.group || "", name: d.name, packs: d.packs, mode: d.mode, max_price: d.max_price, max_stock: d.max_stock, min_stock: d.min_stock || 0, variants: d.flavour ? [{ flavour: d.flavour }] : [] }, undefined, d.unclear); }, field("Regel", t), save("Lezen"))); }
async function favView(f, version, unclear = []) {
  const [st, w] = await Promise.all([get("/stock"), get("/week")]);
  const g = groupSel(st.groups, f.group), n = inp(f.name || ""), m = sel(MODES, f.mode || "always"), p = inp(f.packs ?? 1, { type: "number", min: 0 }), mn = inp(f.min_stock ?? 0, { type: "number", min: 0 }), mx = inp(f.max_stock ?? "", { type: "number", min: 0 }), pr = inp(money(f.max_price?.cents), { inputmode: "decimal" }), per = sel(PER, f.max_price?.per || "piece"), fl = inp(f.variants?.[0]?.flavour || ""), br = inp(f.variants?.[0]?.brand || ""), e = sel({ "": "Iedereen", ...Object.fromEntries(w.eaters.map(x => [x.id, x.name])) }, f.eater), pw = inp(f.pause_weeks ?? 0, { type: "number", min: 0 }), rot = chk("Afwisselen tussen soorten", f.rotate), req = chk("Mag niet wegvallen bij krap budget", f.required);
  g.addEventListener("change", () => { if (!n.value) n.value = g.selectedOptions[0].textContent; });
  const id = f.id || uid();
  open("Vast product", unclear.map(u => h("p", { class: "warn small" }, u)), form(async () => {
    const v = fl.value || br.value ? [{ ...(f.variants?.[0] || {}), flavour: fl.value || null, brand: br.value || null }, ...(f.variants || []).slice(1)] : [];
    const c = cents(pr.value);
    await put("/docs/favoriet/" + id, { data: { ...f, id, group: g.value, name: n.value, mode: m.value, packs: +p.value, min_stock: +mn.value, max_stock: mx.value === "" ? null : +mx.value, max_price: c == null ? null : { cents: c, per: per.value, strict: f.max_price?.strict || false }, eater: e.value || null, pause_weeks: +pw.value, rotate: rot.i.checked, required: req.i.checked, variants: v }, base_version: version });
    dlg.close(); toast("Bewaard."); route();
  }, field("Soort", g), field("Naam", n), h("div", { class: "row" }, field("Wanneer", m), field("Aantal verpakkingen", p)), h("div", { class: "row" }, field("Aanvullen onder", mn), field("Nooit meer dan", mx)), h("div", { class: "row" }, field("Hoogste prijs", pr), field("Prijs is", per)), h("div", { class: "row" }, field("Smaak", fl), field("Merk", br)), h("div", { class: "row" }, field("Voor wie", e), field("Weken pauze na aankoop", pw)), rot, req, save()),
    f.id && btn("Verwijderen", () => sure(`${f.name} niet meer vast kopen?`, "Verwijderen", async () => { await del("/docs/favoriet/" + f.id); route(); }), "d"));
}

// ---------- Prijzen ----------
const chainName = (chains, id) => chains.find(c => c.id === id)?.name || id;
async function prices() {
  const [s, st, o] = await Promise.all([get("/sources"), get("/docs/winkel"), get("/docs/actie")]), admin = me.role === "beheerder";
  const own = o.filter(x => !x.data.source), auto = o.filter(x => x.data.source).sort((a, b) => a.data.chain.localeCompare(b.data.chain) || a.data.name.localeCompare(b.data.name)), day = d => nl(d, { day: "numeric", month: "short" });
  const act = d => [`${chainName(s.chains, d.chain)}: ${d.name ? d.name + ", " : ""}${kind(d.kind)}`, h("div", { class: "muted small" }, `${day(d.valid_from)} t/m ${day(d.valid_to)}` + (d.needs_card ? " · klantenkaart" : "") + (d.source ? ` · ${d.source}` : ""))];
  const q = inp("", { type: "search", placeholder: "bijv. pasta" }), res = h("div"), file = h("input", { type: "file", accept: ".csv,text/csv" });
  const find = async () => { const v = await get("/products?q=" + encodeURIComponent(q.value)); res.replaceChildren(...v.products.map(p => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, p.name), h("div", { class: "muted small" }, `${p.chain} · ${qty(p.size, p.unit)} · ${p.price_source} · ${when(p.price_at)} · allergenen ${p.allergens ? (p.allergens.map(allergenName).join(", ") || "geen") : "onbekend"}`)), h("span", { class: "price" }, eur(p.price_cents)), btn("Wijzig", () => productView(p), "s"))), ...v.catalog.map(p => h("div", { class: "item" }, h("div", { class: "grow" }, p.name, h("div", { class: "muted small" }, `${p.chain} · ${p.size} · uit openbare lijst`)), h("span", { class: "price" }, eur(p.cents)))), v.products.length + v.catalog.length ? "" : h("p", {}, "Niets gevonden.")); };
  show(h("h1", {}, "Winkels en prijzen"),
    card("Dekking", h("p", { class: "muted small" }, "Alleen winkels met complete en actuele prijzen doen mee in het advies."), h("div", { class: "scroll" }, h("table", {}, h("thead", {}, h("tr", {}, h("th", {}, "Winkel"), h("th", { class: "n" }, "Met prijs"), h("th", { class: "n" }, "Actueel"), h("th", { class: "n" }, "Allergenen bekend"))), h("tbody", {}, s.coverage.map(c => h("tr", {}, h("td", {}, c.store), h("td", { class: "n" }, `${c.priced} van ${c.needed}`), h("td", { class: "n" }, `${c.fresh} van ${c.needed}`), h("td", { class: "n" }, `${c.allergens_known} van ${c.products}`))))))),
    card("Winkels", st.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, x.data.name), " ", !x.data.active && tag("uit"), h("div", { class: "muted small" }, `${x.data.travel_minutes} min reizen`)), admin && btn("Wijzig", () => storeView(x.data, x.version, s.chains), "s"))), admin && btn("Winkel toevoegen", () => storeView({ active: true, opening: [], departments: [] }, undefined, s.chains), "p")),
    card("Bronnen", s.sources.map(b => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, b.name), h("div", { class: "muted small" }, `Laatst gelukt: ${when(b.last_success)}`), b.error && h("div", { class: "err small" }, b.error + " De vorige prijzen blijven gelden."), b.coverage?.note && h("div", { class: "muted small" }, b.coverage.note, b.coverage.observed_at ? ` Prijsdatum ${when(b.coverage.observed_at)}.` : " Prijsdatum onbekend, dus verouderd."), b.coverage?.per_chain && h("ul", { class: "muted small" }, Object.entries(b.coverage.per_chain).map(([c, p]) => h("li", {}, `${chainName(s.chains, c)}: ${p.offers != null ? `${p.offers} aanbiedingen, ${p.used} bruikbaar voor jullie` : `${p.found} van ${p.of} ingrediënten`}, ${p.observed_at ? `prijzen van ${when(p.observed_at)}` : "prijzen staan stil in deze bron en tellen niet als actueel"}`)))))), h("div", { class: "row" }, admin && btn("Openbare prijzen ophalen", async () => { toast("Ophalen…"); const v = await post("/import/checkjebon"); toast(`${v.products ?? 0} producten gekoppeld.`); route(); }), admin && me.credit && btn("Aanbiedingen ophalen", async () => { await post("/import/offers"); toast("Aangevraagd. Dit duurt een paar minuten."); }), btn("Folder of actie invoeren", folderView)),
      form(async () => { if (!file.files[0]) throw new Error("Kies een CSV-bestand."); const v = await api("POST", "/import/prices", await file.files[0].text(), true); toast(`${v.imported} prijzen ingevoerd. ${v.warnings.slice(0, 3).join(" ")}`); route(); }, field("Prijzen uit CSV", file, "Kolommen: store_id, channel, sku, name, amount, unit, cents, valid_from, valid_until, source, observed_at"), save("Invoeren"))),
    card("Acties", own.length ? own.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, act(x.data)), btn("Verwijder", async () => { await del("/docs/actie/" + x.data.id); route(); }, "s d"))) : h("p", {}, "Zelf geen acties ingevoerd."), auto.length > 0 && h("details", {}, h("summary", {}, `${auto.length} aanbiedingen automatisch gevonden`), auto.map(x => h("div", { class: "item" }, h("div", { class: "grow" }, act(x.data)))))),
    card("Producten", form(find, field("Zoeken", q), save("Zoeken")), res, btn("Product zelf invoeren", () => productView({}))));
}
const kind = k => ({ unit_price: `voor ${eur(k.cents)}`, percent_off: `${k.pct}% korting`, n_for_price: `${k.n} voor ${eur(k.cents)}`, buy_n_pay_m: `${k.n} halen, ${k.m} betalen`, second_half: "tweede halve prijs" })[k?.type] || "onduidelijk";
function storeView(s, version, chains) {
  const ch = sel(Object.fromEntries(chains.map(c => [c.id, c.name])), s.chain), n = inp(s.name || "", { required: true }), a = chk("Doet mee", s.active), tm = inp(s.travel_minutes ?? 0, { type: "number", min: 0 }), tc = inp(money(s.travel_cents ?? 0)), pc = inp(money(s.parking_cents ?? 0)), op = DAYS.map((d, i) => [d, inp(s.opening?.[i] || "", { placeholder: "leeg is dicht" })]), df = inp(money(s.delivery?.fee_cents)), dm = inp(money(s.delivery?.minimum_cents)), dep = h("textarea", {}, (s.departments || []).join("\n")), id = s.id || uid();
  open("Winkel", form(async () => { const o = op.map(x => x[1].value.trim()); await put("/docs/winkel/" + id, { data: { ...s, id, chain: ch.value, name: n.value, active: a.i.checked, travel_minutes: +tm.value, travel_cents: cents(tc.value) || 0, parking_cents: cents(pc.value) || 0, opening: o.some(Boolean) ? o : [], delivery: df.value ? { ...(s.delivery || {}), fee_cents: cents(df.value), minimum_cents: cents(dm.value) || 0 } : null, departments: dep.value.split("\n").map(x => x.trim()).filter(Boolean) }, base_version: version }); dlg.close(); toast("Bewaard."); route(); }, field("Keten", ch), field("Naam", n), a, h("div", { class: "row" }, field("Reistijd (min)", tm), field("Reiskosten", tc), field("Parkeren", pc)), h("div", { class: "row" }, field("Bezorgkosten", df), field("Minimumbedrag bezorgen", dm)), h("details", {}, h("summary", {}, "Openingstijden"), op.map(x => field(x[0], x[1]))), h("details", {}, h("summary", {}, "Looproute"), field("Afdelingen in volgorde", dep)), save()), s.id && btn("Verwijderen", () => sure(`${s.name} verwijderen?`, "Verwijderen", async () => { await del("/docs/winkel/" + s.id); route(); }), "d"));
}
async function productView(p) {
  const [st, s] = await Promise.all([get("/stock"), get("/sources")]);
  const c = sel(Object.fromEntries(s.chains.map(c => [c.id, c.name])), p.chain), g = groupSel(st.groups, p.group), n = inp(p.name || "", { required: true }), b = inp(p.brand || ""), f = inp(p.flavour || ""), z = inp(p.size ? p.size / 1000 : "", { type: "number", step: "any", min: 0, required: true }), u = sel({ g: "gram", ml: "milliliter", piece: "stuks" }, p.unit || "g"), pr = inp(money(p.price_cents)), dep = inp(money(p.deposit_cents || 0)), ean = inp(p.ean || ""), known = chk("Allergenen op het etiket gecontroleerd", p.allergens != null), al = checks("Allergenen", ALLERGENS, p.allergens || []), hist = h("div");
  open(p.id ? "Product wijzigen" : "Product invoeren", form(async () => { const v = { chain: c.value, group: g.value, name: n.value, brand: b.value, flavour: f.value, size: Math.round(+z.value * 1000), unit: u.value, deposit_cents: cents(dep.value) || 0, ean: ean.value || null, allergens: known.i.checked ? al.get() : null }; const x = cents(pr.value); if (x !== (p.price_cents ?? null)) v.price_cents = x; await put("/products/" + (p.id || uid()), v); dlg.close(); toast("Bewaard."); route(); }, h("div", { class: "row" }, field("Winkel", c), field("Soort", g)), field("Naam", n), h("div", { class: "row" }, field("Merk", b), field("Smaak", f)), h("div", { class: "row" }, field("Inhoud", z), field("Eenheid", u)), h("div", { class: "row" }, field("Prijs", pr), field("Statiegeld", dep), field("Barcode", ean)), known, al, save()), hist);
  if (p.id) { const v = await get(`/products/${p.id}/history`); hist.append(h("h3", {}, "Prijsverloop"), h("p", {}, "Normaal (4 weken): " + eur(v.median_28d)), h("ul", {}, v.history.slice(-12).map(x => h("li", {}, `${when(x.at)}: ${eur(x.cents)}${x.regular ? "" : " (actie)"}`)))); }
}
function folderView() {
  const t = h("textarea", { placeholder: "JUMBO\nGeldig van 30-12 t/m 5-1\nChips naturel 2e halve prijs" }), o = h("div");
  open("Folder of actie", h("p", {}, "Typ of plak de tekst. Niets telt mee voordat jij het hebt bevestigd."), form(async () => { const v = await post("/parse/folder", { text: t.value }); o.replaceChildren(...(v.offers.length ? v.offers.map(offerDraft) : [h("p", {}, "Geen actie herkend.")])); }, field("Tekst", t), save("Lezen")), o);
}
function offerDraft(d) {
  const from = inp(d.valid_from || "", { type: "date" }), to = inp(d.valid_to || "", { type: "date" }), card_ = chk("Klantenkaart nodig", d.needs_card), pr = checks("Voor deze producten", (d.products || []).map(p => [p.id, p.name]), (d.products || []).map(p => p.id)), done = h("p");
  return card(`${d.chain || "winkel onbekend"}: ${d.product}, ${kind(d.kind)}`, d.unclear.map(u => h("p", { class: "warn small" }, u)), h("div", { class: "row" }, field("Van", from), field("Tot en met", to)), card_, d.products?.length ? pr : h("p", { class: "err" }, "Dit product heeft nog geen prijs bij deze winkel. Voer het eerst in."), d.kind && d.chain && d.products?.length ? btn("Klopt, gebruiken", async () => { const id = uid(); if (!from.value || !to.value) throw new Error("Vul de geldigheidsdagen in."); await put("/docs/actie/" + id, { data: { id, chain: d.chain, product_ids: pr.get(), kind: d.kind, valid_from: from.value, valid_to: to.value, needs_card: card_.i.checked, confirmed: true } }); done.textContent = "Bewaard."; }, "p") : null, done);
}

// ---------- Uitgaven ----------
async function stats() {
  const s = await get("/stats"), t = h("textarea"), o = h("div");
  show(h("h1", {}, "Uitgaven"), s.month && card("Deze maand", h("p", { class: "big" }, `Nog ${eur(s.month.left_cents)} van ${eur(s.month.budget_cents)}`), h("p", { class: "muted" }, `${s.month.shop_days_left} winkeldag(en) te gaan.`)), card("Besparing", h("p", {}, s.measured ? `${eur(s.saving_cents)} over ${s.measured} aankopen, vergeleken met dezelfde boodschappen in jullie vaste winkel.` : "Nog niet te meten. Stel bij Instellingen een vaste winkel in; alleen complete vergelijkingen tellen.")),
    card("Aankopen", s.purchases.length ? h("div", { class: "scroll" }, h("table", {}, h("thead", {}, h("tr", {}, h("th", {}, "Dag"), h("th", {}, "Winkel"), h("th", { class: "n" }, "Verwacht"), h("th", { class: "n" }, "Betaald"), h("th", { class: "n" }, "Verschil"))), h("tbody", {}, s.purchases.map(p => h("tr", {}, h("td", {}, nl(p.shop_date, { day: "numeric", month: "short" })), h("td", {}, p.chain), h("td", { class: "n" }, eur(p.expected_cents)), h("td", { class: "n" }, p.paid_cents == null ? "–" : eur(p.paid_cents)), h("td", { class: "n" }, p.difference_cents == null ? "–" : eur(p.difference_cents))))))) : h("p", {}, "Nog geen aankopen.")),
    card("Kassabon", h("p", { class: "muted small" }, "De Android-app leest een foto van de bon op de telefoon. Hier kun je de tekst plakken."), form(async () => { const v = await post("/receipts", { text: t.value }); o.replaceChildren(...[h("p", {}, v.receipt.total == null ? "Totaal niet gelezen." : `Totaal ${eur(v.receipt.total)}${v.receipt.matches_total ? ", regels kloppen." : ", maar de regels tellen anders op."}`), v.already_used && h("p", { class: "warn" }, "Deze bon is al gebruikt."), h("ul", {}, v.comparison.filter(c => c.difference_cents !== 0).map(c => h("li", {}, `${c.name}: ${c.difference_cents == null ? "niet op de bon gevonden" : eur(c.difference_cents) + " verschil"}${c.why ? " (" + c.why + ")" : ""}`))), !v.already_used && v.receipt.total != null && btn("Klopt, bewaren", async () => { await post("/receipts", { text: t.value, confirm: true }); toast("Bon bewaard."); route(); }, "p")].filter(Boolean)); }, field("Tekst van de bon", t), save("Lezen")), o));
}

// ---------- Instellingen ----------
async function settings() {
  const [{ data: s, version }, eaters] = await Promise.all([get("/settings"), get("/docs/eter")]), admin = me.role === "beheerder";
  const st = (await get("/docs/winkel")).map(x => x.data), chains = [...new Set(st.map(x => x.chain))];
  const lst = v => v.length ? v.join(", ") : "geen";
  const D = (label, k, a = {}) => { const i = inp(s[k] ?? "", a); return [field(label, i), () => { s[k] = i.value === "" ? null : a.type === "number" ? +i.value : i.value; }]; };
  const E = (label, k, hint, nul) => { const i = inp(money(s[k]), { inputmode: "decimal" }); return [field(label, i, hint), () => { s[k] = cents(i.value) ?? (nul ? null : 0); }]; };
  const S = (label, k, o, num) => { const i = sel(o, s[k]); return [field(label, i), () => { s[k] = i.value === "" ? null : num ? +i.value : i.value; }]; };
  const dd = Object.fromEntries(DAYS.map((d, i) => [i, d])), mode = S("Nieuw weekplan", "publish_mode", { automatisch: "Meteen gebruiken", akkoord: "Eerst akkoord vragen", voorstellen: "Voorstellen tonen" });
  const F = [S("Plannen op", "plan_weekday", dd, 1), D("Tijd", "plan_time", { type: "time" }), S("Boodschappen op", "shop_weekday", dd, 1), D("Eettijd", "dinner_time", { type: "time" })],
    B = [E("Weekbudget", "budget_cents", "Leeg is geen grens.", 1), E("Maandbudget", "month_budget_cents", "", 1), E("Extra potje voor voorraad", "stock_budget_cents", "Voor acties om in te slaan."), E("Verrassingspotje", "surprise_cents")],
    T = [D("Voorraadtip vanaf % goedkoper", "stock_tip_pct", { type: "number", min: 5, max: 90 }), D("Hoogstens verpakkingen per tip", "stock_tip_max_packs", { type: "number", min: 1, max: 20 }), D("Prijzen gelden dagen", "max_price_age_days", { type: "number", min: 1 }), E("Tweede winkel vanaf besparing", "second_store_min_cents")],
    V = [D("Snelle avond (min)", "quick_minutes", { type: "number", min: 5 }), D("Vegetarische dagen", "vegetarian_days", { type: "number", min: 0, max: 7 }), D("Visdagen", "fish_days", { type: "number", min: 0, max: 7 }), D("Vleesdagen", "meat_days", { type: "number", min: 0, max: 7 }), D("Nieuwe gerechten per week", "max_new_recipes", { type: "number", min: 0 }), D("Fruitmomenten", "fruit_moments", { type: "number", min: 0 }), D("Toetjes", "desserts", { type: "number", min: 0 })],
    Q = [D("Stil vanaf", "quiet_from", { type: "time" }), D("Stil tot", "quiet_to", { type: "time" }), S("Vaste winkel voor besparing", "home_chain", { "": "Geen", ...Object.fromEntries(chains.map(c => [c, c])) }), mode];
  const wk = s.week_a.map((d, i) => { const c = chk(DAYS[i], d.cook), m = inp(d.max_minutes ?? "", { type: "number", min: 5, "aria-label": "Hoogstens minuten op " + DAYS[i] }); return [h("div", { class: "item" }, h("div", { class: "grow" }, c), h("div", { style: "width:7rem" }, m)), () => { d.cook = c.i.checked; d.max_minutes = m.value ? +m.value : null; }]; });
  const cards = checks("Klantenkaarten", chains.map(c => [c, c]), s.cards), tools = checks("Niet in huis", ["oven", "staafmixer", "wok", "magnetron", "grill"].map(t => [t, t]), s.missing_tools), cal = chk("Agenda mag bezette tijden doorgeven (nooit titels)", s.calendar_consent), it = checks("Koppelingen", [["checkjebon", "Openbare webprijzen (Checkjebon)"], ["prijsprofeet", "Aanbiedingen (PrijsProfeet)"], ["smart_home", "Keukenscherm"], ["hub", "Hub-account en beheer"], ["gateway", "Gateway"], ["ai_studio", "AI Studio (lokaal)"]], Object.entries(s.integrations).filter(x => x[1]).map(x => x[0]));
  const vf = inp(s.vacation?.from || "", { type: "date" }), vt = inp(s.vacation?.to || "", { type: "date" }), vr = inp(s.vacation?.return_list_day || "", { type: "date" }), vi = inp((s.vacation?.items || ["melk", "brood"]).join(", "));
  const all = [...F, ...B, ...T, ...V, ...Q], row = a => h("div", { class: "row top" }, a.map(x => x[0]));
  show(h("h1", {}, "Instellingen"),
    card("Eters en dieetregels", s.hard_rules_confirmed ? h("p", {}, tag("Bevestigd")) : h("p", { class: "warn" }, "Nog niet bevestigd. Controleer allergieën en dieet van iedereen."), eaters.map(({ data: e, version: v }) => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, e.name), h("div", { class: "small" }, `Allergieën: ${lst(e.allergies.map(allergenName))}. Dieet: ${lst(e.diets)}.`)), (admin || me.eater_id === e.id) && btn("Wijzig", () => eaterView(e, v), "s"))),
      admin && h("div", { class: "row" }, btn("Eter toevoegen", () => eaterView({ name: "", portion_pct: 100, allergies: [], diets: [], excluded: [], dislikes: [], cuisines: [], breakfast_days: [], lunch_days: [] })), !s.hard_rules_confirmed && btn("Controleren en bevestigen", () => open("Klopt dit voor iedereen?", h("ul", {}, eaters.map(({ data: e }) => h("li", {}, h("strong", {}, e.name), `: allergieën ${lst(e.allergies.map(allergenName))}; dieet ${lst(e.diets)}`))), h("p", {}, "‘Geen’ betekent dat jij bewust zegt dat er geen allergie of dieet is."), btn("Ja, dit klopt", async () => { await post("/rules/confirm", { eaters: eaters.map(({ data: e }) => ({ id: e.id, allergies: e.allergies, diets: e.diets })) }); dlg.close(); toast("Bevestigd. De week is opnieuw berekend."); route(); }, "p")), "p"))),
    admin ? h("div", { class: "card" }, form(async () => {
      all.forEach(x => x[1]()); wk.forEach(x => x[1]()); s.cards = cards.get(); s.missing_tools = tools.get(); s.calendar_consent = cal.i.checked; const on = it.get(); s.integrations = Object.fromEntries(["checkjebon", "prijsprofeet", "smart_home", "hub", "gateway", "ai_studio"].map(k => [k, on.includes(k)]));
      s.vacation = vf.value && vt.value ? { from: vf.value, to: vt.value, return_list_day: vr.value || vt.value, items: vi.value.split(",").map(x => x.trim()).filter(Boolean) } : null;
      await put("/settings", { data: s, base_version: version }); toast("Bewaard."); me = null; route();
    }, h("h2", {}, "Ritme"), row(F), h("fieldset", {}, h("legend", {}, "Koken op, en hoogstens minuten"), wk.map(x => x[0])), h("h2", {}, "Geld"), row(B), cards, h("h2", {}, "Voorraadtips en prijzen"), row(T), h("h2", {}, "Variatie"), row(V), tools, h("h2", {}, "Overig"), row(Q), cal, h("details", {}, h("summary", {}, "Vakantie"), h("div", { class: "row" }, field("Weg vanaf", vf), field("Tot en met", vt), field("Lijst voor thuiskomst op", vr)), field("Op de thuiskomstlijst", vi)), it, save())) : h("p", { class: "muted" }, "Andere instellingen beheert de beheerder."),
    card("Agenda", (() => { const f = h("input", { type: "file", accept: ".ics,text/calendar" }); return form(async () => { if (!f.files[0]) throw new Error("Kies een agendabestand."); const v = await api("POST", "/calendar", await f.files[0].text(), true); toast(`${v.quick_evenings.length} drukke avond(en) gevonden.`); route(); }, field("Agendabestand (.ics)", f, "Alleen begin en einde worden bewaard."), save("Inlezen")); })()),
    card("Mijn account", h("p", {}, `${me.username}, meldingen ${me.notify ? "aan" : "uit"}.`), h("div", { class: "row" }, btn("Telefoon koppelen", pairView, "p"), btn("Wachtwoord wijzigen", passView), btn(me.notify ? "Meldingen uitzetten" : "Meldingen aanzetten", async () => { await put("/users/" + me.id, { notify: !me.notify, eater_id: me.eater_id }); me = null; route(); }), btn("Afmelden", async () => { await post("/logout"); me = null; route(); }))));
}
function eaterView(e, version) {
  const n = inp(e.name, { required: true }), p = inp(e.portion_pct, { type: "number", min: 10, max: 400 }), a = checks("Allergieën", ALLERGENS, e.allergies), d = checks("Dieet", DIETS.map(x => [x, x]), e.diets), x = inp(e.excluded.join(", ")), dl = inp(e.dislikes.map(y => y.slug + (y.form ? ":" + y.form : "")).join(", ")), sp = sel({ "": "Maakt niet uit", 0: "Niet pittig", 1: "Licht", 2: "Pittig", 3: "Heel pittig" }, e.max_spice ?? ""), b = checks("Ontbijt thuis", DAYS.map((y, i) => [i, y]), e.breakfast_days), l = checks("Lunch thuis", DAYS.map((y, i) => [i, y]), e.lunch_days), id = e.id || uid(), sp_ = v => v.split(",").map(y => y.trim()).filter(Boolean);
  const k = inp(e.kcal_goal ?? "", { type: "number" }), pr = inp(e.protein_goal ?? "", { type: "number" }), v = inp(e.veg_goal_g ?? "", { type: "number" }), num = i => i.value === "" ? null : +i.value;
  open(e.id ? e.name : "Nieuwe eter", h("p", { class: "muted small" }, "Een wijziging in allergie of dieet vraagt daarna opnieuw om bevestiging."), form(async () => { await put("/docs/eter/" + id, { data: { ...e, id, name: n.value, portion_pct: +p.value, allergies: a.get(), diets: d.get(), excluded: sp_(x.value), dislikes: sp_(dl.value).map(y => { const [slug, form] = y.split(":"); return { slug, form: form || null }; }), max_spice: num(sp), breakfast_days: b.get().map(Number), lunch_days: l.get().map(Number), kcal_goal: num(k), protein_goal: num(pr), veg_goal_g: num(v) }, base_version: version }); dlg.close(); toast("Bewaard."); route(); }, field("Naam", n), field("Portie in procenten", p), a, d, field("Nooit gebruiken", x, "Artikelnamen met komma's."), field("Liever niet", dl, "Bijvoorbeeld champignons, of champignons:heel"), field("Pittigheid", sp), h("details", {}, h("summary", {}, "Ontbijt en lunch"), b, l), h("details", {}, h("summary", {}, "Voedingsdoelen per portie"), h("p", { class: "small muted" }, "Schatting, geen medisch advies."), h("div", { class: "row" }, field("Kcal", k), field("Eiwit (g)", pr), field("Groente (g)", v))), save()), e.id && me.role === "beheerder" && btn("Verwijderen", () => sure(`${e.name} verwijderen?`, "Verwijderen", async () => { await del("/docs/eter/" + e.id); route(); }), "d"));
}
async function pairView() { const p = await post("/pair", { url: location.origin }); const q = h("div", { class: "qr", role: "img", "aria-label": "QR-code om de telefoon te koppelen" }); const doc = new DOMParser().parseFromString(p.svg, "image/svg+xml"); if (doc.documentElement.nodeName === "svg") q.append(document.importNode(doc.documentElement, true)); open("Telefoon koppelen", h("p", {}, "Open de Android-app en scan deze code, of typ adres en code over. Geldig: 10 minuten, één keer."), q, h("p", {}, "Adres: ", h("strong", {}, location.origin)), h("p", { class: "code" }, p.code), location.protocol !== "https:" ? h("p", { class: "warn small" }, "Deze verbinding is niet versleuteld. Dat werkt alleen binnen je eigen netwerk.") : null); }
function passView() { const o = inp("", { type: "password", autocomplete: "current-password" }), n = inp("", { type: "password", autocomplete: "new-password" }); open("Wachtwoord wijzigen", form(async () => { await post("/me/password", { old: o.value, new: n.value }); dlg.close(); me = null; route(); }, field("Huidig wachtwoord", o), field("Nieuw wachtwoord", n, "Minstens 10 tekens. Alle apparaten worden afgemeld."), save())); }

// ---------- Beheer ----------
async function manage() {
  const [src, us, bk, ai, v3, { data: s, version }, ap] = await Promise.all([get("/sources"), get("/users"), get("/backups"), get("/ai"), get("/integrations"), get("/settings"), get("/updates/android").catch(() => null)]);
  const last = bk.files[0], pv = sel({ lokaal: "Alleen lokaal", openai: "OpenAI", claude: "Claude", ai_studio: "AI Studio (lokaal)" }, s.ai.provider), bd = sel({ 0: "€ 0 (geen betaalde aanroepen)", 200: "€ 2", 500: "€ 5", 1000: "€ 10", 2000: "€ 20" }, s.ai.budget_cents), fn = checks("Mag deze functies helpen", ai.functions.map(f => [f.id, f.name]), s.ai.enabled_functions);
  const row = (k, v) => h("tr", {}, h("th", {}, k), h("td", {}, v));
  show(h("h1", {}, "Beheer"),
    card("Toestand", h("table", {}, h("tbody", {}, row("Laatste planning", when(src.last_plan)), row("Taken bezig", String(src.queue)), row("Vrije ruimte", src.free_bytes == null ? "onbekend" : (src.free_bytes / 1e9).toFixed(1) + " GB"), row("Laatste back-up", last ? when(last.at) : h("span", { class: "err" }, "nog geen")), row("Kopie buiten de pool", bk.encrypted_copy ? "versleuteld ingesteld" : h("span", { class: "err" }, "niet ingesteld")), row("Versie", me.version))), h("p", {}, btn("Nu back-up maken", async () => { await post("/backups"); toast("Back-up gemaakt."); route(); })), src.errors.length ? h("details", {}, h("summary", {}, `${src.errors.length} fouten in de laatste 7 dagen`), h("ul", {}, src.errors.map(e => h("li", {}, `${when(e.at)} ${e.kind}: ${e.error}`)))) : h("p", { class: "muted" }, "Geen mislukte taken in de laatste 7 dagen.")),
    card("Gebruikers", us.map(u => h("div", { class: "item" }, h("div", { class: "grow" }, h("strong", {}, u.username), h("div", { class: "muted small" }, `${u.role} · meldingen ${u.notify ? "aan" : "uit"}`)), u.id !== me.id && btn("Verwijder", () => sure(`${u.username} verwijderen?`, "Verwijderen", async () => { await del("/users/" + u.id); route(); }), "s d"))), h("div", { class: "row" }, btn("Uitnodigen", async () => { const c = await post("/invite"); open("Uitnodiging", h("p", {}, "Open dit adres op het andere apparaat. 48 uur geldig, één keer."), h("p", { class: "code" }, c.code), h("p", {}, location.origin + "/?uitnodiging=" + c.code), btn("Kopieer adres", () => copy(location.origin + "/?uitnodiging=" + c.code), "p")); }, "p"))),
    card("Slimme hulp", h("p", {}, `Deze maand gebruikt: ${(ai.spent_microcents / 1e8).toLocaleString("nl-NL", { style: "currency", currency: "EUR", maximumFractionDigits: 4 })}. Bedragen, allergenen en aankopen controleert de server altijd zelf.`), form(async () => { s.ai = { ...s.ai, provider: pv.value, budget_cents: +bd.value, enabled_functions: fn.get() }; await put("/settings", { data: s, base_version: version }); toast("Bewaard."); route(); }, field("Aanbieder", pv), field("Gedeeld maximum per maand", bd), fn, h("p", { class: "muted small" }, "Zet je een functie aan bij OpenAI of Claude, dan gaat alleen de tekst van die ene vraag naar de aanbieder. Sleutel, model en tarief staan op de server."), save()),
      h("details", {}, h("summary", {}, "Meting"), h("table", {}, h("thead", {}, h("tr", {}, h("th", {}, "Lokaal"), h("th", { class: "n" }, "Bruikbaar"), h("th", { class: "n" }, "Harde fouten"))), h("tbody", {}, ai.local_score.map(m => h("tr", {}, h("td", {}, m.function), h("td", { class: "n" }, `${m.good} van ${m.cases}`), h("td", { class: "n" }, String(m.hard_violations)))))))),
    card("Koppelingen met V3", h("p", { class: "muted small" }, "Alles staat standaard uit. Zonder koppeling blijft de app volledig werken."), h("p", {}, `Hub: ${v3.hub.configured ? v3.hub.link.state : "geen adres ingesteld"}`), h("div", { class: "row" }, v3.hub.configured && btn("Hub koppelen", async () => { await post("/integrations/hub/enroll"); route(); }), v3.hub.configured && v3.hub.link.state === "gekoppeld" && btn("Ontkoppelen", async () => { await post("/integrations/hub/unlink"); route(); }), s.integrations.gateway && btn("Bij Gateway aanmelden", async () => { await post("/integrations/gateway/register"); toast("Aangemeld."); }), s.integrations.smart_home && btn("Keukenscherm koppelen", async () => { const t = await post("/kitchen/token"); open("Keukenscherm", h("p", {}, "Open dit adres op het keukenscherm. Een eerder scherm wordt hiermee afgemeld."), h("textarea", { readonly: true }, `${location.origin}/keuken#${t.token}`)); }))),
    card("Android-app", ap ? h("p", {}, `Versie ${ap.versionName} (${ap.versionCode}). `, h("a", { href: "/api/v1/updates/android/apk" }, "Downloaden"), h("br"), h("span", { class: "muted small", style: "word-break:break-all" }, "SHA-256: " + ap.sha256)) : h("p", {}, "Er staat nog geen APK klaar op deze server.")));
}
route();
