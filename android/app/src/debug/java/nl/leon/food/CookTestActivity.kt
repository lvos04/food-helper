package nl.leon.food

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import org.json.JSONObject

/** Alleen in de testversie: opent de kookstand voor een willekeurige dag. */
class CookTestActivity : ComponentActivity() {
    override fun onCreate(b: Bundle?) { super.onCreate(b); if (b != null) last?.let { show(it.first, it.second) } }
    fun show(date: String, x: JSONObject) { last = date to x; setContent { MaterialTheme { CookScreen(date, x) { finish() } } } }
    private companion object { var last: kotlin.Pair<String, JSONObject>? = null }
}
