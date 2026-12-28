package nl.leon.food

import android.content.Context
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Losse stappen; scripts/telefoonproef.sh draait ze in volgorde, elk in een nieuw proces. */
@RunWith(AndroidJUnit4::class)
class PhoneTest {
    @get:Rule val ui = createEmptyComposeRule()
    private val c: Context = InstrumentationRegistry.getInstrumentation().targetContext
    private val r get() = c.repo
    private fun open(f: () -> Unit) = ActivityScenario.launch(MainActivity::class.java).use { f() }
    /** Wacht op tekst. Lukt dat niet, dan staat in de fout wat er wel op het scherm stond. */
    private fun see(t: String) = try {
        ui.waitUntil(20_000) { ui.onAllNodes(hasText(t, substring = true)).fetchSemanticsNodes().isNotEmpty() }
    } catch (e: ComposeTimeoutException) {
        val seen = ui.onAllNodes(SemanticsMatcher.keyIsDefined(androidx.compose.ui.semantics.SemanticsProperties.Text)).fetchSemanticsNodes().flatMap { it.config[androidx.compose.ui.semantics.SemanticsProperties.Text] }.joinToString(" | ") { it.text }
        InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()?.let { b -> java.io.File(c.getExternalFilesDir(null), "gemist.png").outputStream().use { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) } }
        throw AssertionError("'$t' niet gezien; wel: $seen; ronde: ${runBlocking { r.now()?.o("trip")?.s("id") }}", e)
    }
    private fun tab(t: String) = ui.onNode(hasText(t) and hasClickAction() and SemanticsMatcher.keyIsDefined(androidx.compose.ui.semantics.SemanticsProperties.Selected)).performClick()

    @Test fun aanmelden() {
        open {
            see("Koppelcode scannen")
            ui.onNodeWithText("Aanmelden met naam en wachtwoord").performScrollTo().performClick()
            ui.onNodeWithText("Adres van de server").performScrollTo().performTextReplacement("10.0.2.2:8080")
            ui.onNodeWithText("Gebruikersnaam").performScrollTo().performTextReplacement("Leon")
            ui.onNodeWithText("Wachtwoord").performScrollTo().performTextReplacement("proefwachtwoord")
            ui.onNodeWithText("Aanmelden").performScrollTo().performClick()
            see("Boodschappen")
        }
        val raw = c.getSharedPreferences("food", 0).all.toString()
        assertFalse("wachtwoord mag niet op de telefoon staan", raw.contains("proefwachtwoord"))
    }

    @Test fun schermen() {
        open {
            see("Boodschappen")
            tab("Week"); see("Waarom deze winkel?")
            ui.onAllNodesWithText("Recept").onFirst().performScrollTo().performClick(); see("kcal")
        }
        open {
            tab("Lijst"); see("Vertrek")
            ui.waitForIdle(); ui.onNodeWithText("Vertrek").performScrollTo().performClick(); see("In de kar")
            tab("Voorraad"); see("Foto van de kast")
            tab("Meer"); see("Kassabon fotograferen")
        }
        runBlocking { val w = r.now()!!; assertNotNull(w.o("trip")); assertTrue(w.o("recipes")!!.length() > 0) }
    }

    /** F073, F074, F079: twee timers en de huidige stap overleven draaien en een nieuw proces; de knoppen blijven altijd bruikbaar. */
    @Test fun koken() {
        val w = runBlocking { r.now()!! }
        val date = w.o("recipes")!!.keys().asSequence().sorted().first()
        val x = w.o("recipes")!!.o(date)!!
        runBlocking { r.dao.timers().forEach { r.dao.dropTimer(it.id) } }
        ActivityScenario.launch(CookTestActivity::class.java).use { sc ->
            sc.onActivity { it.show(date, x) }
            see("Klaarleggen"); ui.onNodeWithText("Beginnen").performClick()
            see("Stap 1 van")
            repeat(2) { n -> ui.onNodeWithText("Eigen timer").performClick(); ui.onNodeWithText("Minuten").performTextInput("${20 + n}"); // Het paneel schuift nog door het toetsenbord; een tik op coördinaten kan er dan naast vallen.
                ui.onNodeWithText("Starten").performSemanticsAction(SemanticsActions.OnClick); ui.waitUntil(10_000) { runBlocking { r.dao.timers().size } == n + 1 } }
            ui.onNodeWithText("Volgende").performClick(); see("Stap 2 van"); Thread.sleep(1500)
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()?.let { b -> java.io.File(c.getExternalFilesDir(null), "koken.png").outputStream().use { b.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) } }
            val ends = runBlocking { r.dao.timers().map { it.endsAt } }
            sc.onActivity { it.requestedOrientation = android.content.pm.ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
            see("Stap 2 van")
            assertEquals(ends, runBlocking { r.dao.timers().map { it.endsAt } })
            sc.onActivity { it.requestedOrientation = android.content.pm.ActivityInfo.SCREEN_ORIENTATION_PORTRAIT }
        }
        ActivityScenario.launch(CookTestActivity::class.java).use { sc -> sc.onActivity { it.show(date, x) }; see("Stap 2 van") }
        runBlocking { r.dao.timers().forEach { r.dao.dropTimer(it.id) } }
    }

    /** Het scherm volgt de database met een paar milliseconden vertraging. */
    private fun ticked() = ui.waitUntil(10_000) { ui.onAllNodes(isToggleable() and isOn()).fetchSemanticsNodes().size == 1 }
    private fun waiting() = runBlocking { r.dao.out().filter { it.state == "wacht" } }

    @Test fun offlineAfvinken() {
        open {
            tab("Lijst"); see("In de kar: €0,00")
            ui.onAllNodes(isToggleable()).onFirst().performClick()
            ui.waitUntil(10_000) { waiting().size == 1 }
            ticked()
            see("wachten")
        }
        runBlocking { r.dao.addTimer(CookTimer(label = "Rijst", endsAt = System.currentTimeMillis() + 3_600_000)) }
        assertTrue("moet echt offline zijn", runCatching { runBlocking { r.get("/me") } }.isFailure)
    }

    @Test fun naUpdateAllesBewaard() {
        // Uit het geïnstalleerde pakket lezen; een constante uit het testpakket zegt niets over de update.
        assertEquals(2L, androidx.core.content.pm.PackageInfoCompat.getLongVersionCode(c.packageManager.getPackageInfo(c.packageName, 0)))
        assertTrue(r.loggedIn())
        assertEquals(1, waiting().size)
        runBlocking { assertEquals("Rijst", r.dao.timers().single().label) }
        open { tab("Lijst"); see("In de kar"); ticked() }
    }

    @Test fun synchroniseren() = runBlocking {
        val end = System.currentTimeMillis() + 60_000
        while (waiting().isNotEmpty() && System.currentTimeMillis() < end) { runCatching { r.sync() }; Thread.sleep(1000) }
        r.sync()
        val s = r.screen.first { it.week != null }
        assertEquals("niets mag blijven wachten", 0, s.out.size)
        val t = s.week!!.o("trip")!!
        assertEquals(1, t.a("items").count { it.s("state") == "gepakt" })
        assertTrue(t.a("items").any { it.o("line")!!.s("name").contains("brood", true) })
        assertEquals("bedrag op telefoon gelijk aan server", r.get("/week").o("trip")!!.l("taken_cents"), t.l("taken_cents"))
    }
}
