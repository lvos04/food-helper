package nl.leon.food

import android.app.Application
import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyStore
import java.time.LocalDate
import java.time.ZoneId
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class App : Application() {
    val repo by lazy { Repo(this) }
    override fun onCreate() { super.onCreate(); Notify.channels(this); if (repo.loggedIn()) SyncWorker.periodic(this) }
}
val Context.repo get() = (applicationContext as App).repo

class ApiError(val code: Int, message: String, val body: JSONObject) : IOException(message)

data class Screen(val week: JSONObject?, val at: Long, val out: List<Out>) { val waiting get() = out.count { it.state == "wacht" } }

class Repo(private val c: Context) {
    private val prefs = c.getSharedPreferences("food", Context.MODE_PRIVATE)
    val dao = FoodDb.get(c).dao()
    val login = MutableStateFlow(prefs.getString("url", null) != null && prefs.getString("token", null) != null)
    val offline = MutableStateFlow(false)
    private val one = Mutex()

    val device: String get() = prefs.getString("device", null) ?: ("android-" + UUID.randomUUID()).also { d -> prefs.edit { putString("device", d) } }
    val url: String get() = prefs.getString("url", "")!!
    fun loggedIn() = login.value

    /** Wat de gebruiker ziet: serverstand plus alles wat nog moet worden verstuurd. */
    val screen: Flow<Screen> = combine(dao.watch("week"), dao.watchOut()) { k, out ->
        Screen(k?.let { View.apply(JSONObject(it.json), out.filter { o -> o.state != "geweigerd" && o.state != "conflict" }.map { o -> JSONObject(o.body) }) }, k?.at ?: 0, out)
    }.flowOn(Dispatchers.Default)
    suspend fun now(): JSONObject? = dao.cache("week")?.let { k -> View.apply(JSONObject(k.json), dao.out().filter { it.state in listOf("wacht", "verzonden") }.map { JSONObject(it.body) }) }

    // ---------- Netwerk ----------
    suspend fun call(m: String, path: String, body: Any? = null, base: String = url, bearer: String? = token()): Any = withContext(Dispatchers.IO) {
        val k = URL("$base/api/v1$path").openConnection() as HttpURLConnection
        try {
            k.requestMethod = m
            k.connectTimeout = 6000
            k.readTimeout = 60000
            k.instanceFollowRedirects = false
            bearer?.let { k.setRequestProperty("Authorization", "Bearer $it") }
            if (body != null) {
                k.doOutput = true
                k.setRequestProperty("Content-Type", if (body is String) "text/plain; charset=utf-8" else "application/json")
                k.outputStream.use { it.write(body.toString().toByteArray()) }
            }
            val st = k.responseCode
            val text = (if (st < 400) k.inputStream else k.errorStream)?.use { it.readBytes().toString(Charsets.UTF_8) } ?: ""
            val v = runCatching { JSONTokener(text).nextValue() }.getOrNull()
            if (!Answer.ours(st, v)) throw IOException("antwoord $st niet van onze server")
            offline.value = false
            if (st !in 200..299) {
                val o = v as? JSONObject ?: JSONObject()
                if (st == 401 && bearer != null && bearer == token()) login.value = false
                throw ApiError(st, (o.o("error") ?: o).s("message").ifEmpty { "De server gaf fout $st." }, o)
            }
            v!!
        } catch (e: ApiError) { throw e } catch (e: IOException) { offline.value = true; throw IOException("Geen verbinding met de server.", e) } finally { k.disconnect() }
    }
    suspend fun get(p: String) = call("GET", p) as JSONObject
    suspend fun list(p: String) = (call("GET", p) as JSONArray).objects()
    suspend fun post(p: String, b: JSONObject = JSONObject()) = call("POST", p, b) as JSONObject
    suspend fun put(p: String, b: JSONObject) = call("PUT", p, b) as JSONObject

    // ---------- Aanmelden ----------
    suspend fun pair(address: String, code: String) = enter(Core.serverUrl(address), "/pair/claim", obj("code" to code))
    suspend fun signIn(address: String, name: String, pass: String) = enter(Core.serverUrl(address), "/login", obj("username" to name, "password" to pass, "client" to "android"))
    private suspend fun enter(base: String, path: String, b: JSONObject) {
        val t = (call("POST", path, b, base, null) as JSONObject).s("token")
        if (t.isEmpty()) throw IOException("Dit adres is geen Leon Food Manager.")
        val me = call("GET", "/me", null, base, t) as JSONObject
        val account = me.s("id")
        // Wachtende acties horen bij één account en gaan nooit mee naar een ander. Daarom eerst wissen, dan pas de nieuwe sleutel, en nooit tijdens het versturen.
        one.withLock {
            val old = prefs.getString("account", null)
            if (old != null && old != account) withContext(Dispatchers.IO) { FoodDb.get(c).clearAllTables() }
            save(base, t)
        }
        prefs.edit { putString("account", account); putString("name", me.s("username")); putBoolean("notify", me.b("notify")) }
        login.value = true
        SyncWorker.periodic(c)
        SyncWorker.now(c)
    }
    fun name() = prefs.getString("name", "") ?: ""
    fun notifies() = prefs.getBoolean("notify", false)
    suspend fun logout() { runCatching { post("/logout") }; prefs.edit { remove("token") }; login.value = false }

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey("food", null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder("food", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT).setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }
    private fun save(base: String, t: String) {
        val x = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        prefs.edit { putString("url", base); putString("token", Base64.encodeToString(x.iv + x.doFinal(t.toByteArray()), Base64.NO_WRAP)) }
    }
    private fun token(): String? = prefs.getString("token", null)?.let { s ->
        runCatching {
            val b = Base64.decode(s, Base64.NO_WRAP)
            val x = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, b, 0, 12)) }
            String(x.doFinal(b, 12, b.size - 12))
        }.getOrNull()
    }

    // ---------- Acties en synchronisatie ----------
    /** Werkt altijd, ook zonder verbinding. De ene rij in de wachtrij is zowel de actie als wat je ziet. */
    suspend fun act(label: String, op: String, entity: String? = null, payload: JSONObject = JSONObject(), base: Long? = null) {
        val e = Core.event(device, op, entity, payload, base)
        dao.queue(Out(eventId = e.s("event_id"), body = e.toString(), label = label, at = System.currentTimeMillis()))
        SyncWorker.now(c)
    }
    suspend fun keepMine(o: Out) {
        val e = JSONObject(o.body)
        val version = o.answer?.let { JSONObject(it).o("error")?.o("details")?.ln("version") }
        e.put("event_id", UUID.randomUUID().toString()).put("base_version", version ?: JSONObject.NULL)
        dao.retry(o.seq, Out(eventId = e.s("event_id"), body = e.toString(), label = o.label, at = System.currentTimeMillis()))
        SyncWorker.now(c)
    }

    /** Verstuurt in volgorde. Stopt bij een storing; elk event-ID telt op de server precies één keer. */
    suspend fun sync() = one.withLock {
        while (true) {
            val o = dao.next() ?: break
            try {
                if (!Answer.receipt(call("POST", "/events", JSONObject(o.body)), o.eventId)) throw IOException("geen ontvangstbewijs")
                dao.mark(o.seq, "verzonden", null)
            } catch (e: ApiError) {
                // Zonder ontvangstbewijs van deze actie is er niets beslist: bewaren en later opnieuw.
                if (e.code == 401 || e.code == 429 || e.code >= 500 || !Answer.receipt(e.body, o.eventId)) throw e
                val conflict = e.code == 409 && e.body.o("error")?.o("details")?.has("huidig") == true
                dao.mark(o.seq, if (conflict) "conflict" else "geweigerd", e.body.put("text", e.message).toString())
            }
        }
        val w = get("/week")
        dao.fresh(Cache("week", w.toString(), System.currentTimeMillis()))
        runCatching { dao.store(Cache("stock", get("/stock").toString(), System.currentTimeMillis())) }
        Alarms.cooking(c, w)
        TodayWidget.refresh(c)
    }

    suspend fun poll() {
        val me = get("/me")
        prefs.edit { putBoolean("notify", me.b("notify")) }
        if (me.b("notify")) list("/notifications").filter { !it.s("title").startsWith("Begin met koken") }.forEach { Notify.show(c, it.s("id").hashCode(), it.s("title"), it.s("body")) }
    }

    // ---------- Eigen updates (F118) ----------
    suspend fun update(): JSONObject? = try { get("/updates/android").takeIf { it.l("versionCode") > BuildConfig.VERSION_CODE } } catch (e: ApiError) { if (e.code == 404) null else throw e }
    suspend fun download(info: JSONObject): File = withContext(Dispatchers.IO) {
        val f = File(File(c.cacheDir, "deel").apply { mkdirs() }, "update.apk")
        val k = URL("$url/api/v1/updates/android/apk").openConnection() as HttpURLConnection
        k.connectTimeout = 6000
        k.readTimeout = 60000
        try { k.inputStream.use { i -> f.outputStream().use { i.copyTo(it) } } } finally { k.disconnect() }
        val sum = java.security.MessageDigest.getInstance("SHA-256").digest(f.readBytes()).joinToString("") { "%02x".format(it) }
        if (sum != info.s("sha256").lowercase()) { f.delete(); throw IOException("De controlesom klopt niet. De update is verwijderd.") }
        if (signers(f.path) != signers(null)) { f.delete(); throw IOException("Deze update heeft een andere ondertekenaar en is verwijderd.") }
        f
    }
    @Suppress("DEPRECATION")
    private fun signers(file: String?): Set<String> {
        val pm = c.packageManager
        fun hash(b: ByteArray) = java.security.MessageDigest.getInstance("SHA-256").digest(b).joinToString("") { "%02x".format(it) }
        return if (Build.VERSION.SDK_INT >= 28) {
            val flag = android.content.pm.PackageManager.GET_SIGNING_CERTIFICATES
            val i = (if (file == null) pm.getPackageInfo(c.packageName, flag) else pm.getPackageArchiveInfo(file, flag)) ?: return emptySet()
            if (i.packageName != c.packageName) return emptySet()
            i.signingInfo?.apkContentsSigners?.map { hash(it.toByteArray()) }?.toSet() ?: emptySet()
        } else {
            val flag = android.content.pm.PackageManager.GET_SIGNATURES
            val i = (if (file == null) pm.getPackageInfo(c.packageName, flag) else pm.getPackageArchiveInfo(file, flag)) ?: return emptySet()
            if (i.packageName != c.packageName) return emptySet()
            i.signatures?.map { hash(it.toByteArray()) }?.toSet() ?: emptySet()
        }
    }

    companion object { fun today(): String = LocalDate.now(ZoneId.of("Europe/Amsterdam")).toString() }
}
