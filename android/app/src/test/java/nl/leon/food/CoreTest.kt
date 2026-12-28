package nl.leon.food

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class CoreTest {
    @Test fun f092_zelfdeMandbedragAlsDeServer() {
        val v = JSONArray(javaClass.getResource("/mand.json")!!.readText()).objects()
        assertTrue(v.size >= 60)
        v.forEachIndexed { i, c ->
            val rows = c.a("items").map { Basket.Row(it.s("product_id"), it.l("unit_cents"), it.l("deposit_each"), it.l("count")) }
            assertEquals("voorbeeld $i", c.l("total"), Basket.total(rows, c.a("offers")))
        }
    }

    private fun week() = JSONObject("""{"plan":null,"stock_tips":[{"product_id":"p9","name":"Penne","count":4}],"substitutes":{"k1":[{"key":"k2","product_id":"p2","name":"Huismerk melk","department":"Zuivel","unit_cents":90,"deposit_cents":0,"count":1}]},
        "trip":{"id":"t","store":{"departments":["Zuivel","Brood"]},"offers":[],"items":[
        {"id":"a","state":"open","count":2,"version":1,"line":{"key":"k1","product_id":"p1","name":"Melk","department":"Zuivel","unit_cents":120,"deposit_cents":0,"count":2}},
        {"id":"b","state":"open","count":1,"version":1,"line":{"key":"k3","product_id":"p3","name":"Brood","department":"Brood","unit_cents":200,"deposit_cents":0,"count":1}}]}}""")

    @Test fun f083_wachtendeActiesZijnZichtbaarZonderDeServerstandTeWijzigen() {
        val w = week()
        val before = w.toString()
        val add = Core.event("x", "toevoegen", null, obj("text" to "eieren"))
        val v = View.apply(w, listOf(Core.event("x", "afvinken", "a"), Core.event("x", "afvinken", "a"), add, Core.event("x", "afvinken", add.s("event_id"))))
        assertEquals(before, w.toString())
        val t = v.o("trip")!!
        assertEquals(listOf("gepakt", "open", "gepakt"), t.a("items").map { it.s("state") })
        assertEquals(240L, t.l("taken_cents"))
        assertEquals(440L, t.l("expected_cents"))
        assertEquals(listOf("Zuivel", "Brood", "Net toegevoegd"), View.departments(t))
    }

    @Test fun f086_uitverkochtEnVervangenZonderVerbinding() {
        val v = View.apply(week(), listOf(Core.event("x", "uitverkocht", "a"), Core.event("x", "vervangen", "a", obj("product_id" to "p2")), Core.event("x", "uitverkocht", "b")))
        val t = v.o("trip")!!
        assertEquals("Huismerk melk", t.a("items")[0].o("line")!!.s("name"))
        assertEquals(90L, t.l("expected_cents"))
    }

    @Test fun f062_afrondenSluitDeRondeMeteen() {
        val v = View.apply(week(), listOf(Core.event("x", "aankoop", "t")))
        assertNull(v.o("trip"))
        assertTrue(v.b("purchase_waiting"))
    }

    @Test fun a06_overgenomenTipVerdwijntEnStaatOpDeLijst() {
        val v = View.apply(week(), listOf(Core.event("x", "voorraadtip", null, obj("product_id" to "p9", "count" to 4))))
        assertTrue(v.a("stock_tips").isEmpty())
        assertEquals("Penne", v.o("trip")!!.a("items").last().o("line")!!.s("name"))
    }

    @Test fun onversleuteldAlleenThuis() {
        for (ok in listOf("192.168.1.10:30480", "http://10.0.0.2", "http://truenas.local:30480", "https://food.example.org", "http://172.20.1.1", "http://[fd00::1]:80")) Core.serverUrl(ok)
        for (bad in listOf("http://example.org", "http://8.8.8.8", "ftp://192.168.1.1", "http://a:b@192.168.1.1", "", "http://172.32.0.1", "http://192.168.1.1.evil.nl"))
            assertThrows(bad, IllegalArgumentException::class.java) { Core.serverUrl(bad) }
        assertEquals("http://192.168.1.10:30480", Core.serverUrl("192.168.1.10:30480/"))
    }

    @Test fun koppellinkEnBedragen() {
        assertEquals(Core.Pair("http://192.168.1.10:30480", "ABCD-EFGH"), Core.pairLink("lfm://pair?url=http%3A%2F%2F192.168.1.10%3A30480&code=ABCD-EFGH"))
        assertNull(Core.pairLink("https://example.org"))
        assertEquals("€1.234,05", eur(123405))
        assertEquals("-€0,50", eur(-50))
        assertEquals(1250L, parseCents("€ 12,5"))
        assertEquals(1200L, parseCents("12"))
        assertNull(parseCents("-1"))
    }

    @Test fun f083_alleen_een_eigen_antwoord_telt() {
        val id = "0f8fad5b-d9cb-469f-a165-70867728950e"
        assertFalse("inlogpagina van een hotspot", Answer.ours(200, "<html>"))
        assertFalse("proxy tijdens herstart", Answer.ours(404, null))
        assertFalse(Answer.ours(404, obj("status" to 404)))
        assertTrue(Answer.ours(422, obj("code" to "ongeldig", "message" to "Kies een aantal.")))
        val refused = obj("event_id" to id, "status" to "geweigerd", "error" to obj("code" to "conflict", "message" to "Intussen aangepast."))
        assertTrue(Answer.ours(409, refused) && Answer.receipt(refused, id))
        assertFalse(Answer.receipt(obj("ok" to true), id))
        assertFalse(Answer.receipt(obj("event_id" to "ander"), id))
    }

    @Test fun f079_spraakopdrachten() {
        assertEquals(Core.Say.NEXT, Core.command("Volgende stap"))
        assertEquals(Core.Say.BACK, Core.command("ga terug"))
        assertEquals(Core.Say.REPEAT, Core.command("nog een keer alsjeblieft"))
        assertEquals(Core.Say.TIMER, Core.command("zet de timer"))
        assertEquals(Core.Say.NONE, Core.command("hallo"))
        assertEquals("1:05", Core.clock(64001))
        assertEquals("1:00:00", Core.clock(3600000))
    }
}
