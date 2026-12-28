package nl.leon.food

/** Zet losse stukken gelezen tekst terug op dezelfde regel, zodat naam en prijs op een bon bij elkaar blijven. */
object Rows {
    data class Piece(val left: Int, val top: Int, val bottom: Int, val text: String)
    fun join(p: List<Piece>): String {
        val rows = mutableListOf<MutableList<Piece>>()
        for (x in p.sortedBy { (it.top + it.bottom) / 2 }) {
            val mid = (x.top + x.bottom) / 2
            val r = rows.lastOrNull()?.takeIf { l -> mid < l[0].bottom && mid > l[0].top }
            if (r != null) r.add(x) else rows.add(mutableListOf(x))
        }
        return rows.joinToString("\n") { l -> l.sortedBy { it.left }.joinToString(" ") { it.text } }
    }
}
