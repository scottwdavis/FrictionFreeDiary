package com.frictionfree.diary.sync

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/** A notebook as the server stores it. A deleted one has only an id and a revision. */
@Serializable
data class NotebookRecord(
    val id: String,
    val rev: Long = 0,
    @SerialName("base_rev") val baseRev: Long = 0,
    val deleted: Boolean = false,
    val name: String = "",
    val description: String = "",
    val icon: String = "book",
    @SerialName("color_hex") val colorHex: String = "#2E7D32",
    @SerialName("created_at") val createdAt: Long = 0,
    @SerialName("is_default") val isDefault: Boolean = false
)

/** An entry as the server stores it. Photos stay on the phone, so it holds only how many there are. */
@Serializable
data class EntryRecord(
    val id: String,
    val rev: Long = 0,
    @SerialName("base_rev") val baseRev: Long = 0,
    val deleted: Boolean = false,
    val title: String = "",
    val content: String = "",
    @SerialName("notebook_id") val notebookId: String = "",
    val tags: List<String> = emptyList(),
    @SerialName("created_at") val createdAt: Long = 0,
    @SerialName("updated_at") val updatedAt: Long = 0,
    @SerialName("location_name") val locationName: String? = null,
    val latitude: Double? = null,
    val longitude: Double? = null,
    @SerialName("mood_emoji") val moodEmoji: String? = null,
    @SerialName("color_hex") val colorHex: String = "#00000000",
    @SerialName("photo_count") val photoCount: Int = 0,
    @SerialName("is_pinned") val isPinned: Boolean = false,
    @SerialName("is_favorite") val isFavorite: Boolean = false,
    @SerialName("is_archived") val isArchived: Boolean = false,
    @SerialName("last_edited_by") val lastEditedBy: String = "owner",
    @SerialName("has_history") val hasHistory: Boolean = false
)

@Serializable
data class PushRequest(val notebooks: List<NotebookRecord>, val entries: List<EntryRecord>)

/** Only the id, revision, last editor and history flag are filled in. */
@Serializable
data class PushResult(val notebooks: List<NotebookRecord>, val entries: List<EntryRecord>)

@Serializable
data class PullPage(
    val notebooks: List<NotebookRecord>,
    val entries: List<EntryRecord>,
    val next: Long,
    val more: Boolean,
    val paused: Boolean = false
)

@Serializable
data class EntryVersion(
    val title: String,
    val content: String,
    @SerialName("edited_by") val editedBy: String,
    @SerialName("saved_at") val savedAt: Long
)

/** A problem to show to the owner in these words. */
open class SyncException(message: String) : Exception(message)
class NotConnectedException : SyncException("This phone is no longer connected. Connect it again to keep syncing.")

interface SyncApi {
    suspend fun push(changes: PushRequest): PushResult
    suspend fun pull(since: Long): PullPage
}

val syncJson = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
}

class HttpSyncApi(private val address: String, private val token: String? = null) : SyncApi {

    /** Exchanges the owner key for this phone's own token, so the key is never stored. */
    suspend fun connect(ownerKey: String): String =
        syncJson.decodeFromString<Token>(send("POST", "connect", syncJson.encodeToString(OwnerKey(ownerKey)))).token

    override suspend fun push(changes: PushRequest): PushResult =
        syncJson.decodeFromString(send("POST", "push", syncJson.encodeToString(changes)))

    override suspend fun pull(since: Long): PullPage =
        syncJson.decodeFromString(send("GET", "pull?since=$since"))

    suspend fun versions(entryId: String): List<EntryVersion> =
        syncJson.decodeFromString<Versions>(
            send("GET", "versions?entry_id=" + URLEncoder.encode(entryId, "UTF-8"))
        ).versions

    suspend fun setPaused(paused: Boolean) {
        send("POST", "pause", syncJson.encodeToString(Paused(paused)))
    }

    suspend fun erase() {
        send("POST", "erase", "{}")
    }

    private suspend fun send(method: String, path: String, body: String? = null): String = withContext(Dispatchers.IO) {
        val connection = URL("$address/sync/$path").openConnection() as HttpURLConnection
        try {
            connection.requestMethod = method
            connection.connectTimeout = 15_000
            connection.readTimeout = 60_000
            // A redirect could carry the diary to another server.
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            token?.let { connection.setRequestProperty("Authorization", "Bearer $it") }
            if (body != null) {
                val bytes = body.toByteArray()
                connection.doOutput = true
                connection.setFixedLengthStreamingMode(bytes.size)
                connection.setRequestProperty("Content-Type", "application/json")
                connection.outputStream.use { it.write(bytes) }
            }
            val status = connection.responseCode
            val stream = if (status < 400) connection.inputStream else connection.errorStream
            val text = stream?.bufferedReader()?.use { it.readText() }.orEmpty()
            when {
                status == 200 -> text
                status == 401 && token != null -> throw NotConnectedException()
                else -> throw SyncException(
                    runCatching { syncJson.decodeFromString<Problem>(text).error }
                        .getOrDefault("The server answered with an error ($status).")
                )
            }
        } finally {
            connection.disconnect()
        }
    }

    @Serializable
    private data class OwnerKey(@SerialName("owner_key") val ownerKey: String)

    @Serializable
    private data class Token(val token: String)

    @Serializable
    private data class Versions(val versions: List<EntryVersion>)

    @Serializable
    private data class Paused(val paused: Boolean)

    @Serializable
    private data class Problem(val error: String)
}
