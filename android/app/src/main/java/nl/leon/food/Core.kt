package nl.leon.food

import org.json.JSONArray
import org.json.JSONObject
import java.net.URI
import java.util.Locale
import java.util.UUID

// Zuivere logica zonder Android, zodat gewone tests haar volledig kunnen controleren.

fun JSONObject.s(k: String): String = if (isNull(k)) "" else optString(k)
fun JSONObject.l(k: String): Long = optLong(k)
fun JSONObject.ln(k: String): Long? = if (isNull(k)) null else optLong(k)
fun JSONObject.b(k: String): Boolean = optBoolean(k)
fun JSONObject.o(k: String): JSONObject? = optJSONObject(k)
fun JSONObject.a(k: String): List<JSONObject> = optJSONArray(k).objects()
fun JSONObject.strings(k: String): List<String> = optJSONArray(k)?.let { x -> (0 until x.length()).map { x.optString(it) } } ?: emptyList()
fun JSONArray?.objects(): List<JSONObject> = this?.let { x -> (0 until x.length()).mapNotNull { x.optJSONObject(it) } } ?: emptyList()
fun obj(vararg p: Pair<String, Any?>) = JSONObject().apply { p.forEach { put(it.first, it.second ?: JSONObject.NULL) } }

fun eur(c: Long?): String {
    if (c == null) return "onbekend"
    val a = kotlin.math.abs(c)
    val whole = (a / 100).toString().reversed().chunked(3).joinToString(".").reversed()
    return (if (c < 0) "-" else "") + "€" + whole + "," + (a % 100).toString().padStart(2, '0')
}

fun parseCents(t: String): Long? = Regex("""^\s*€?\s*(\d{1,6})(?:[.,](\d{1,2}))?\s*$""").find(t)?.let { it.groupValues[1].toLong() * 100 + it.groupValues[2].padEnd(2, '0').ifEmpty { "0" }.toLong() }

/** Een proxy, inlogpagina of herstartende container antwoordt ook. Alleen een antwoord in onze eigen vorm telt als uitslag. */
object Answer {
    fun ours(status: Int, body: Any?): Boolean = when {
        status in 200..299 -> body is JSONObject || body is JSONArray
        body !is JSONObject -> false
        else -> (body.o("error") ?: body).let { it.s("code").isNotEmpty() && it.s("message").isNotEmpty() }
    }
    fun receipt(body: Any?, eventId: String): Boolean = body is JSONObject && body.s("event_id").equals(eventId, true)
}

object Basket {
    /** Zelfde regels als de server; testdata/mand.json bewaakt dat beide gelijk blijven. */
    fun discount(kind: JSONObject, max: Long?, units: List<Long>): Long {
        var u = units.sortedDescending()
        if (max != null) u = u.take(max.coerceAtLeast(0).toInt())
        val n = kind.l("n").toInt()
        val m = kind.l("m").toInt()
        val cents = kind.l("cents")
        fun groups(size: Int) = u.chunked(size).filter { it.size == size }
        return when (kind.s("type")) {
            "unit_price" -> u.sumOf { (it - cents).coerceAtLeast(0) }
            "percent_off" -> u.sumOf { it * kind.l("pct").coerceIn(0, 100) / 100 }
            "n_for_price" -> if (n > 0) groups(n).sumOf { (it.sum() - cents).coerceAtLeast(0) } else 0
            "buy_n_pay_m" -> if (n > m && m >= 0) groups(n).sumOf { it.drop(m).sum() } else 0
            "second_half" -> groups(2).sumOf { it[1] / 2 }
            else -> 0
        }
    }

    data class Row(val product: String, val unit: Long, val deposit: Long, var count: Long)

    fun total(rows: List<Row>, offers: List<JSONObject>): Long {
        val sum = rows.sumOf { (it.unit + it.deposit) * it.count }
        val left = rows.map { it.copy() }
        val open = offers.toMutableList()
        var off = 0L
        while (open.isNotEmpty()) {
            val best = open.map { o -> val ids = o.strings("product_ids"); o to discount(o.o("kind")!!, o.ln("max_items"), left.filter { it.product in ids }.flatMap { r -> List(r.count.toInt()) { r.unit } }) }
            val top = best.maxOf { it.second }
            if (top <= 0) break
            val pick = best.first { it.second == top }.first
            off += top
            open.remove(pick)
            val ids = pick.strings("product_ids")
            left.filter { it.product in ids }.forEach { it.count = 0 }
        }
        return sum - off
    }

    fun of(trip: JSONObject, states: (String) -> Boolean): Long = total(
        trip.a("items").filter { states(it.s("state")) }.mapNotNull {
            val l = it.o("line")!!
            if (l.isNull("product_id")) null
            else Row(l.s("product_id"), l.l("unit_cents"), if (l.l("count") > 0) l.l("deposit_cents") / l.l("count") else 0, it.l("count"))
        }, trip.a("offers"))
}

object View {
    /** Laatste serverstand plus wachtende acties. De stand zelf wordt nooit half aangepast. */
    fun apply(week: JSONObject, pending: List<JSONObject>): JSONObject {
        val w = JSONObject(week.toString())
        pending.forEach { one(w, it) }
        w.o("trip")?.let { t ->
            t.put("taken_cents", Basket.of(t) { it == "gepakt" })
            t.put("expected_cents", Basket.of(t) { it != "uitverkocht" })
        }
        return w
    }

    private fun one(w: JSONObject, e: JSONObject) {
        val p = e.o("payload") ?: JSONObject()
        val trip = w.o("trip")
        val item = trip?.a("items")?.find { it.s("id") == e.s("entity_id") }
        when (e.s("operation")) {
            "afvinken" -> item?.put("state", "gepakt")
            "terugzetten" -> item?.put("state", "open")
            "uitverkocht" -> item?.put("state", "uitverkocht")
            "aantal" -> item?.put("count", p.l("count"))
            "vervangen" -> {
                val alt = item?.let { w.o("substitutes")?.optJSONArray(it.o("line")!!.s("key")).objects().find { a -> a.s("product_id") == p.s("product_id") } }
                if (alt != null) item.put("line", alt).put("count", alt.l("count")).put("state", "open")
            }
            "toevoegen" -> if (trip != null) trip.getJSONArray("items").put(added(e.s("event_id"), p.s("text")))
                else w.put("adding", (w.optJSONArray("adding") ?: JSONArray()).put(p.s("text")))
            "voorraadtip" -> {
                val tips = w.a("stock_tips")
                tips.find { it.s("product_id") == p.s("product_id") }?.let { t -> if (trip != null) trip.getJSONArray("items").put(added(e.s("event_id"), t.s("name"), p.l("count"))) }
                w.put("stock_tips", JSONArray(tips.filter { it.s("product_id") != p.s("product_id") }))
            }
            "aankoop" -> if (trip?.s("id") == e.s("entity_id")) { w.put("trip", JSONObject.NULL); w.put("purchase_waiting", true) }
            "gekookt" -> w.put("cooked", (w.optJSONArray("cooked") ?: JSONArray()).put(JSONArray().put(p.s("date")).put(p.s("recipe_id"))))
        }
    }

    private fun added(id: String, name: String, n: Long = 1) = obj("id" to id, "state" to "open", "count" to n, "version" to 0, "waiting" to true,
        "line" to obj("key" to id, "name" to name, "department" to "Net toegevoegd", "product_id" to null, "unit_cents" to 0, "count" to n, "quality" to "ontbreekt", "uses" to JSONArray()))

    fun chosen(w: JSONObject): JSONObject? = w.o("plan")?.let { p -> p.o("advice")?.a("plans")?.find { it.s("store_id") == p.s("store_id") } }
    fun dinner(w: JSONObject, date: String) = chosen(w)?.a("dinners")?.find { it.s("date") == date }
    fun cooked(w: JSONObject, date: String, recipe: String): Boolean = w.optJSONArray("cooked")?.let { c -> (0 until c.length()).any { c.optJSONArray(it)?.let { x -> x.optString(0) == date && x.optString(1) == recipe } == true } } == true
    fun start(d: JSONObject): String? = d.a("shares").map { it.s("start_cooking") }.filter { it.isNotEmpty() }.minOrNull()

    fun departments(trip: JSONObject): List<String> {
        val used = trip.a("items").map { it.o("line")!!.s("department") }.distinct()
        val route = trip.o("store")?.strings("departments") ?: emptyList()
        return route.filter { it in used } + used.filter { it !in route }
    }
}

object Core {
    fun event(device: String, op: String, entity: String?, payload: JSONObject = JSONObject(), base: Long? = null): JSONObject =
        obj("event_id" to UUID.randomUUID().toString(), "device_id" to device, "entity_id" to entity, "base_version" to base, "operation" to op, "payload" to payload)

    fun isHome(host: String): Boolean {
        val h = host.lowercase(Locale.ROOT).trim('[', ']')
        val ip = Regex("""^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$""").find(h)?.groupValues?.drop(1)?.map { it.toInt() }
        if (ip != null) return ip.all { it <= 255 } && (ip[0] == 10 || ip[0] == 127 || ip[0] == 192 && ip[1] == 168 || ip[0] == 172 && ip[1] in 16..31 || ip[0] == 100 && ip[1] in 64..127 || ip[0] == 169 && ip[1] == 254)
        if (':' in h) return h == "::1" || h.startsWith("fc") || h.startsWith("fd") || h.startsWith("fe80")
        return '.' !in h || listOf(".local", ".lan", ".home", ".internal", ".home.arpa").any { h.endsWith(it) }
    }

    /** Adres controleren. Zonder https alleen binnen het thuisnetwerk. */
    fun serverUrl(input: String): String {
        var t = input.trim().trimEnd('/')
        if ("://" !in t) t = "http://$t"
        val u = runCatching { URI(t) }.getOrNull()
        val host = u?.host
        require(u != null && host != null && u.scheme in listOf("http", "https") && u.userInfo == null) { "Dit adres klopt niet. Voorbeeld: http://192.168.1.10:30480" }
        require(u.scheme == "https" || isHome(host)) { "Buiten het thuisnetwerk is een https-adres nodig." }
        return "${u.scheme}://${if (':' in host && !host.startsWith("[")) "[$host]" else host}${if (u.port > 0) ":${u.port}" else ""}"
    }

    data class Pair(val url: String, val code: String)
    fun pairLink(t: String): Pair? {
        if (!t.startsWith("lfm://pair?")) return null
        val q = t.substringAfter('?').split('&').associate { it.substringBefore('=') to java.net.URLDecoder.decode(it.substringAfter('=', ""), "UTF-8") }
        return Pair(q["url"] ?: return null, q["code"] ?: return null)
    }

    enum class Say { NEXT, BACK, REPEAT, TIMER, STOP, NONE }
    fun command(t: String): Say {
        val w = t.lowercase(Locale.ROOT)
        return when {
            listOf("volgende", "verder", "klaar", "door").any { it in w } -> Say.NEXT
            listOf("vorige", "terug").any { it in w } -> Say.BACK
            listOf("herhaal", "nog een keer", "opnieuw", "lees").any { it in w } -> Say.REPEAT
            listOf("timer", "wekker").any { it in w } -> Say.TIMER
            "stop" in w -> Say.STOP
            else -> Say.NONE
        }
    }

    fun clock(ms: Long): String { val s = (ms.coerceAtLeast(0) + 999) / 1000; return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60) else "%d:%02d".format(s / 60, s % 60) }
}
