@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package nl.leon.food

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.speech.RecognizerIntent
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File
import java.time.LocalDate
import java.time.format.DateTimeFormatter
import java.util.Locale

private val Light = lightColorScheme(primary = Color(0xFF1F5C3A), onPrimary = Color.White, primaryContainer = Color(0xFFE4EEDD), onPrimaryContainer = Color(0xFF1D2A22), secondaryContainer = Color(0xFFE4EEDD), onSecondaryContainer = Color(0xFF1D2A22), background = Color(0xFFF6F4EC), surface = Color(0xFFF6F4EC), surfaceContainerLow = Color(0xFFFFFEFA), surfaceContainer = Color(0xFFFFFEFA), onBackground = Color(0xFF1D2A22), onSurface = Color(0xFF1D2A22), onSurfaceVariant = Color(0xFF5B675F), errorContainer = Color(0xFFFDECCF), onErrorContainer = Color(0xFF6E3C00))
private val Dark = darkColorScheme(primary = Color(0xFF8FCE9F), onPrimary = Color(0xFF0D1A12), primaryContainer = Color(0xFF24352A), onPrimaryContainer = Color(0xFFEAF0EA), secondaryContainer = Color(0xFF24352A), onSecondaryContainer = Color(0xFFEAF0EA), background = Color(0xFF121814), surface = Color(0xFF121814), surfaceContainerLow = Color(0xFF1B231E), surfaceContainer = Color(0xFF1B231E), onBackground = Color(0xFFEAF0EA), onSurface = Color(0xFFEAF0EA), onSurfaceVariant = Color(0xFFA5B2A8), errorContainer = Color(0xFF3B2C12), onErrorContainer = Color(0xFFFFCA7A))

private val NL = Locale.forLanguageTag("nl-NL")
fun day(d: String, p: String = "EEEE d MMMM"): String = runCatching { LocalDate.parse(d).format(DateTimeFormatter.ofPattern(p, NL)) }.getOrDefault(d)

class MainActivity : ComponentActivity() {
    private val incoming = mutableStateOf<Intent?>(null)
    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        enableEdgeToEdge()
        if (b == null) incoming.value = intent
        setContent { MaterialTheme(if (isSystemInDarkTheme()) Dark else Light) { Surface(Modifier.fillMaxSize()) { Root(incoming) } } }
    }
    override fun onNewIntent(i: Intent) { super.onNewIntent(i); incoming.value = i }
    override fun onResume() { super.onResume(); if (repo.loggedIn()) SyncWorker.now(this) }
}

/** Voert netwerkwerk uit en toont fouten in gewone taal. */
class Run(private val scope: CoroutineScope, private val say: (String) -> Unit) {
    operator fun invoke(f: suspend () -> Unit) { scope.launch { try { f() } catch (e: CancellationException) { throw e } catch (e: Exception) { Log.w("food", "Actie mislukt: ${e.message}, oorzaak: ${e.cause}"); say(e.message ?: "Er ging iets mis.") } } }
}
@Composable fun rememberRun(): Run { val s = rememberCoroutineScope(); val c = LocalContext.current; return remember { Run(s) { t -> Handler(Looper.getMainLooper()).post { Toast.makeText(c, t, Toast.LENGTH_LONG).show() } } } }

@Composable fun Root(incoming: MutableState<Intent?>) {
    val c = LocalContext.current
    val r = c.repo
    val login by r.login.collectAsStateWithLifecycle()
    val i = incoming.value
    val link = i?.dataString?.let { Core.pairLink(it) }
    if (!login || link != null) { Login(link) { incoming.value = null }; return }
    val s by r.screen.collectAsStateWithLifecycle(null)
    val offline by r.offline.collectAsStateWithLifecycle()
    var tab by rememberSaveable { mutableStateOf("vandaag") }
    var cook by rememberSaveable { mutableStateOf<String?>(null) }
    var shared by rememberSaveable { mutableStateOf<String?>(null) }
    LaunchedEffect(i) {
        when (val t = i?.getStringExtra("tab")) { null -> {} "kook" -> { cook = Repo.today(); tab = "vandaag" } else -> { tab = t; cook = null } }
        if (i?.action == Intent.ACTION_SEND) shared = i.getStringExtra(Intent.EXTRA_TEXT)
        incoming.value = null
    }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) { if (android.os.Build.VERSION.SDK_INT >= 33 && r.notifies()) ask.launch(android.Manifest.permission.POST_NOTIFICATIONS) }
    val w = s?.week
    val recipe = cook?.let { w?.o("recipes")?.o(it) }
    if (cook != null && recipe != null) { CookScreen(cook!!, recipe) { cook = null }; return }
    BackHandler(tab != "vandaag") { tab = "vandaag" }
    Scaffold(bottomBar = {
        Column {
        // Verplichte bronvermelding op elk scherm waar deze aanbiedingen kunnen staan.
        w?.o("credit")?.let { b -> Text(b.s("text"), Modifier.fillMaxWidth().clickable { runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(b.s("url")))) } }.padding(16.dp, 6.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.labelMedium) }
        NavigationBar {
            for ((k, t) in listOf("vandaag" to "Vandaag", "week" to "Week", "lijst" to "Lijst", "voorraad" to "Voorraad", "meer" to "Meer"))
                NavigationBarItem(tab == k, { tab = k }, icon = { Text(when (k) { "vandaag" -> "◐"; "week" -> "▤"; "lijst" -> "✓"; "voorraad" -> "▦"; else -> "≡" }, style = MaterialTheme.typography.titleLarge) }, label = { Text(t, maxLines = 1, softWrap = false, fontSize = with(LocalDensity.current) { 12.dp.toSp() }) })
        }
        }
    }) { p ->
        Column(Modifier.padding(p).consumeWindowInsets(p).imePadding()) {
            Status(s, offline)
            when {
                w == null && tab != "meer" -> Empty(offline)
                tab == "week" -> WeekTab(w!!)
                tab == "lijst" -> ListTab(w!!)
                tab == "voorraad" -> StockTab(w!!)
                tab == "meer" -> MoreTab(w)
                else -> TodayTab(w!!, { cook = it }) { tab = it }
            }
        }
    }
    shared?.let { t -> SharedText(t) { shared = null } }
}

@Composable private fun Empty(offline: Boolean) = Column(Modifier.fillMaxSize().padding(24.dp), Arrangement.Center, Alignment.CenterHorizontally) {
    if (offline) Text("Nog geen gegevens en geen verbinding met de server.") else CircularProgressIndicator()
}

@Composable private fun Status(s: Screen?, offline: Boolean) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    if (s == null) return
    if (offline || s.waiting > 0) Text(
        (if (offline) "Offline" + (if (s.at > 0) ", stand van " + java.text.SimpleDateFormat("EEEE HH:mm", NL).format(java.util.Date(s.at)) else "") else "Bezig met versturen") + (if (s.waiting > 0) " · ${s.waiting} wijziging(en) wachten" else ""),
        Modifier.fillMaxWidth().padding(16.dp, 8.dp), MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
    s.out.firstOrNull { it.state == "conflict" }?.let { o ->
        val d = o.answer?.let { JSONObject(it).o("error")?.o("details") }
        AlertDialog({}, { TextButton({ run { r.keepMine(o) } }) { Text("Mijn aantal: ${d?.l("jouw")}") } }, dismissButton = { TextButton({ run { r.dao.drop(o.seq) } }) { Text("Laat ${d?.l("huidig")} staan") } },
            title = { Text("Aantal is ook door een ander aangepast") }, text = { Text(o.label) })
    }
    s.out.filter { it.state == "geweigerd" }.forEach { o ->
        Notice("${o.label}: ${o.answer?.let { JSONObject(it).s("text") } ?: "geweigerd"}", "Begrepen") { run { r.dao.drop(o.seq) } }
    }
}

// ---------- Bouwstenen ----------
@Composable fun Title(t: String) = Text(t, Modifier.semantics { heading() }.padding(top = 4.dp, bottom = 4.dp), style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
@Composable fun Block(title: String? = null, content: @Composable ColumnScope.() -> Unit) = Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(MaterialTheme.colorScheme.surfaceContainerLow)) {
    Column(Modifier.padding(16.dp), Arrangement.spacedBy(8.dp)) { if (title != null) Text(title, Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold); content() }
}
@Composable fun Soft(t: String) = Text(t, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
@Composable fun Price(c: Long?, plus: Boolean = false) = Text((if (plus && c != null && c > 0) "+" else "") + eur(c), color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.SemiBold)
@Composable fun Big(t: String, on: Boolean = true, f: () -> Unit) = Button(f, Modifier.fillMaxWidth().heightIn(min = 56.dp), on) { Text(t) }
@Composable fun Plain(t: String, m: Modifier = Modifier, f: () -> Unit) = OutlinedButton(f, m.heightIn(min = 48.dp)) { Text(t) }
@Composable fun Notice(t: String, action: String? = null, f: () -> Unit = {}) = Surface(Modifier.fillMaxWidth().padding(vertical = 4.dp), MaterialTheme.shapes.medium, MaterialTheme.colorScheme.errorContainer) {
    Column(Modifier.padding(12.dp)) { Text(t); if (action != null) TextButton(f) { Text(action) } }
}
@Composable fun Page(content: LazyListScope.() -> Unit) = LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp, 8.dp, 16.dp, 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp), content = content)
@Composable fun Sheet(title: String, close: () -> Unit, content: @Composable ColumnScope.() -> Unit) = ModalBottomSheet(close, sheetState = rememberModalBottomSheetState(true)) {
    Column(Modifier.verticalScroll(rememberScrollState()).padding(20.dp, 0.dp, 20.dp, 32.dp).imePadding(), Arrangement.spacedBy(10.dp)) { Title(title); content() }
}
@Composable fun Entry(label: String, v: MutableState<String>, number: Boolean = false, password: Boolean = false, lines: Int = 1) = OutlinedTextField(v.value, { v.value = it }, Modifier.fillMaxWidth(), label = { Text(label) }, singleLine = lines == 1, minLines = lines,
    visualTransformation = if (password) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None, keyboardOptions = KeyboardOptions(keyboardType = if (password) KeyboardType.Password else if (number) KeyboardType.Decimal else KeyboardType.Text))
@Composable fun Choices(options: List<kotlin.Pair<String, String>>, now: String, pick: (String) -> Unit) = @OptIn(ExperimentalLayoutApi::class) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { options.forEach { (k, t) -> FilterChip(now == k, { pick(k) }, { Text(t) }, Modifier.heightIn(min = 48.dp)) } }

// ---------- Aanmelden ----------
@Composable fun Login(link: Core.Pair?, done: () -> Unit) {
    val r = LocalContext.current.repo
    val c = LocalContext.current
    val run = rememberRun()
    val url = rememberSaveable { mutableStateOf(link?.url ?: r.url) }
    val code = rememberSaveable { mutableStateOf(link?.code ?: "") }
    val name = rememberSaveable { mutableStateOf("") }
    val pass = remember { mutableStateOf("") }
    var byName by rememberSaveable { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    fun go() = run { busy = true; try { if (byName) r.signIn(url.value, name.value, pass.value) else r.pair(url.value, code.value); done() } finally { busy = false } }
    Column(Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState()).padding(24.dp), Arrangement.spacedBy(14.dp)) {
        Title("Leon Food Manager")
        Text("Open op de computer Instellingen en kies Telefoon koppelen.")
        Big("Koppelcode scannen", !busy) {
            GmsBarcodeScanning.getClient(c).startScan().addOnSuccessListener { b -> Core.pairLink(b.rawValue ?: "")?.let { url.value = it.url; code.value = it.code; byName = false; go() } ?: Toast.makeText(c, "Dit is geen koppelcode.", Toast.LENGTH_LONG).show() }
                .addOnFailureListener { Toast.makeText(c, "Scannen lukt hier niet. Typ adres en code over.", Toast.LENGTH_LONG).show() }
        }
        Entry("Adres van de server", url)
        if (byName) { Entry("Gebruikersnaam", name); Entry("Wachtwoord", pass, password = true) } else Entry("Koppelcode", code)
        Big(if (busy) "Bezig…" else if (byName) "Aanmelden" else "Koppelen", !busy) { go() }
        TextButton({ byName = !byName }) { Text(if (byName) "Liever met een koppelcode" else "Aanmelden met naam en wachtwoord") }
    }
}

// ---------- Vandaag ----------
@Composable fun TodayTab(w: JSONObject, cook: (String) -> Unit, go: (String) -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val date = Repo.today()
    val d = View.dinner(w, date)
    var swap by remember { mutableStateOf<String?>(null) }
    var quick by remember { mutableStateOf<List<JSONObject>?>(null) }
    Page {
        item { Title(day(date)) }
        if (!w.b("confirmed")) item { Notice("De dieetregels zijn nog niet bevestigd. Dit is een voorbeeld. Bevestig ze op de computer bij Instellingen.") }
        item {
            Block {
                if (d == null) { Text("Vandaag staat er geen gerecht gepland.", style = MaterialTheme.typography.titleLarge) }
                else {
                    Text(d.s("name"), style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                    val st = View.start(d)
                    Text(if (st != null) "Begin om $st, klaar in ${d.l("minutes")} minuten." else "${d.l("minutes")} minuten.")
                    Soft(d.a("shares").joinToString { it.s("name") + (if (it.l("pct") != 100L) " (${it.l("pct")}%)" else "") + (if (it.s("variant").isNotEmpty()) ": " + it.s("variant") else "") })
                    if (View.cooked(w, date, d.s("recipe_id"))) {
                        Text("Gekookt. Hoe was het?")
                        w.a("eaters").forEach { e ->
                            Column { Soft(e.s("name")); Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { listOf("lekker" to "Lekker", "prima" to "Prima", "nooit_meer" to "Nooit meer").forEach { (k, t) -> Plain(t) { run { r.act("Beoordeling ${d.s("name")}", "beoordelen", null, obj("eater_id" to e.s("id"), "recipe_id" to d.s("recipe_id"), "rating" to k)) } } } } }
                        }
                    } else {
                        Big("Begin met koken") { cook(date) }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Iets anders", Modifier.weight(1f)) { swap = date }; Plain("Gekookt", Modifier.weight(1f)) { run { r.act("${d.s("name")} gekookt", "gekookt", null, obj("date" to date, "recipe_id" to d.s("recipe_id"))) } } }
                    }
                }
                TextButton({ run { quick = r.list("/emergency") } }) { Text("Snel iets uit de kast") }
            }
        }
        val c = View.chosen(w)
        if (w.o("trip") != null) item { Block("Winkelronde loopt") { Text(w.o("trip")!!.o("store")!!.s("name")); Big("Naar de lijst") { go("lijst") } } }
        else if (c != null) item { Block("Boodschappen") { Text("${day(c.s("shop_date"))} bij ${c.s("store_name")}"); Price(c.l("checkout_cents")); Soft(w.o("plan")!!.o("advice")!!.s("reason")) } }
        tips(w)
    }
    swap?.let { SwapSheet(it) { swap = null } }
    quick?.let { l -> Sheet("Snel uit de kast", { quick = null }) { if (l.isEmpty()) Text("Er past nu niets bij de bevestigde voorraad en jullie regels."); l.forEach { x -> val rc = x.o("recipe")!!; Block(rc.s("name")) { Soft("${rc.l("total_minutes")} min" + x.strings("missing").let { if (it.isEmpty()) ", alles in huis" else ", mist: " + it.joinToString() }); rc.a("steps").forEachIndexed { n, st -> Text("${n + 1}. ${st.s("text")}") } } } } }
}

fun LazyListScope.tips(w: JSONObject) {
    val l = w.a("stock_tips")
    if (l.isNotEmpty()) item { TipsCard(l) }
}
@Composable fun TipsCard(l: List<JSONObject>) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    Block("Voorraadtips") {
        Soft("Heel goedkoop en lang houdbaar. Je hoeft niets te kopen.")
        l.forEach { t ->
            HorizontalDivider()
            Row(verticalAlignment = Alignment.CenterVertically) { Text("${t.l("count")}x ${t.s("name")}", Modifier.weight(1f), fontWeight = FontWeight.SemiBold); Price(t.l("total_cents")) }
            Text(t.s("why"), style = MaterialTheme.typography.bodyMedium)
            Soft("${t.s("store_name")}, ${t.s("place")}. Normaal ${eur(t.l("normal_cents"))} per stuk, nu ${eur(t.l("saving_cents"))} voordeel.")
            Plain("Op de lijst") { run { r.act("${t.s("name")} op de lijst", "voorraadtip", null, obj("product_id" to t.s("product_id"), "count" to t.l("count"))) } }
        }
    }
}

@Composable fun SwapSheet(date: String, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    var l by remember { mutableStateOf<List<JSONObject>?>(null) }
    var err by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(date) { try { l = r.list("/plan/options?date=$date") } catch (e: java.io.IOException) { err = e.message } }
    Sheet("Iets anders op " + day(date, "EEEE"), close) {
        if (err != null) Text("$err Wisselen van gerecht kan alleen met verbinding, omdat prijzen en regels opnieuw worden gecontroleerd.") else if (l == null) CircularProgressIndicator()
        if (l?.isEmpty() == true) Text("Er past geen ander gerecht binnen jullie regels.")
        l?.forEach { o ->
            Row(Modifier.fillMaxWidth().clickable { run { r.post("/plan/swap", obj("date" to date, "recipe_id" to o.s("recipe_id"))); r.sync(); close() } }.heightIn(min = 56.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) { Column(Modifier.weight(1f)) { Text(o.s("name"), fontWeight = FontWeight.SemiBold); Soft("${o.l("minutes")} min") }; Price(o.l("difference_cents"), true) }
        }
    }
}

// ---------- Week ----------
@Composable fun WeekTab(w: JSONObject) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    val s = View.chosen(w)
    var recipe by remember { mutableStateOf<String?>(null) }
    var swap by remember { mutableStateOf<String?>(null) }
    var why by remember { mutableStateOf<List<JSONObject>?>(null) }
    var move by remember { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(false) }
    val replan = { run { busy = true; try { r.post("/plans").s("job_id").let { id -> for (i in 0..120) { kotlinx.coroutines.delay(500); val j = r.get("/jobs/$id"); if (j.s("status") == "mislukt") throw java.io.IOException(j.s("error")); if (j.s("status") == "klaar") break } }; r.sync() } finally { busy = false } } }
    Page {
        if (s == null) { item { Title("Week") }; item { Block { Text("Er is nog geen weekplan. Het wordt vanzelf gemaakt op het ingestelde moment."); Big(if (busy) "Bezig…" else "Nu berekenen", !busy) { replan() } } }; return@Page }
        item { Title("Week vanaf " + day(w.o("plan")!!.s("shop_date"), "d MMMM")) }
        if (!w.isNull("proposal") && w.s("proposal") != w.o("plan")!!.s("id")) item { Notice("Er staat een nieuw voorstel klaar.", "Overnemen") { run { r.post("/plans/${w.s("proposal")}/accept"); r.sync() } } }
        item {
            Block {
                Row(verticalAlignment = Alignment.CenterVertically) { Text(s.s("store_name"), Modifier.weight(1f), style = MaterialTheme.typography.titleLarge); Price(s.l("checkout_cents")) }
                Text(w.o("plan")!!.o("advice")!!.s("reason"))
                if (s.strings("missing").isNotEmpty()) Notice("Geen prijs voor: " + s.strings("missing").joinToString())
                if (s.strings("stale").isNotEmpty()) Notice("Verouderde prijs voor ${s.strings("stale").size} artikelen.")
                s.strings("notes").forEach { Notice(it) }
                s.o("shortage")?.let { x -> val fix = x.s("solution"); Notice("Je komt ${eur(x.l("cents"))} tekort. " + fix.ifEmpty { "Verhoog het bedrag of sla een dag over." }, if (fix.isEmpty()) null else "Dit toepassen") { run { r.post("/plan/fix"); r.sync() } } }
                w.a("nutrition").forEach { n -> Soft("${n.s("name")}: " + listOf("kcal" to "kcal", "protein_g" to "g eiwit", "vegetables_g" to "g groente").mapNotNull { (k, t) -> val g = n.o(k)!!; g.ln("goal")?.let { "${g.ln("planned") ?: "onbekend"} van $it $t" } }.joinToString() + " gemiddeld per avond (schatting)") }
                w.o("month")?.let { Soft("Maandbudget: nog ${eur(it.l("left_cents"))}") }
                @OptIn(ExperimentalLayoutApi::class) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Plain("Waarom deze winkel?") { run { why = r.list("/plan/compare") } }
                    Plain("Navigatie") { w.a("stores").find { it.s("id") == s.s("store_id") }?.let { st -> navigate(c, st) } }
                    Plain("Delen") { run { val t = r.get("/plan/share").s("text"); c.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, t), "Week delen")) } }
                    Plain(if (busy) "Bezig…" else "Opnieuw berekenen") { if (!busy) replan() }
                }
            }
        }
        items(s.a("dinners"), key = { it.s("date") }) { d ->
            Block {
                Soft(day(d.s("date")) + (if (d.b("locked")) " · vastgezet" else "") + (if (d.b("from_stock")) " · uit voorraad" else ""))
                Text(d.s("name"), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                Soft("${d.l("minutes")} min · ${eur(d.l("cost_per_portion"))} per portie")
                @OptIn(ExperimentalLayoutApi::class) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Plain("Recept") { recipe = d.s("date") }; Plain("Iets anders") { swap = d.s("date") }; Plain("Verplaats") { move = d }
                    Plain(if (d.b("locked")) "Losmaken" else "Vastzetten") { run { r.post("/plan/lock", obj("date" to d.s("date"), "locked" to !d.b("locked"))); r.sync() } }
                }
            }
        }
        tips(w)
    }
    recipe?.let { d -> w.o("recipes")?.o(d)?.let { RecipeSheet(it) { recipe = null } } }
    swap?.let { SwapSheet(it) { swap = null } }
    move?.let { d -> Sheet("${d.s("name")} verplaatsen", { move = null }) { (0L..6L).map { LocalDate.parse(w.o("plan")!!.s("shop_date")).plusDays(it).toString() }.filter { it != d.s("date") }.forEach { to -> Plain(day(to) + (View.dinner(w, to)?.let { " (ruilt met ${it.s("name")})" } ?: ""), Modifier.fillMaxWidth()) { run { r.post("/plan/move", obj("from" to d.s("date"), "to" to to)); r.sync(); move = null } } } } }
    why?.let { l -> Sheet("Dezelfde lijst bij elke winkel", { why = null }) { l.forEach { x -> Block(x.s("store_name")) { Price(x.l("checkout_cents")); Text(if (x.b("comparable")) "Compleet en actueel." else "Doet niet mee: ${x.strings("missing").size} zonder prijs, ${x.l("stale")} verouderd."); Plain("Deze winkel kiezen") { run { r.post("/plan/store", obj("store_id" to x.s("store_id"))); r.sync(); why = null } } } } } }
}
fun navigate(c: android.content.Context, st: JSONObject) { val q = listOf(st.s("name"), st.s("address")).filter { it.isNotEmpty() }.joinToString(" "); runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("geo:0,0?q=" + Uri.encode(q)))) }.onFailure { c.getSystemService(android.content.ClipboardManager::class.java).setPrimaryClip(android.content.ClipData.newPlainText("Adres", q)); Toast.makeText(c, "Er is geen kaartenapp gevonden. Het adres is gekopieerd.", Toast.LENGTH_LONG).show() } }

@Composable fun RecipeSheet(x: JSONObject, close: () -> Unit) = Sheet(x.s("name"), close) {
    val n = x.o("per_portion")
    Soft("${x.l("total_minutes")} min" + (n?.ln("kcal")?.let { " · per portie ongeveer $it kcal en ${n.l("protein_g")} g eiwit (schatting)" } ?: ""))
    if (x.s("note").isNotEmpty()) Text(x.s("note"))
    x.a("ingredients").forEach { Text("${it.s("text")} ${it.s("name").lowercase(NL)}") }
    HorizontalDivider()
    x.a("steps").forEachIndexed { i, s -> Text("${i + 1}. ${s.s("text")}") }
}

// ---------- Lijst ----------
@Composable fun ListTab(w: JSONObject) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    val t = w.o("trip")
    var add by remember { mutableStateOf(false) }
    var detail by remember { mutableStateOf<String?>(null) }
    var finish by remember { mutableStateOf(false) }
    if (t == null) {
        val s = View.chosen(w)
        Page {
            item { Title("Boodschappen") }
            if (w.b("purchase_waiting")) item { Notice("De aankoop is bewaard en wordt verstuurd zodra er verbinding is.") }
            w.optJSONArray("adding")?.let { a -> item { Block("Wordt toegevoegd") { (0 until a.length()).forEach { Text(a.optString(it)) } } } }
            if (s != null) {
                item { Block { Text("${day(s.s("shop_date"))} bij ${s.s("store_name")}"); Price(s.l("checkout_cents")); Soft("Vertrek legt lijst, prijzen en acties vast. Daarna werkt alles ook zonder internet."); Big("Vertrek") { run { r.post("/trips", obj("plan_id" to w.o("plan")!!.s("id"))); r.sync() } }; Plain("Iets toevoegen", Modifier.fillMaxWidth()) { add = true } } }
                s.a("lines").groupBy { it.s("department") }.forEach { (k, l) -> item(key = k) { Block(k) { l.forEach { LineRow(it, it.l("count"), false) } } } }
            } else item { Block { Text("Er is nog geen lijst."); Plain("Iets toevoegen") { add = true } } }
            tips(w)
        }
    } else Column {
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(16.dp, 8.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            item { Title(t.o("store")!!.s("name")) }
            View.departments(t).forEach { k ->
                item(key = k) {
                    Block(k) {
                        t.a("items").filter { it.o("line")!!.s("department") == k }.forEach { i ->
                            val on = i.s("state") == "gepakt"
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Row(Modifier.weight(1f).heightIn(min = 60.dp).toggleable(on, role = Role.Checkbox) { run { r.act("${i.o("line")!!.s("name")} ${if (on) "terug" else "gepakt"}", if (on) "terugzetten" else "afvinken", i.s("id")) } }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) { Checkbox(on, null); Column(Modifier.weight(1f)) { LineRow(i.o("line")!!, i.l("count"), on, i.s("state") == "uitverkocht") } }
                                TextButton({ detail = i.s("id") }, Modifier.heightIn(min = 48.dp)) { Text("Anders") }
                            }
                        }
                    }
                }
            }
        }
        Surface(color = MaterialTheme.colorScheme.surfaceContainerLow, tonalElevation = 3.dp) {
            val sums = @Composable {
                Text("In de kar: ${eur(t.l("taken_cents"))}", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                Soft("Verwacht ${eur(t.l("expected_cents"))}" + (w.ln("budget_cents")?.let { if (t.l("taken_cents") > it) ", ${eur(t.l("taken_cents") - it)} boven budget" else ", budget ${eur(it)}" } ?: ""))
            }
            // Liggend is de hoogte schaars: alles op één regel, zodat de lijst zichtbaar blijft.
            if (LocalConfiguration.current.screenHeightDp < 480) Row(Modifier.padding(16.dp, 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) { Column(Modifier.weight(1f)) { sums() }; Plain("Toevoegen") { add = true }; Button({ finish = true }, Modifier.heightIn(min = 48.dp)) { Text("Afronden") } }
            else Column(Modifier.padding(16.dp, 10.dp), Arrangement.spacedBy(6.dp)) {
                sums()
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Toevoegen", Modifier.weight(1f)) { add = true }; Button({ finish = true }, Modifier.weight(1f).heightIn(min = 48.dp)) { Text("Afronden") } }
            }
        }
    }
    if (add) AddSheet { add = false }
    detail?.let { id -> t?.a("items")?.find { it.s("id") == id }?.let { ItemSheet(w, it) { detail = null } } }
    if (finish && t != null) {
        val got = t.a("items").filter { it.s("state") == "gepakt" }
        val paid = remember { mutableStateOf("") }
        Sheet("Aankoop afronden", { finish = false }) {
            Text("Alleen deze ${got.size} producten komen in de voorraad:")
            got.forEach { Text("${it.l("count")}x ${it.o("line")!!.s("name")}") }
            Entry("Betaald bedrag (mag leeg)", paid, true)
            Big("Afronden") { run { val p = if (paid.value.isBlank()) null else parseCents(paid.value) ?: throw IllegalArgumentException("Vul een bedrag in zoals 45,30."); r.act("Aankoop afronden", "aankoop", t.s("id"), obj("paid_cents" to p)); finish = false } }
        }
    }
}
@Composable private fun LineRow(l: JSONObject, n: Long, done: Boolean, out: Boolean = false) = Column(Modifier.padding(vertical = 4.dp)) {
    val big = LocalDensity.current.fontScale >= 1.3f
    val price = @Composable { if (l.s("quality") != "ontbreekt") Price(l.l("unit_cents") * n) }
    Row { Text("${n}x ${l.s("name")}", Modifier.weight(1f), textDecoration = if (done) TextDecoration.LineThrough else null); if (!big) price() }
    if (big) price()
    val extra = listOfNotNull(if (out) "Uitverkocht" else null, l.s("offer").ifEmpty { null }, when (l.s("quality")) { "dieet" -> "past niet meer bij de dieetregels"; "verouderd" -> "prijs verouderd"; "geschat" -> "prijs geschat"; "ontbreekt" -> "prijs onbekend"; else -> null }, l.a("uses").mapNotNull { it.s("label").ifEmpty { null } }.distinct().take(3).joinToString().ifEmpty { null })
    if (extra.isNotEmpty()) Soft(extra.joinToString(" · "))
}

@Composable fun ItemSheet(w: JSONObject, i: JSONObject, close: () -> Unit) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    val l = i.o("line")!!
    val n = remember { mutableStateOf(i.l("count").toString()) }
    var other by remember { mutableStateOf<JSONObject?>(null) }
    var alts by remember { mutableStateOf(w.o("substitutes")?.optJSONArray(l.s("key")).objects()) }
    LaunchedEffect(i.s("id")) { runCatching { alts = r.get("/trips/${w.o("trip")!!.s("id")}/items/${i.s("id")}/alternatives").a("alternatives") } }
    Sheet(l.s("name"), close) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { Box(Modifier.weight(1f)) { Entry("Aantal", n, true) }; Plain("Opslaan") { n.value.toLongOrNull()?.let { v -> run { r.act("Aantal ${l.s("name")}", "aantal", i.s("id"), obj("count" to v), i.l("version")); close() } } } }
        Plain("Barcode controleren", Modifier.fillMaxWidth()) {
            GmsBarcodeScanning.getClient(c).startScan().addOnSuccessListener { b -> run {
                val hit = try { r.list("/products/barcode/${Uri.encode(b.rawValue ?: "")}") } catch (e: ApiError) { if (e.code == 404) emptyList() else throw e }
                other = hit.firstOrNull()?.takeIf { hit.none { x -> x.s("id") == l.s("product_id") } }
                if (other == null) Toast.makeText(c, if (hit.isEmpty()) "Deze barcode is nog niet bekend. Controleer naam en inhoud zelf." else "Klopt: dit is de juiste verpakking.", Toast.LENGTH_LONG).show()
            } }.addOnFailureListener { Toast.makeText(c, "Scannen lukt hier niet. Controleer naam en inhoud zelf.", Toast.LENGTH_LONG).show() }
        }
        other?.let { o -> Notice("Let op: je hebt ${o.s("name")} in de hand, niet ${l.s("name")}.", "Deze nemen en opnieuw rekenen") { run { r.act("${l.s("name")} vervangen", "vervangen", i.s("id"), obj("product_id" to o.s("id"))); close() } } }
        Plain("Uitverkocht", Modifier.fillMaxWidth()) { run { r.act("${l.s("name")} uitverkocht", "uitverkocht", i.s("id")); if (alts.isEmpty()) close() } }
        Text("Vervangen door", fontWeight = FontWeight.SemiBold)
        if (alts.isEmpty()) Soft("Geen veilig alternatief met bekende prijs.")
        alts.forEach { a -> Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { run { r.act("${l.s("name")} vervangen", "vervangen", i.s("id"), obj("product_id" to a.s("product_id"))); close() } }, verticalAlignment = Alignment.CenterVertically) { Text("${a.l("count")}x ${a.s("name")}", Modifier.weight(1f)); Price(a.l("goods_cents") - a.l("discount_cents") + a.l("deposit_cents")) } }
    }
}

@Composable fun rememberSpeech(result: (String) -> Unit): () -> Unit {
    val c = LocalContext.current
    val now by rememberUpdatedState(result)
    val l = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { x -> if (x.resultCode == Activity.RESULT_OK) x.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let { now(it) } }
    return { runCatching { l.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM).putExtra(RecognizerIntent.EXTRA_LANGUAGE, "nl-NL").putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)) }.onFailure { Toast.makeText(c, "Spraak werkt niet op deze telefoon. Gebruik de knoppen.", Toast.LENGTH_LONG).show() } }
}

@Composable fun AddSheet(start: String = "", close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val t = remember { mutableStateOf(start) }
    var seen by remember { mutableStateOf<List<JSONObject>?>(null) }
    val mic = rememberSpeech { t.value = it; seen = null }
    Sheet("Iets toevoegen", close) {
        Entry("Bijvoorbeeld: 2 pakken melk en brood", t)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Inspreken", Modifier.weight(1f)) { mic() }; Plain("Controleren", Modifier.weight(1f)) { run { seen = r.post("/parse/speech", obj("text" to t.value)).a("items") } } }
        seen?.forEach { x -> Text("${x.s("name")}: " + (if (x.l("qty") > 0) "ongeveer ${x.l("qty") / 1000} g, ml of stuks" else "${x.l("packs")} pak")); if (x.s("unclear").isNotEmpty()) Notice(x.s("unclear")) }
        Big("Toevoegen", t.value.isNotBlank()) { run { r.act("${t.value} toevoegen", "toevoegen", null, obj("text" to t.value)); close() } }
    }
}
@Composable private fun SharedText(t: String, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val c = LocalContext.current
    var add by remember { mutableStateOf(false) }
    if (add) { AddSheet(t, close); return }
    Sheet("Gedeelde tekst", close) {
        Text(t.take(300))
        Big("Bewaar als recept") { run { val url = Regex("""https://\S+""").find(t)?.value; val x = r.post("/recipes/import", if (url != null) obj("url" to url) else obj("text" to t)); Toast.makeText(c, "${x.o("recipe")?.s("name")} staat als concept bij Recepten.", Toast.LENGTH_LONG).show(); close() } }
        Plain("Zet op de boodschappenlijst", Modifier.fillMaxWidth()) { add = true }
    }
}

// ---------- Voorraad ----------
@Composable fun StockTab(w: JSONObject) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val k by r.dao.watch("stock").collectAsStateWithLifecycle(null)
    val s = remember(k) { k?.let { JSONObject(it.json) } }
    val lots = s?.a("lots") ?: emptyList()
    var shelf by remember { mutableStateOf<List<JSONObject>?>(null) }
    var add by remember { mutableStateOf<JSONObject?>(null) }
    val photo = rememberPhoto { t -> run { shelf = r.post("/stock/shelf", obj("text" to t)).a("suggestions") } }
    Page {
        item { Title("Voorraad") }
        tips(w)
        val doubt = lots.filter { !it.o("lot")!!.b("certain") }
        if (doubt.isNotEmpty()) item { Block("Snelle controle") { Text("Is dit er nog?"); doubt.take(6).forEach { x -> val l = x.o("lot")!!; Text("${l.s("name")}, ${x.s("text")}", fontWeight = FontWeight.SemiBold); Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Klopt") { run { r.act("${l.s("name")} bevestigd", "partij", l.s("id"), obj("certain" to true)) } }; Plain("Op") { run { r.act("${l.s("name")} op", "partij", l.s("id"), obj("qty" to 0)) } } } } } }
        item { Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Foto van de kast", Modifier.weight(1f)) { photo() }; Plain("Toevoegen", Modifier.weight(1f)) { add = JSONObject() } } }
        if (lots.isEmpty()) item { Block { Text("Nog geen voorraad. Wat je koopt en afvinkt komt hier vanzelf.") } }
        lots.groupBy { it.o("lot")!!.s("location") }.forEach { (p, l) ->
            item(key = p) {
                Block(p.replaceFirstChar { it.uppercase(NL) }) {
                    l.forEach { x ->
                        val lot = x.o("lot")!!
                        Text(lot.s("name"), fontWeight = FontWeight.SemiBold)
                        Soft(x.s("text") + (if (!lot.b("certain")) " · niet zeker" else "") + (x.ln("days_left")?.let { if (it < 0) " · over datum" else if (it == 0L) " · vandaag op" else " · nog $it dagen" } ?: ""))
                        @OptIn(ExperimentalLayoutApi::class) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { listOf("op" to "Op", "bijna_op" to "Bijna op", "genoeg" to "Genoeg").forEach { (v, t) -> Plain(t) { run { r.act("${lot.s("name")}: $t", "voorraad", null, obj("group" to lot.s("group"), "level" to v)) } } } }
                        HorizontalDivider()
                    }
                }
            }
        }
    }
    shelf?.let { l -> Sheet("Op de foto herkend", { shelf = null }) { if (l.isEmpty()) Text("Niets herkend. Zorg dat de namen op de verpakking leesbaar zijn."); Soft("Niets wordt bewaard voordat jij het bevestigt."); l.forEach { x -> Row(verticalAlignment = Alignment.CenterVertically) { Text(x.s("name"), Modifier.weight(1f)); Plain("Klopt") { add = x } } } } }
    add?.let { x -> LotSheet(s?.a("groups") ?: emptyList(), x) { add = null } }
}
@Composable private fun LotSheet(groups: List<JSONObject>, x: JSONObject, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val q = remember { mutableStateOf(x.s("name")) }
    var g by remember { mutableStateOf(groups.find { it.s("slug") == x.s("group") }) }
    val n = remember { mutableStateOf("") }
    val until = remember { mutableStateOf("") }
    var place by remember { mutableStateOf("voorraadkast") }
    Sheet("Voorraad toevoegen", close) {
        Entry("Product zoeken", q)
        if (g == null) groups.filter { q.value.isNotBlank() && it.s("name").contains(q.value, true) }.take(6).forEach { x2 -> Plain(x2.s("name"), Modifier.fillMaxWidth()) { g = x2; q.value = x2.s("name") } }
        g?.let { p ->
            Text("Gekozen: ${p.s("name")}")
            Entry("Hoeveelheid in " + when (p.s("unit")) { "g" -> "gram"; "ml" -> "milliliter"; else -> "stuks" }, n, true)
            Choices(listOf("voorraadkast" to "Voorraadkast", "koelkast" to "Koelkast", "vriezer" to "Vriezer"), place) { place = it }
            Entry("Houdbaar tot, dd-mm-jjjj (mag leeg)", until)
            Big("Bewaren") { run {
                val v = n.value.replace(',', '.').toDoubleOrNull()?.takeIf { it > 0 } ?: throw IllegalArgumentException("Vul een hoeveelheid in.")
                val d = if (until.value.isBlank()) null else runCatching { LocalDate.parse(until.value.trim(), DateTimeFormatter.ofPattern("d-M-yyyy")).toString() }.getOrElse { throw IllegalArgumentException("Vul de datum in als dd-mm-jjjj.") }
                r.act("${p.s("name")} toevoegen", "partij_toevoegen", null, obj("group" to p.s("slug"), "name" to p.s("name"), "qty" to Math.round(v * 1000), "unit" to p.s("unit"), "location" to place, "expires" to d, "certain" to true)); close()
            } }
            TextButton({ g = null }) { Text("Ander product") }
        }
    }
}

/** Maakt een foto met de camera-app, leest de tekst op de telefoon en wist de foto direct. */
@Composable fun rememberPhoto(result: (String) -> Unit): () -> Unit {
    val c = LocalContext.current
    val now by rememberUpdatedState(result)
    val f = remember { File(File(c.cacheDir, "deel").apply { mkdirs() }, "foto.jpg") }
    val read: (Uri) -> Unit = { u ->
        runCatching { InputImage.fromFilePath(c, u) }.onSuccess { im ->
            TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS).process(im).addOnSuccessListener { t -> now(Rows.join(t.textBlocks.flatMap { it.lines }.mapNotNull { l -> l.boundingBox?.let { b -> Rows.Piece(b.left, b.top, b.bottom, l.text) } })) }
                .addOnFailureListener { Toast.makeText(c, "De foto kon niet worden gelezen.", Toast.LENGTH_LONG).show() }.addOnCompleteListener { f.delete() }
        }.onFailure { f.delete(); Toast.makeText(c, "De foto kon niet worden geopend.", Toast.LENGTH_LONG).show() }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { u -> if (u != null) read(u) }
    val shot = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { ok -> if (ok) read(Uri.fromFile(f)) else f.delete() }
    var ask by remember { mutableStateOf(false) }
    if (ask) AlertDialog({ ask = false }, { TextButton({ ask = false; runCatching { shot.launch(FileProvider.getUriForFile(c, "nl.leon.food.files", f)) }.onFailure { Toast.makeText(c, "Geen camera beschikbaar. Kies een bestaande foto.", Toast.LENGTH_LONG).show() } }) { Text("Foto maken") } },
        dismissButton = { TextButton({ ask = false; pick.launch(androidx.activity.result.PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }) { Text("Foto kiezen") } }, title = { Text("Tekst van een foto lezen") }, text = { Text("Het lezen gebeurt op je telefoon. De gemaakte foto wordt daarna gewist.") })
    return { ask = true }
}

// ---------- Meer ----------
@Composable fun MoreTab(w: JSONObject?) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    var sheet by remember { mutableStateOf("") }
    var up by remember { mutableStateOf<JSONObject?>(null) }
    var text by remember { mutableStateOf("") }
    val bon = rememberPhoto { text = it; sheet = "bon" }
    val folder = rememberPhoto { text = it; sheet = "folder" }
    Page {
        item { Title("Meer") }
        item { Block("Invoeren") {
            Plain("Kassabon fotograferen", Modifier.fillMaxWidth()) { bon() }
            Plain("Folder fotograferen", Modifier.fillMaxWidth()) { folder() }
            Plain("Vaste producten", Modifier.fillMaxWidth()) { sheet = "vast" }
            Plain("Product scannen of invoeren", Modifier.fillMaxWidth()) { sheet = "product" }
            Plain("Idee voorstellen", Modifier.fillMaxWidth()) { sheet = "idee" }
        } }
        item { Block("Alles regelen") { Soft("Recepten, winkels, prijzen en instellingen staan in de webversie. Die past zich aan je scherm aan."); Plain("Webversie openen", Modifier.fillMaxWidth()) { runCatching { c.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(r.url))) } } } }
        item { Block("Deze app") {
            Text("Aangemeld als ${r.name()}. Meldingen ${if (r.notifies()) "aan" else "uit"}.")
            Soft("Versie ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            Plain("Zoek naar update", Modifier.fillMaxWidth()) { run { up = r.update(); if (up == null) Toast.makeText(c, "Je hebt de nieuwste versie.", Toast.LENGTH_LONG).show() } }
            up?.let { u -> Big("Versie ${u.s("versionName")} installeren") { run { val f = r.download(u); c.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(FileProvider.getUriForFile(c, "nl.leon.food.files", f), "application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)) } } }
            Plain("Afmelden", Modifier.fillMaxWidth()) { sheet = "afmelden" }
        } }
    }
    when (sheet) {
        "bon" -> ReceiptSheet(text) { sheet = "" }
        "folder" -> FolderSheet(text) { sheet = "" }
        "vast" -> FavSheet(w) { sheet = "" }
        "product" -> ProductSheet(w) { sheet = "" }
        "idee" -> { val t = remember { mutableStateOf("") }; Sheet("Idee voorstellen", { sheet = "" }) { Entry("Wat lijkt je lekker?", t); Soft("Een idee is geen taak. De ander kan het overnemen of laten liggen."); Big("Versturen", t.value.isNotBlank()) { run { r.put("/docs/suggestie/${java.util.UUID.randomUUID()}", obj("data" to obj("text" to t.value))); sheet = "" } } } }
        "afmelden" -> Sheet("Afmelden", { sheet = "" }) { val out by r.dao.watchOut().collectAsStateWithLifecycle(emptyList()); val n = out.count { it.state == "wacht" }; Text(if (n > 0) "Er wachten nog $n wijzigingen. Die blijven bewaard en worden verstuurd als je je met hetzelfde account weer aanmeldt." else "Je kunt daarna opnieuw koppelen."); Big("Afmelden") { run { r.logout() } } }
    }
}
@Composable private fun ReceiptSheet(start: String, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val t = remember { mutableStateOf(start) }
    var v by remember { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(Unit) { run { v = r.post("/receipts", obj("text" to t.value)) } }
    Sheet("Kassabon", close) {
        v?.let { x ->
            val rc = x.o("receipt")!!
            Text(if (rc.isNull("total")) "Het totaal is niet gelezen. Verbeter de tekst hieronder." else "Totaal ${eur(rc.l("total"))}" + if (rc.b("matches_total")) ", de regels kloppen." else ", maar de regels tellen anders op.")
            if (x.b("already_used")) Notice("Deze bon is al gebruikt en telt niet nog eens.")
            rc.a("lines").filter { it.s("uncertain").isNotEmpty() }.forEach { Notice("${it.s("name")}: ${it.s("uncertain")}") }
            x.a("comparison").filter { it.isNull("difference_cents") || it.l("difference_cents") != 0L }.forEach { Text("${it.s("name")}: " + if (it.isNull("difference_cents")) "niet op de bon gevonden" else "${eur(it.l("difference_cents"))} verschil") }
            if (!x.b("already_used") && !rc.isNull("total")) Big("Klopt, bewaren") { run { r.post("/receipts", obj("text" to t.value, "confirm" to true)); r.sync(); close() } }
        }
        Entry("Gelezen tekst", t, lines = 6)
        Plain("Opnieuw lezen") { run { v = r.post("/receipts", obj("text" to t.value)) } }
    }
}
@Composable private fun FolderSheet(start: String, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    val t = remember { mutableStateOf(start) }
    var l by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    val saved = remember { mutableStateListOf<Int>() }
    LaunchedEffect(Unit) { run { l = r.post("/parse/folder", obj("text" to t.value)).a("offers") } }
    Sheet("Folder", close) {
        Soft("Niets telt mee voordat jij het hebt bevestigd.")
        l.forEachIndexed { i, o ->
            Block("${o.s("chain").ifEmpty { "Winkel onbekend" }}: ${o.s("product")}") {
                Text(o.s("text")); Text("Van ${o.s("valid_from").ifEmpty { "?" }} t/m ${o.s("valid_to").ifEmpty { "?" }}" + if (o.b("needs_card")) ", klantenkaart" else "")
                o.strings("unclear").forEach { Notice(it) }
                val ok = o.o("kind") != null && o.a("products").isNotEmpty() && o.s("valid_from").isNotEmpty() && o.s("valid_to").isNotEmpty() && o.s("chain").isNotEmpty()
                if (i in saved) Text("Bewaard.") else if (ok) Plain("Klopt, gebruiken") { run { val id = java.util.UUID.randomUUID().toString(); r.put("/docs/actie/$id", obj("data" to obj("id" to id, "chain" to o.s("chain"), "product_ids" to org.json.JSONArray(o.a("products").map { it.s("id") }), "kind" to o.o("kind"), "valid_from" to o.s("valid_from"), "valid_to" to o.s("valid_to"), "needs_card" to o.b("needs_card"), "confirmed" to true))); saved.add(i) } } else Soft("Vul dit aan in de tekst of in de webversie.")
            }
        }
        Entry("Gelezen tekst", t, lines = 6)
        Plain("Opnieuw lezen") { run { saved.clear(); l = r.post("/parse/folder", obj("text" to t.value)).a("offers") } }
    }
}
@Composable private fun FavSheet(w: JSONObject?, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    var l by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    val t = remember { mutableStateOf("") }
    var d by remember { mutableStateOf<JSONObject?>(null) }
    var who by remember { mutableStateOf("") }
    suspend fun load() { l = r.list("/docs/favoriet") }
    val mic = rememberSpeech { t.value = it }
    LaunchedEffect(Unit) { run { load() } }
    val modes = listOf("always" to "Elke week", "low_stock" to "Bijna op", "offer_only" to "Alleen aanbieding", "occasional" to "Af en toe")
    Sheet("Vaste producten", close) {
        l.forEach { x -> val f = x.o("data")!!; Text(f.s("name"), fontWeight = FontWeight.SemiBold); Soft("${f.l("packs")}x"); Choices(modes, f.s("mode")) { m -> run { f.put("mode", m); r.put("/docs/favoriet/${f.s("id")}", obj("data" to f, "base_version" to x.l("version"))); load(); r.sync() } }; HorizontalDivider() }
        Entry("Bijvoorbeeld: alleen naturel chips onder twee euro", t)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Inspreken") { mic() }; Plain("Lezen") { run { d = r.post("/parse/rule", obj("text" to t.value)).o("draft") } } }
        d?.let { x ->
            Block("Klopt dit?") {
                Text("${x.l("packs")}x ${x.s("name")}, " + (modes.find { it.first == x.s("mode") }?.second ?: "").lowercase(NL) + (x.o("max_price")?.let { ", ${if (it.b("strict")) "onder" else "hoogstens"} ${eur(it.l("cents"))} per ${when (it.s("per")) { "kg" -> "kilo"; "liter" -> "liter"; else -> "verpakking" }}" } ?: "") + (if (x.s("flavour").isNotEmpty()) ", ${x.s("flavour")}" else ""))
                x.strings("unclear").forEach { Notice(it) }
                Choices(listOf("" to "Iedereen") + (w?.a("eaters")?.map { it.s("id") to it.s("name") } ?: emptyList()), who) { who = it }
                if (x.s("group").isNotEmpty()) Big("Bewaren") { run { val id = java.util.UUID.randomUUID().toString(); r.put("/docs/favoriet/$id", obj("data" to obj("id" to id, "group" to x.s("group"), "name" to x.s("name"), "packs" to x.l("packs"), "mode" to x.s("mode"), "max_price" to x.o("max_price"), "max_stock" to x.ln("max_stock"), "min_stock" to x.l("min_stock"), "eater" to who.ifEmpty { null }, "variants" to org.json.JSONArray().apply { if (x.s("flavour").isNotEmpty()) put(obj("flavour" to x.s("flavour"))) }))); d = null; t.value = ""; load(); r.sync() } }
            }
        }
    }
}
@Composable private fun ProductSheet(w: JSONObject?, close: () -> Unit) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    val ean = remember { mutableStateOf("") }
    val name = remember { mutableStateOf("") }
    val size = remember { mutableStateOf("") }
    val price = remember { mutableStateOf("") }
    val q = remember { mutableStateOf("") }
    var group by remember { mutableStateOf<JSONObject?>(null) }
    var hits by remember { mutableStateOf<List<JSONObject>>(emptyList()) }
    var chain by remember { mutableStateOf(w?.a("stores")?.firstOrNull()?.s("chain") ?: "") }
    var unit by remember { mutableStateOf("g") }
    var known by remember { mutableStateOf<List<JSONObject>?>(null) }
    fun look() = run { known = try { r.list("/products/barcode/${Uri.encode(ean.value)}") } catch (e: ApiError) { if (e.code == 404) emptyList() else throw e } }
    Sheet("Product", close) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) { Box(Modifier.weight(1f)) { Entry("Barcode", ean, true) }; Plain("Scan") { GmsBarcodeScanning.getClient(c).startScan().addOnSuccessListener { ean.value = it.rawValue ?: ""; look() }.addOnFailureListener { Toast.makeText(c, "Scannen lukt hier niet. Typ de cijfers over.", Toast.LENGTH_LONG).show() } } }
        Plain("Zoeken") { look() }
        known?.forEach { Block(it.s("name")) { Text(it.s("chain")); Price(it.ln("price_cents")) } }
        if (known?.isEmpty() == true) Text("Nog niet bekend. Vul het één keer in.")
        Choices(w?.a("stores")?.map { it.s("chain") to it.s("name") }?.distinctBy { it.first } ?: emptyList(), chain) { chain = it }
        Entry("Naam op de verpakking", name)
        Entry("Soort, bijvoorbeeld melk", q)
        Plain("Soort zoeken") { run { hits = r.get("/products?q=" + Uri.encode(q.value)).a("groups") } }
        hits.forEach { h -> FilterChip(group?.s("slug") == h.s("slug"), { group = h }, { Text(h.s("name")) }) }
        Entry("Inhoud", size, true)
        Choices(listOf("g" to "gram", "ml" to "milliliter", "piece" to "stuks"), unit) { unit = it }
        Entry("Prijs", price, true)
        Soft("Allergenen blijven onbekend tot je ze in de webversie van het etiket overneemt. Onbekend wordt nooit gebruikt voor iemand met een allergie.")
        Big("Bewaren") { run {
            val g = group ?: throw IllegalArgumentException("Kies een soort.")
            val n = size.value.replace(',', '.').toDoubleOrNull() ?: throw IllegalArgumentException("Vul de inhoud in.")
            r.put("/products/${java.util.UUID.randomUUID()}", obj("chain" to chain, "group" to g.s("slug"), "name" to name.value, "size" to Math.round(n * 1000), "unit" to unit, "ean" to ean.value.ifBlank { null }, "price_cents" to (parseCents(price.value) ?: throw IllegalArgumentException("Vul een prijs in zoals 1,49.")))); Toast.makeText(c, "Bewaard.", Toast.LENGTH_SHORT).show(); close()
        } }
    }
}
