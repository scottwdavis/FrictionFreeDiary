package com.frictionfree.diary.sync

import android.app.Application
import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import com.frictionfree.diary.data.local.DiaryDatabase
import com.frictionfree.diary.data.model.DiaryEntry
import com.frictionfree.diary.data.model.Notebook
import com.frictionfree.diary.data.repository.DiaryRepositoryImpl
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.IOException

/** Follows the rules of server/src/sync.ts. LiveServer below checks the real one. */
private class FakeServer : SyncApi {
    val notebooks = mutableMapOf<String, NotebookRecord>()
    val entries = mutableMapOf<String, EntryRecord>()
    val history = mutableListOf<String>()
    var pushes = 0
    var rev = 0L
    var loseAnswer = false

    override suspend fun push(changes: PushRequest): PushResult {
        pushes++
        changes.notebooks.forEach { notebooks[it.id] = it.copy(rev = ++rev) }
        changes.entries.forEach { new ->
            val old = entries[new.id]
            val sameText = old?.title == new.title && old.content == new.content
            if (old != null && !new.deleted && !sameText && (old.rev != new.baseRev || old.lastEditedBy == "claude")) history += old.content
            val editor = if (old != null && sameText) old.lastEditedBy else "owner"
            entries[new.id] = new.copy(rev = ++rev, lastEditedBy = editor)
        }
        if (loseAnswer) throw IOException("connection lost")
        return PushResult(
            changes.notebooks.map { notebooks.getValue(it.id) },
            changes.entries.map { entries.getValue(it.id) }
        )
    }

    // One entry to a page, to exercise paging.
    override suspend fun pull(since: Long): PullPage {
        val newer = entries.values.filter { it.rev > since }.sortedBy { it.rev }
        val more = newer.size > 1
        return PullPage(
            notebooks.values.filter { it.rev > since }, newer.take(1), if (more) newer.first().rev else maxOf(since, rev), more
        )
    }

    fun claudeWrites(entry: EntryRecord) {
        entries[entry.id] = entry.copy(rev = ++rev, lastEditedBy = "claude")
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class SyncEngineTest {
    private val server = FakeServer()
    private val phone = Phone(server)
    private val open = mutableListOf<Phone>()

    private inner class Phone(val api: SyncApi) {
        val diary = Room.inMemoryDatabaseBuilder(
            ApplicationProvider.getApplicationContext(), DiaryDatabase::class.java
        ).allowMainThreadQueries().build()
        val sync = Room.inMemoryDatabaseBuilder(
            ApplicationProvider.getApplicationContext(), SyncStateDatabase::class.java
        ).allowMainThreadQueries().build()
        val repository = DiaryRepositoryImpl(diary.entryDao(), diary.notebookDao(), diary.tagDao())
        var cursor = 0L
        var openEntry: String? = null

        suspend fun sync() {
            cursor = SyncEngine(diary, sync.states(), api) { it == openEntry }.run(cursor).cursor
        }

        suspend fun write(id: String, content: String) = repository.saveEntry(
            (repository.getEntryByIdDirect(id) ?: DiaryEntry(id = id, title = "Title")).copy(content = content)
        )

        suspend fun text(id: String) = repository.getEntryByIdDirect(id)?.content
        suspend fun state(id: String) = sync.states().get(SyncState.ENTRY, id)
        fun close() {
            diary.close()
            sync.close()
        }
    }

    @Before
    fun setUp() = runBlocking {
        open += phone
        phone.repository.ensureDefaultNotebooks()
    }

    @After
    fun tearDown() = open.forEach { it.close() }

    @Test
    fun sendsTheWholeDiaryOnceAndThenOnlyChanges() = runBlocking {
        phone.write("a", "One #walk")
        phone.repository.saveEntry(DiaryEntry(id = "old", title = "Old", isArchived = true, mediaUris = listOf("/photo.jpg")))
        phone.sync()

        assertEquals(setOf("a", "old"), server.entries.keys)
        assertEquals(3, server.notebooks.size)
        assertEquals(listOf("walk"), server.entries.getValue("a").tags)
        assertEquals(true, server.entries.getValue("old").isArchived)
        assertEquals(1, server.entries.getValue("old").photoCount)

        val pushes = server.pushes
        phone.sync()
        phone.sync()
        assertEquals(pushes, server.pushes)

        phone.write("a", "Two")
        phone.sync()
        assertEquals(pushes + 1, server.pushes)
        assertEquals("Two", server.entries.getValue("a").content)
        assertEquals(emptyList<String>(), server.history)
    }

    @Test
    fun bringsClaudesWritingToThePhoneAndKeepsPhotos() = runBlocking {
        phone.repository.saveEntry(DiaryEntry(id = "a", title = "T", content = "Mine", mediaUris = listOf("/photo.jpg")))
        phone.sync()
        val mine = server.entries.getValue("a")
        server.claudeWrites(mine.copy(content = "Mine\n\nClaude's #idea", tags = listOf("idea")))
        server.claudeWrites(EntryRecord("new", title = "New", content = "Hello", notebookId = "default_personal", createdAt = 5, updatedAt = 6))
        val pushes = server.pushes
        phone.sync()

        val entry = phone.repository.getEntryByIdDirect("a")!!
        assertEquals("Mine\n\nClaude's #idea", entry.content)
        assertEquals(listOf("/photo.jpg"), entry.mediaUris)
        assertEquals(listOf("idea"), entry.tags)
        assertEquals("Hello", phone.text("new"))
        assertEquals(5L, phone.repository.getEntryByIdDirect("new")!!.createdAt)
        assertEquals("claude", phone.state("new")!!.lastEditedBy)
        assertEquals("Nothing is sent back", pushes, server.pushes)
    }

    @Test
    fun phoneWinsAConflictAndClaudesTextIsKept() = runBlocking {
        phone.write("a", "First")
        phone.sync()
        server.claudeWrites(server.entries.getValue("a").copy(content = "Claude's"))
        phone.write("a", "Phone's")
        phone.sync()

        assertEquals("Phone's", phone.text("a"))
        assertEquals("Phone's", server.entries.getValue("a").content)
        assertEquals(listOf("Claude's"), server.history)
    }

    @Test
    fun sendsDeletionsAndDoesNotBringTheEntryBack() = runBlocking {
        phone.write("a", "One")
        phone.write("b", "Two")
        phone.sync()
        server.claudeWrites(server.entries.getValue("a").copy(content = "Claude's"))
        phone.repository.deleteEntry("a")
        phone.sync()
        phone.sync()

        assertEquals(true, server.entries.getValue("a").deleted)
        assertNull(phone.text("a"))
        assertEquals("Two", phone.text("b"))
    }

    @Test
    fun recoversWhenTheAnswerIsLost() = runBlocking {
        phone.write("a", "One")
        server.loseAnswer = true
        assertThrows(IOException::class.java) { runBlocking { phone.sync() } }
        server.loseAnswer = false
        phone.write("a", "Two")
        phone.sync()

        assertEquals("Two", phone.text("a"))
        assertEquals("Two", server.entries.getValue("a").content)
        val pushes = server.pushes
        phone.sync()
        assertEquals(pushes, server.pushes)
    }

    @Test
    fun leavesTheOpenEntryAloneUntilItCloses() = runBlocking {
        phone.write("a", "One")
        phone.sync()
        server.claudeWrites(server.entries.getValue("a").copy(content = "Claude's"))
        server.claudeWrites(EntryRecord("new", content = "Hello", notebookId = "default_personal"))
        phone.openEntry = "a"
        phone.sync()
        assertEquals("One", phone.text("a"))
        assertEquals("Hello", phone.text("new"))

        phone.openEntry = null
        phone.sync()
        assertEquals("Claude's", phone.text("a"))
    }

    @Test
    fun anEmptyDiaryNeverDeletesTheOnlineCopy() = runBlocking {
        repeat(12) { phone.write("e$it", "Text") }
        phone.sync()
        phone.repository.deleteEntries((0 until 12).map { "e$it" })

        assertThrows(SyncException::class.java) { runBlocking { phone.sync() } }
        assertEquals(0, server.entries.values.count { it.deleted })
    }

    @Test
    fun aNewPhoneGetsTheDiaryAndItsNotebooks() = runBlocking {
        phone.repository.saveNotebook(Notebook("trips", "Trips"))
        phone.repository.saveNotebook(phone.repository.getNotebookById("default_ideas")!!.copy(name = "Plans"))
        phone.repository.saveEntry(DiaryEntry(id = "a", title = "T", content = "Text", notebookId = "trips"))
        phone.sync()

        val second = Phone(server).also { open += it }
        second.repository.ensureDefaultNotebooks()
        second.sync()
        assertEquals("trips", second.repository.getEntryByIdDirect("a")?.notebookId)
        assertEquals("Plans", second.repository.getNotebookById("default_ideas")?.name)

        // Deleting a notebook on one phone moves its entries on the other.
        phone.repository.deleteNotebook("trips")
        phone.sync()
        second.sync()
        assertNull(second.repository.getNotebookById("trips"))
        assertEquals("default_personal", second.repository.getEntryByIdDirect("a")?.notebookId)
    }

    @Test
    fun acceptsOnlySecureServerAddresses() {
        assertEquals("https://diary.example.dev", serverAddress(" https://diary.example.dev/mcp "))
        assertEquals("https://diary.example.dev", serverAddress("https://diary.example.dev/"))
        assertNull(serverAddress("http://diary.example.dev"))
        assertNull(serverAddress("https://diary.example.dev/other"))
        assertNull(serverAddress("https://user@diary.example.dev"))
    }

    /** Runs when a server is given, as in the GitHub check. */
    @Test
    fun worksWithTheRealServer() = runBlocking {
        val address = System.getenv("DIARY_TEST_SERVER")
        assumeTrue(address != null)
        assertThrows(SyncException::class.java) { runBlocking { HttpSyncApi(address!!).connect("wrong") } }
        val token = HttpSyncApi(address!!).connect(System.getenv("DIARY_TEST_KEY")!!)
        val api = HttpSyncApi(address, token)

        val first = Phone(api).also { open += it }
        first.repository.ensureDefaultNotebooks()
        repeat(130) { first.write("e$it", "Text $it #tag ✨") }
        first.repository.deleteEntry("e0")
        first.sync()
        first.write("e1", "Changed")
        first.repository.deleteEntry("e2")
        first.sync()

        val second = Phone(api).also { open += it }
        second.repository.ensureDefaultNotebooks()
        second.sync()
        assertEquals(128, second.repository.getExportData().entries.size)
        assertEquals("Changed", second.text("e1"))
        assertEquals("Text 3 #tag ✨", second.text("e3"))
        assertNull(second.text("e2"))

        // The two phones conflict, and the text that loses is kept.
        first.write("e3", "From the first phone")
        first.sync()
        second.write("e3", "From the second phone")
        second.sync()
        assertEquals(listOf("From the first phone"), api.versions("e3").map { it.content })
        first.sync()
        assertEquals("From the second phone", first.text("e3"))
        assertEquals(true, first.state("e3")!!.hasHistory)

        api.setPaused(true)
        assertEquals(true, api.pull(second.cursor).paused)
        assertNotNull(first.text("e4"))

        api.erase()
        assertThrows(NotConnectedException::class.java) { runBlocking { api.pull(0) } }
        assertEquals(128, first.repository.getExportData().entries.size)
    }
}
