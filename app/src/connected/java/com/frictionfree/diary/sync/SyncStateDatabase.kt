package com.frictionfree.diary.sync

import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Query
import androidx.room.RoomDatabase
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

/**
 * What the server last confirmed about one entry or notebook. Comparing its hash with the diary shows
 * what changed on the phone, so nothing in the diary's own database or code has to track changes.
 */
@Entity(tableName = "sync_state", primaryKeys = ["kind", "id"])
data class SyncState(
    val kind: String,
    val id: String,
    val rev: Long,
    val hash: String,
    val lastEditedBy: String = "owner",
    val hasHistory: Boolean = false
) {
    companion object {
        const val ENTRY = "entry"
        const val NOTEBOOK = "notebook"
    }
}

@Dao
interface SyncStateDao {
    @Query("SELECT * FROM sync_state WHERE kind = :kind AND id = :id")
    suspend fun get(kind: String, id: String): SyncState?

    @Query("SELECT * FROM sync_state WHERE kind = :kind AND id = :id")
    fun observe(kind: String, id: String): Flow<SyncState?>

    @Query("SELECT * FROM sync_state WHERE kind = :kind")
    suspend fun all(kind: String): List<SyncState>

    @Upsert
    suspend fun save(states: List<SyncState>)

    @Query("DELETE FROM sync_state WHERE kind = :kind AND id = :id")
    suspend fun delete(kind: String, id: String)

    @Query("DELETE FROM sync_state")
    suspend fun clear()
}

/** Kept apart from the diary's database, so sync can't put the diary itself at risk. */
@Database(entities = [SyncState::class], version = 1, exportSchema = false)
abstract class SyncStateDatabase : RoomDatabase() {
    abstract fun states(): SyncStateDao
}
