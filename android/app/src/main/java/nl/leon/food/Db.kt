package nl.leon.food

import android.content.Context
import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Query
import androidx.room.Room
import androidx.room.RoomDatabase
import androidx.room.Transaction
import kotlinx.coroutines.flow.Flow

/** Laatste geldige serverstand: week (met ronde, recepten en vervangers), voorraad. */
@Entity(tableName = "cache") data class Cache(@PrimaryKey val name: String, val json: String, val at: Long)

/** Uitgaande mutaties in volgorde. state: wacht, conflict of geweigerd. */
@Entity(tableName = "outbox") data class Out(@PrimaryKey(autoGenerate = true) val seq: Long = 0, val eventId: String, val body: String, val label: String, val at: Long, val state: String = "wacht", val answer: String? = null)

/** Kooktimers als eindmoment, dus bestand tegen afsluiten en herstarten. */
@Entity(tableName = "timers") data class CookTimer(@PrimaryKey(autoGenerate = true) val id: Long = 0, val label: String, val endsAt: Long, val rung: Boolean = false)

@Dao
interface FoodDao {
    @Query("select * from cache where name = :name") fun watch(name: String): Flow<Cache?>
    @Query("select * from cache where name = :name") suspend fun cache(name: String): Cache?
    @Insert(onConflict = OnConflictStrategy.REPLACE) suspend fun store(c: Cache)
    @Query("select * from outbox order by seq") fun watchOut(): Flow<List<Out>>
    @Query("select * from outbox order by seq") suspend fun out(): List<Out>
    @Query("select * from outbox where state = 'wacht' order by seq limit 1") suspend fun next(): Out?
    @Insert suspend fun queue(o: Out): Long
    @Query("update outbox set state = :state, answer = :answer where seq = :seq") suspend fun mark(seq: Long, state: String, answer: String?)
    @Query("delete from outbox where seq = :seq") suspend fun drop(seq: Long)
    @Query("delete from outbox where state = 'verzonden'") suspend fun clean()

    /** Verzonden mutaties verdwijnen pas samen met de nieuwe serverstand; het scherm springt dus niet terug. */
    @Transaction suspend fun fresh(c: Cache) { store(c); clean() }
    @Transaction suspend fun retry(seq: Long, o: Out) { drop(seq); queue(o) }

    @Query("select * from timers order by endsAt") fun watchTimers(): Flow<List<CookTimer>>
    @Query("select * from timers") suspend fun timers(): List<CookTimer>
    @Insert suspend fun addTimer(t: CookTimer): Long
    @Query("update timers set rung = 1 where id = :id") suspend fun ring(id: Long)
    @Query("delete from timers where id = :id") suspend fun dropTimer(id: Long)
}

@Database(entities = [Cache::class, Out::class, CookTimer::class], version = 1, exportSchema = true)
abstract class FoodDb : RoomDatabase() {
    abstract fun dao(): FoodDao
    companion object {
        @Volatile private var db: FoodDb? = null
        fun get(c: Context): FoodDb = db ?: synchronized(this) { db ?: Room.databaseBuilder(c.applicationContext, FoodDb::class.java, "food.db").build().also { db = it } }
    }
}
