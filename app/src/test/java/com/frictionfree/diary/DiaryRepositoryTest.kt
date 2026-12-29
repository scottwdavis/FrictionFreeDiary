package com.frictionfree.diary

import android.app.Application
import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import com.frictionfree.diary.data.local.DiaryDatabase
import com.frictionfree.diary.data.model.DiaryEntry
import com.frictionfree.diary.data.repository.DiaryRepositoryImpl
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

// A plain Application, because DiaryApplication opens the real encrypted database.
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = Application::class)
class DiaryRepositoryTest {

    private lateinit var database: DiaryDatabase
    private lateinit var repository: DiaryRepositoryImpl

    @Before
    fun setUp() = runBlocking {
        database = Room.inMemoryDatabaseBuilder(
            ApplicationProvider.getApplicationContext(),
            DiaryDatabase::class.java
        ).allowMainThreadQueries().build()
        repository = DiaryRepositoryImpl(
            database.entryDao(), database.notebookDao(), database.tagDao()
        )
        repository.ensureDefaultNotebooks()
    }

    @After
    fun tearDown() = database.close()

    @Test
    fun exportIncludesArchivedEntries() = runBlocking {
        repository.saveEntry(DiaryEntry(id = "current", title = "Current"))
        repository.saveEntry(DiaryEntry(id = "old", title = "Old", isArchived = true))

        val exported = repository.getExportData().entries.associate { it.id to it.isArchived }

        assertEquals(mapOf("current" to false, "old" to true), exported)
    }

    @Test
    fun editingNotebookKeepsItsEntries() = runBlocking {
        repository.saveEntry(DiaryEntry(id = "entry", title = "Entry", notebookId = "default_ideas"))
        val notebook = repository.getNotebookById("default_ideas")!!

        repository.saveNotebook(notebook.copy(name = "Plans"))

        assertEquals("Plans", repository.getNotebookById("default_ideas")?.name)
        assertEquals("default_ideas", repository.getEntryByIdDirect("entry")?.notebookId)
    }

    @Test
    fun entriesKeepTagsTheyShare() = runBlocking {
        repository.saveEntry(DiaryEntry(id = "first", content = "A #walk"))
        repository.saveEntry(DiaryEntry(id = "second", content = "Another #walk"))

        assertEquals(listOf("walk"), repository.getEntryByIdDirect("first")?.tags)
        assertEquals(listOf("walk"), repository.getEntryByIdDirect("second")?.tags)
    }
}
