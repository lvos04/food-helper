@file:OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class, androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package nl.leon.food

import android.speech.tts.TextToSpeech
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.util.Locale

/** Eén stap tegelijk, scherm aan, grote knoppen. Werkt volledig zonder verbinding. */
@Composable fun CookScreen(date: String, x: JSONObject, close: () -> Unit) {
    val c = LocalContext.current
    val r = c.repo
    val run = rememberRun()
    val steps = x.a("steps")
    var i by rememberSaveable(date, x.s("id")) { mutableIntStateOf(-1) }
    LaunchedEffect(date, x.s("id")) { r.dao.cache("kook")?.let { k -> JSONObject(k.json).let { if (i == -1 && it.s("date") == date && it.s("id") == x.s("id")) i = it.l("step").toInt().coerceIn(-1, steps.size) } } }
    val step: (Int) -> Unit = { n -> i = n.coerceIn(-1, steps.size); run { r.dao.store(Cache("kook", obj("date" to date, "id" to x.s("id"), "step" to i).toString(), System.currentTimeMillis())) } }
    val timers by r.dao.watchTimers().collectAsStateWithLifecycle(emptyList())
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(timers.size) { while (timers.isNotEmpty()) { now = System.currentTimeMillis(); delay(500) } }
    var help by remember { mutableStateOf(false) }
    var ask by remember { mutableStateOf(false) }

    val view = LocalView.current
    DisposableEffect(Unit) { view.keepScreenOn = true; onDispose { view.keepScreenOn = false } }
    val tts = remember { mutableStateOf<TextToSpeech?>(null) }
    DisposableEffect(Unit) { var t: TextToSpeech? = null; t = TextToSpeech(c) { ok -> if (ok == TextToSpeech.SUCCESS) { t?.language = Locale.forLanguageTag("nl-NL"); tts.value = t } }; onDispose { t.shutdown() } }
    val read = { val t = if (i in steps.indices) steps[i].s("text") else x.a("ingredients").joinToString { it.s("text") + " " + it.s("name") }; tts.value?.speak(t, TextToSpeech.QUEUE_FLUSH, null, "stap"); Unit }
    // Zonder toestemming is een timer op Android 13 en hoger stil; vraag die dus bij de eerste timer.
    val allow = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    fun timer(min: Long, label: String) = run {
        if (android.os.Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(c, android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED) allow.launch(android.Manifest.permission.POST_NOTIFICATIONS)
        val t = CookTimer(label = label, endsAt = System.currentTimeMillis() + min * 60_000); Alarms.timer(c, t.copy(id = r.dao.addTimer(t))) }
    val mic = rememberSpeech { t ->
        when (Core.command(t)) {
            Core.Say.NEXT -> step(i + 1); Core.Say.BACK -> step(i - 1); Core.Say.REPEAT -> read()
            Core.Say.TIMER -> if (i in steps.indices) timer(steps[i].l("minutes"), "Stap ${i + 1} van ${x.s("name")}")
            Core.Say.STOP -> tts.value?.stop(); Core.Say.NONE -> android.widget.Toast.makeText(c, "Zeg volgende, vorige, herhaal of timer.", android.widget.Toast.LENGTH_LONG).show()
        }
    }
    BackHandler { close() }
    Column(Modifier.fillMaxSize().safeDrawingPadding().padding(16.dp), Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) { Text(x.s("name"), Modifier.weight(1f), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold); TextButton(close) { Text("Sluiten") } }
        timers.forEach { t ->
            val left = t.endsAt - now
            Surface(Modifier.fillMaxWidth(), MaterialTheme.shapes.medium, if (left <= 0) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.primaryContainer) {
                Row(Modifier.padding(12.dp, 4.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) { Text(if (left <= 0) "Klaar" else Core.clock(left), style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold); Text(t.label, Modifier.weight(1f)); TextButton({ run { r.dao.dropTimer(t.id); Alarms.cancelTimer(c, t.id); NotificationManagerCompat.from(c).cancel("timer:${t.id}".hashCode()) } }) { Text("Weg") } }
            }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).semantics { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(12.dp)) {
            when {
                i < 0 -> { Text("Klaarleggen", style = MaterialTheme.typography.headlineSmall); x.a("ingredients").forEach { Text("${it.s("text")} ${it.s("name").lowercase()}", style = MaterialTheme.typography.titleLarge) }; if (x.strings("tools").isNotEmpty()) Text("Nodig: " + x.strings("tools").joinToString()) }
                i >= steps.size -> { Text("Eet smakelijk!", style = MaterialTheme.typography.headlineMedium); Big("Gekookt, voorraad bijwerken") { run { r.act("${x.s("name")} gekookt", "gekookt", null, obj("date" to date, "recipe_id" to x.s("id"))); r.dao.store(Cache("kook", "{}", 0)); close() } } }
                else -> {
                    val s = steps[i]
                    Text("Stap ${i + 1} van ${steps.size}" + when (s.s("kind")) { "prep" -> " · voorbereiden"; "parallel" -> " · loopt mee met de volgende stap"; else -> "" }, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(s.s("text"), style = MaterialTheme.typography.headlineSmall)
                    if (s.l("minutes") > 0) Plain("Timer van ${s.l("minutes")} minuten") { timer(s.l("minutes"), "Stap ${i + 1} van ${x.s("name")}") }
                }
            }
        }
        @OptIn(ExperimentalLayoutApi::class) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { Plain("Voorlezen") { read() }; Plain("Spreek") { mic() }; Plain("Eigen timer") { ask = true }; Plain("Er gaat iets mis") { help = true } }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedButton({ step(i - 1) }, Modifier.weight(1f).heightIn(min = 72.dp), i >= 0) { Text("Vorige", style = MaterialTheme.typography.titleMedium) }
            Button({ step(i + 1) }, Modifier.weight(1f).heightIn(min = 72.dp), i < steps.size) { Text(if (i < 0) "Beginnen" else if (i == steps.size - 1) "Klaar" else "Volgende", style = MaterialTheme.typography.titleMedium) }
        }
    }
    if (ask) { val m = remember { mutableStateOf("") }; val l = remember { mutableStateOf("") }; Sheet("Eigen timer", { ask = false }) { Entry("Minuten", m, true); Entry("Waarvoor?", l); Big("Starten", (m.value.toLongOrNull() ?: 0) in 1..1440) { timer(m.value.toLong(), l.value.ifBlank { "Timer" }); ask = false } } }
    if (help) HelpSheet(x, i) { help = false }
}

@Composable private fun HelpSheet(x: JSONObject, step: Int, close: () -> Unit) {
    val r = LocalContext.current.repo
    val run = rememberRun()
    var v by remember { mutableStateOf<JSONObject?>(null) }
    var now by remember { mutableStateOf("") }
    // Zonder verbinding is er een vaste korte raad; die gaat nooit over eigen voorraad of allergieën.
    val local = mapOf("aangebrand" to "Haal de pan van het vuur, roer niet en schep het bovenste deel over.", "te_zout" to "Verdun met water of ongezouten vocht.", "te_pittig" to "Serveer met extra rijst, brood of komkommer.", "te_dun" to "Laat zonder deksel zacht doorkoken.", "te_droog" to "Voeg steeds een halve kop warm water toe.", "niet_gaar" to "Laat afgedekt op laag vuur doorgaren. Kip en gehakt moeten helemaal gaar zijn.", "ontbreekt" to "Laat het weg als het geen hoofdingrediënt is. Controleer bij vervangen altijd de allergieën.")
    Sheet("Wat gaat er mis?", close) {
        Choices(listOf("aangebrand" to "Aangebrand", "te_zout" to "Te zout", "te_pittig" to "Te pittig", "te_dun" to "Te dun", "te_droog" to "Te droog", "niet_gaar" to "Niet gaar", "ontbreekt" to "Er ontbreekt iets"), now) { k -> now = k; v = null; run { v = try { r.post("/cook-help", obj("recipe_id" to x.s("id"), "step" to step.coerceAtLeast(0), "problem" to k)) } catch (e: java.io.IOException) { obj("fix" to org.json.JSONArray(listOf(local[k]))) } } }
        v?.let { a -> a.strings("fix").forEach { Text("• $it", style = MaterialTheme.typography.titleMedium) }; a.o("emergency")?.let { Text("Lukt het niet? Met wat er in huis is kan ${it.s("name")} in ${it.l("minutes")} minuten.") } }
    }
}
