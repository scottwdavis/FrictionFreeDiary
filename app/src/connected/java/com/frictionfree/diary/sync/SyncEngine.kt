package com.frictionfree.diary.sync

import androidx.room.withTransaction
import com.frictionfree.diary.data.local.DiaryDatabase
import com.frictionfree.diary.data.local.entities.DiaryEntryEntity
import com.frictionfree.diary.data.local.entities.EntryTagCrossRef
import com.frictionfree.diary.data.local.entities.NotebookEntity
import com.frictionfree.diary.data.local.entities.TagEntity
import com.frictionfree.diary.sync.SyncState.Companion.ENTRY
import com.frictionfree.diary.sync.SyncState.Companion.NOTEBOOK
import com.frictionfree.diary.utils.HashtagParser
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import java.security.MessageDigest

/**
 * Brings the server's changes to the phone, then sends the phone's changes.
 * If both changed the same entry, the phone's version wins and the server keeps the other in its history.
 */
class SyncEngine(
    private val diary: DiaryDatabase,
    private val states: SyncStateDao,
    private val api: SyncApi,
    private val isOpen: (entryId: String) -> Boolean = { false }
) {
    data class Result(val cursor: Long, val paused: Boolean, val tooLong: Int)

    /** Safe to stop at any point and run again from the same cursor. */
    suspend fun run(cursor: Long): Result {
        val (next, paused) = pull(cursor)
        return Result(next, paused, tooLong = push())
    }

    private suspend fun pull(cursor: Long): Pair<Long, Boolean> {
        var since = cursor
        var firstHeld = Long.MAX_VALUE
        val deletedNotebooks = mutableMapOf<String, NotebookRecord>()
        while (true) {
            val page = api.pull(since)
            for (remote in page.notebooks) {
                if (remote.deleted) deletedNotebooks[remote.id] = remote else apply(remote)
            }
            for (remote in page.entries) {
                if (isOpen(remote.id)) firstHeld = minOf(firstHeld, remote.rev) else apply(remote)
            }
            since = page.next
            if (!page.more) {
                // Last, because the entries may have been moved out of them on a later page.
                deletedNotebooks.values.forEach { delete(it) }
                diary.tagDao().recalculateTagCounts()
                diary.tagDao().cleanupUnusedTags()
                // An open entry waits: the next sync starts just before it.
                return minOf(since, firstHeld - 1) to page.paused
            }
        }
    }

    private suspend fun apply(remote: NotebookRecord) {
        val state = states.get(NOTEBOOK, remote.id)
        if (state != null && state.rev >= remote.rev) return
        val applied = diary.withTransaction {
            val local = diary.notebookDao().getNotebookById(remote.id)
            // Without a state, the local one is a default that every new phone creates, so the server's is used.
            val unchanged = state == null || (local != null && local.toRecord().hash() == state.hash)
            if (unchanged) diary.notebookDao().insertNotebook(remote.toEntity())
            unchanged
        }
        if (applied) states.save(listOf(SyncState(NOTEBOOK, remote.id, remote.rev, remote.hash())))
    }

    private suspend fun delete(remote: NotebookRecord) {
        val state = states.get(NOTEBOOK, remote.id) ?: return
        if (state.rev >= remote.rev) return
        val gone = diary.withTransaction {
            val local = diary.notebookDao().getNotebookById(remote.id) ?: return@withTransaction true
            val target = diary.notebookDao().getAllNotebooks().firstOrNull { it.id != local.id }
            if (local.toRecord().hash() != state.hash || target == null) return@withTransaction false
            diary.entryDao().reassignNotebookForEntries(oldNotebookId = local.id, newNotebookId = target.id)
            diary.notebookDao().deleteNotebook(local)
            true
        }
        if (gone) states.delete(NOTEBOOK, remote.id)
    }

    private suspend fun apply(remote: EntryRecord) {
        val state = states.get(ENTRY, remote.id)
        if (state != null && state.rev >= remote.rev) return
        val applied = diary.withTransaction {
            val local = diary.entryDao().getEntryById(remote.id)
            val localHash = local?.toRecord(diary.tagDao().getTagsForEntry(local.id))?.hash()
            val unchanged = localHash == state?.hash
            when {
                remote.deleted && local == null -> true
                remote.deleted && unchanged -> {
                    diary.tagDao().deleteCrossRefsForEntry(remote.id)
                    diary.entryDao().deleteEntryById(remote.id)
                    true
                }
                remote.deleted -> false
                localHash == remote.hash() -> true
                unchanged -> {
                    write(remote, local)
                    true
                }
                else -> false
            }
        }
        when {
            !applied -> Unit // Changed on the phone too, so the push that follows sends that version.
            remote.deleted -> states.delete(ENTRY, remote.id)
            else -> states.save(listOf(remote.toState(remote.hash())))
        }
    }

    private suspend fun write(remote: EntryRecord, local: DiaryEntryEntity?) {
        val notebooks = diary.notebookDao().getAllNotebooks()
        val notebook = notebooks.firstOrNull { it.id == remote.notebookId } ?: notebooks.first()
        diary.entryDao().insertEntry(
            DiaryEntryEntity(
                id = remote.id,
                title = remote.title,
                content = remote.content,
                notebookId = notebook.id,
                colorHex = remote.colorHex,
                createdAt = remote.createdAt,
                updatedAt = remote.updatedAt,
                latitude = remote.latitude,
                longitude = remote.longitude,
                locationName = remote.locationName,
                mediaUrisJson = local?.mediaUrisJson ?: "[]",
                isPinned = remote.isPinned,
                isFavorite = remote.isFavorite,
                moodEmoji = remote.moodEmoji,
                isArchived = remote.isArchived
            )
        )
        val tags = (HashtagParser.extractHashtags(remote.content) + HashtagParser.extractHashtags(remote.title) +
                remote.tags.map { it.lowercase().trim() }).distinct()
        diary.tagDao().deleteCrossRefsForEntry(remote.id)
        diary.tagDao().insertTags(tags.map { TagEntity(it, 1, remote.updatedAt) })
        diary.tagDao().insertCrossRefs(tags.map { EntryTagCrossRef(remote.id, it) })
    }

    private suspend fun push(): Int {
        val (notebookEntities, entryEntities, tags) = diary.withTransaction {
            Triple(
                diary.notebookDao().getAllNotebooks(),
                diary.entryDao().getAllEntriesIncludingArchived(),
                diary.tagDao().getAllEntryTags().groupBy({ it.entryId }, { it.tagName })
            )
        }
        val notebookStates = states.all(NOTEBOOK).associateBy { it.id }
        val entryStates = states.all(ENTRY).associateBy { it.id }
        if (entryEntities.isEmpty() && entryStates.size >= MANY) {
            throw SyncException(
                "The diary on this phone is empty, so sync stopped rather than delete the online copy. " +
                        "To bring the entries back, stop syncing and connect again."
            )
        }

        val notebooks = notebookEntities.map { it.toRecord() }
            .filter { it.hash() != notebookStates[it.id]?.hash }
            .map { it.copy(baseRev = notebookStates[it.id]?.rev ?: 0) } +
                (notebookStates.keys - notebookEntities.map { it.id }.toSet()).map { NotebookRecord(it, deleted = true) }
        notebooks.chunked(MAX_ENTRIES).forEach { send(PushRequest(it, emptyList())) }

        val changed = entryEntities.asSequence()
            .map { it.toRecord(tags[it.id].orEmpty()) }
            .filter { it.hash() != entryStates[it.id]?.hash }
            .map { it.copy(baseRev = entryStates[it.id]?.rev ?: 0) }
        val deleted = (entryStates.keys - entryEntities.map { it.id }.toSet()).asSequence()
            .map { EntryRecord(it, baseRev = entryStates.getValue(it).rev, deleted = true) }

        var tooLong = 0
        val batch = mutableListOf<EntryRecord>()
        var batchBytes = 0
        for (record in changed + deleted) {
            val bytes = syncJson.encodeToString(record).toByteArray().size
            if (bytes > MAX_ENTRY_BYTES) {
                tooLong++
                continue
            }
            if (batch.size == MAX_ENTRIES || (batch.isNotEmpty() && batchBytes + bytes > BATCH_BYTES)) {
                send(PushRequest(emptyList(), batch.toList()))
                batch.clear()
                batchBytes = 0
            }
            batch += record
            batchBytes += bytes
        }
        if (batch.isNotEmpty()) send(PushRequest(emptyList(), batch))
        return tooLong
    }

    private suspend fun send(changes: PushRequest) {
        val result = api.push(changes)
        // The hashes are of what was sent, so an edit made meanwhile still counts as a change.
        val notebooks = changes.notebooks.filterNot { it.deleted }.associateBy { it.id }
        val entries = changes.entries.filterNot { it.deleted }.associateBy { it.id }
        states.save(
            result.notebooks.mapNotNull { ack -> notebooks[ack.id]?.let { SyncState(NOTEBOOK, ack.id, ack.rev, it.hash()) } } +
                    result.entries.mapNotNull { ack -> entries[ack.id]?.let { ack.toState(it.hash()) } }
        )
        changes.notebooks.filter { it.deleted }.forEach { states.delete(NOTEBOOK, it.id) }
        changes.entries.filter { it.deleted }.forEach { states.delete(ENTRY, it.id) }
    }

    companion object {
        private const val MAX_ENTRIES = 100
        private const val BATCH_BYTES = 256_000
        private const val MAX_ENTRY_BYTES = 1_500_000
        private const val MANY = 10
    }
}

private fun NotebookEntity.toRecord() = NotebookRecord(
    id = id, name = name, description = description, icon = icon, colorHex = colorHex, createdAt = createdAt, isDefault = isDefault
)

private fun NotebookRecord.toEntity() = NotebookEntity(
    id = id, name = name, description = description, icon = icon, colorHex = colorHex, createdAt = createdAt, isDefault = isDefault
)

private fun DiaryEntryEntity.toRecord(tags: List<String>) = EntryRecord(
    id = id,
    title = title,
    content = content,
    notebookId = notebookId,
    tags = tags.sorted(),
    createdAt = createdAt,
    updatedAt = updatedAt,
    locationName = locationName,
    latitude = latitude,
    longitude = longitude,
    moodEmoji = moodEmoji,
    colorHex = colorHex,
    photoCount = runCatching { syncJson.decodeFromString<List<String>>(mediaUrisJson).size }.getOrDefault(0),
    isPinned = isPinned,
    isFavorite = isFavorite,
    isArchived = isArchived
)

private fun EntryRecord.toState(hash: String) = SyncState(ENTRY, id, rev, hash, lastEditedBy, hasHistory)

private fun NotebookRecord.hash() = sha256(syncJson.encodeToString(copy(rev = 0, baseRev = 0)))

/** Leaves out what isn't the entry itself. The update time only ever changes along with something else. */
private fun EntryRecord.hash() = sha256(
    syncJson.encodeToString(
        copy(rev = 0, baseRev = 0, updatedAt = 0, tags = tags.sorted(), lastEditedBy = "", hasHistory = false)
    )
)

private fun sha256(text: String) =
    MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
