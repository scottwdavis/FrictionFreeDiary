package com.frictionfree.diary.sync

import android.app.Activity
import android.app.Application
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.SharedPreferences
import android.os.Bundle
import android.util.Log
import androidx.room.Room
import com.frictionfree.diary.DiaryApplication
import com.frictionfree.diary.data.security.EncryptionHelper
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.IOException
import java.util.concurrent.TimeUnit

data class SyncStatus(
    val address: String? = null,
    val running: Boolean = false,
    val lastSync: Long? = null,
    val problem: String? = null,
    val paused: Boolean = false
) {
    val connected get() = address != null
}

/** Decides when to sync, and holds the connection to the owner's server. */
object SyncManager {
    private const val TAG = "SyncManager"
    private const val ADDRESS = "sync_address"
    private const val TOKEN = "sync_token"
    private const val CURSOR = "sync_cursor"
    private const val LAST_SYNC = "sync_last"
    private const val PAUSED = "sync_paused"
    private const val JOB_ID = 1

    private lateinit var app: DiaryApplication
    private val scope: CoroutineScope get() = app.applicationScope
    private val prefs: SharedPreferences by lazy { EncryptionHelper.getSecurePrefs(app) }
    private val states: SyncStateDao by lazy {
        Room.databaseBuilder(app, SyncStateDatabase::class.java, "sync_state.db").build().states()
    }
    private val oneAtATime = Mutex()

    val status = MutableStateFlow(SyncStatus())

    @OptIn(FlowPreview::class)
    fun start(application: DiaryApplication) {
        app = application
        scope.launch {
            status.value = SyncStatus(
                address = prefs.getString(ADDRESS, null),
                lastSync = prefs.getLong(LAST_SYNC, 0).takeIf { it > 0 },
                paused = prefs.getBoolean(PAUSED, false)
            )
            status.map { it.connected }.distinctUntilChanged().collectLatest { connected ->
                schedule(connected)
                if (!connected) return@collectLatest
                val diary = app.diaryRepository
                combine(diary.getAllEntries(false), diary.getAllEntries(true), diary.getAllNotebooks()) { _, _, _ -> }
                    .debounce(5_000)
                    .collect { sync() }
            }
        }
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityStarted(activity: Activity) = request()
            override fun onActivityCreated(activity: Activity, state: Bundle?) = Unit
            override fun onActivityResumed(activity: Activity) = Unit
            override fun onActivityPaused(activity: Activity) = Unit
            override fun onActivityStopped(activity: Activity) = request()
            override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) = Unit
            override fun onActivityDestroyed(activity: Activity) = Unit
        })
    }

    fun request() {
        if (status.value.connected) scope.launch { sync() }
    }

    fun observe(entryId: String): Flow<SyncState?> = states.observe(SyncState.ENTRY, entryId)

    /** Returns a problem to show, or null once connected. The first sync then runs by itself. */
    suspend fun connect(address: String, ownerKey: String): String? = withContext(NonCancellable) {
        val server = serverAddress(address) 
            ?: return@withContext "Enter the address of your diary server, starting with https://"
        attempt {
            oneAtATime.withLock {
                val token = HttpSyncApi(server).connect(ownerKey.trim())
                states.clear()
                prefs.edit().putString(ADDRESS, server).putString(TOKEN, token).remove(CURSOR).remove(LAST_SYNC).commit()
                status.value = SyncStatus(address = server)
            }
            request()
        }
    }

    suspend fun sync() {
        oneAtATime.withLock {
            val address = prefs.getString(ADDRESS, null) ?: return
            status.update { it.copy(running = true) }
            var tooLong = 0
            val problem = try {
                attempt {
                    val engine = SyncEngine(app.database, states, api()) { it == ConnectedEdition.openEntryId }
                    val result = try {
                        engine.run(prefs.getLong(CURSOR, 0))
                    } catch (e: NotConnectedException) {
                        forget()
                        throw e
                    }
                    val now = System.currentTimeMillis()
                    prefs.edit().putLong(CURSOR, result.cursor).putLong(LAST_SYNC, now).putBoolean(PAUSED, result.paused).apply()
                    tooLong = result.tooLong
                    status.value = SyncStatus(address = address, lastSync = now, paused = result.paused)
                }
            } finally {
                status.update { it.copy(running = false) }
            }
            status.update {
                it.copy(problem = problem ?: "$tooLong of your entries can't sync because they are too long.".takeIf { tooLong > 0 })
            }
        }
    }

    suspend fun setPaused(paused: Boolean): String? = attempt {
        api().setPaused(paused)
        prefs.edit().putBoolean(PAUSED, paused).apply()
        status.update { it.copy(paused = paused) }
    }

    /** Erases the online copy, then stops syncing so that it isn't sent again. The phone's diary is untouched. */
    suspend fun erase(): String? = withContext(NonCancellable) {
        attempt {
            oneAtATime.withLock {
                api().erase()
                forget()
            }
        }
    }

    suspend fun stopSyncing() = withContext(NonCancellable) { oneAtATime.withLock { forget() } }

    suspend fun versions(entryId: String): List<EntryVersion> = api().versions(entryId)

    private fun api() = HttpSyncApi(
        prefs.getString(ADDRESS, null) ?: throw NotConnectedException(),
        prefs.getString(TOKEN, null) ?: throw NotConnectedException()
    )

    private suspend fun forget() {
        states.clear()
        prefs.edit().remove(ADDRESS).remove(TOKEN).remove(CURSOR).remove(LAST_SYNC).remove(PAUSED).commit()
        status.value = SyncStatus()
    }

    private suspend fun attempt(work: suspend () -> Unit): String? = try {
        work()
        null
    } catch (e: CancellationException) {
        throw e
    } catch (e: SyncException) {
        e.message
    } catch (e: IOException) {
        "Couldn't reach the server. Check the connection. Sync tries again by itself."
    } catch (e: Exception) {
        Log.e(TAG, "Sync failed", e)
        "Sync didn't finish (${e.javaClass.simpleName}). It tries again by itself."
    }

    private fun schedule(connected: Boolean) {
        val scheduler = app.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        if (!connected) return scheduler.cancel(JOB_ID)
        if (scheduler.getPendingJob(JOB_ID) != null) return
        scheduler.schedule(
            JobInfo.Builder(JOB_ID, ComponentName(app, SyncJob::class.java))
                .setPeriodic(TimeUnit.HOURS.toMillis(1))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true)
                .build()
        )
    }
}

/** Accepts the connector address too, which ends in /mcp. Only https, so the diary is never sent in the clear. */
internal fun serverAddress(input: String): String? {
    val address = input.trim().trimEnd('/').removeSuffix("/mcp").trimEnd('/')
    return address.takeIf { Regex("https://[A-Za-z0-9.-]+(:[0-9]+)?").matches(it) }
}

/** Syncs about once an hour while the app is closed. */
class SyncJob : JobService() {
    private var job: Job? = null

    override fun onStartJob(params: JobParameters): Boolean {
        job = (application as DiaryApplication).applicationScope.launch {
            SyncManager.sync()
            jobFinished(params, false)
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        job?.cancel()
        return true
    }
}
