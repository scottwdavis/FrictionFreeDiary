package com.frictionfree.diary.sync

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.frictionfree.diary.DiaryApplication
import com.frictionfree.diary.ui.screens.settings.SectionHeader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** What the connected edition adds to the app. The offline edition has an empty version of this object. */
object ConnectedEdition {
    const val ONBOARDING_PRIVACY =
        "Your diary stays on this phone unless you connect it to your own server, which lets Claude read and write entries."
    const val NETWORK_NOTE = "Goes online only to sync with your own server, if you connect one"

    /** The entry in the editor. Sync leaves it alone until it closes. */
    @Volatile
    var openEntryId: String? = null
        set(value) {
            field = value
            if (value == null) SyncManager.request()
        }

    fun start(app: DiaryApplication) = SyncManager.start(app)

    @Composable
    fun SettingsSection() {
        val status by SyncManager.status.collectAsState()
        SectionHeader(icon = Icons.Default.Share, title = "Claude Access")
        Card(
            shape = RoundedCornerShape(12.dp),
            colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface)
        ) {
            Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (status.connected) Connected(status) else Connect(status.problem)
            }
        }
    }

    @Composable
    fun EntryStatus(entryId: String, onRestore: (title: String, content: String) -> Unit) {
        val state by remember(entryId) { SyncManager.observe(entryId) }.collectAsState(initial = null)
        val byClaude = state?.lastEditedBy == "claude"
        val hasHistory = state?.hasHistory == true
        if (!byClaude && !hasHistory) return

        var showVersions by remember(entryId) { mutableStateOf(false) }
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (byClaude) {
                Text("Last edited by Claude", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
            }
            Spacer(Modifier.weight(1f))
            if (hasHistory) TextButton(onClick = { showVersions = true }) { Text("Earlier versions") }
        }
        if (showVersions) {
            VersionsDialog(entryId, onDismiss = { showVersions = false }) { version ->
                showVersions = false
                onRestore(version.title, version.content)
            }
        }
    }
}

@Composable
private fun Connect(lastProblem: String?) {
    val scope = rememberCoroutineScope()
    var address by remember { mutableStateOf("") }
    var ownerKey by remember { mutableStateOf("") }
    var connecting by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }

    Text(
        "Connecting copies your whole diary, including archived entries, to your own server. " +
                "Claude can then read entries, add new ones and edit them, and what it reads goes to Anthropic. " +
                "Photos stay on this phone.",
        style = MaterialTheme.typography.bodyMedium
    )
    Text(
        "Make a backup first with Export above.",
        style = MaterialTheme.typography.bodyMedium,
        fontWeight = FontWeight.SemiBold
    )
    OutlinedTextField(
        value = address,
        onValueChange = { address = it },
        label = { Text("Server address") },
        placeholder = { Text("https://") },
        singleLine = true,
        modifier = Modifier.fillMaxWidth()
    )
    OutlinedTextField(
        value = ownerKey,
        onValueChange = { ownerKey = it },
        label = { Text("Owner key") },
        singleLine = true,
        visualTransformation = PasswordVisualTransformation(),
        modifier = Modifier.fillMaxWidth()
    )
    (problem ?: lastProblem)?.let { Problem(it) }
    Button(
        enabled = !connecting && address.isNotBlank() && ownerKey.isNotBlank(),
        onClick = {
            connecting = true
            scope.launch {
                problem = SyncManager.connect(address, ownerKey)
                connecting = false
            }
        }
    ) { Text(if (connecting) "Connecting…" else "Connect") }
}

@Composable
private fun Connected(status: SyncStatus) {
    val scope = rememberCoroutineScope()
    var problem by remember { mutableStateOf<String?>(null) }
    var confirming by remember { mutableStateOf<Confirmation?>(null) }

    Column {
        Text(
            when {
                status.running -> "Syncing…"
                status.lastSync == null -> "Not synced yet"
                else -> "Synced " + DateUtils.getRelativeTimeSpanString(status.lastSync)
            },
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold
        )
        Text(status.address.orEmpty(), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    (problem ?: status.problem)?.let { Problem(it) }
    OutlinedButton(enabled = !status.running, onClick = { problem = null; SyncManager.request() }) { Text("Sync now") }

    HorizontalDivider()
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(modifier = Modifier.weight(1f)) {
            Text("Pause Claude's access", style = MaterialTheme.typography.titleMedium)
            Text(
                "Claude can't read or write anything while this is on. Your phone keeps syncing.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
        Switch(
            checked = status.paused,
            onCheckedChange = { paused -> scope.launch { problem = SyncManager.setPaused(paused) } }
        )
    }

    HorizontalDivider()
    TextButton(onClick = { confirming = Confirmation.STOP }) { Text("Stop syncing") }
    TextButton(onClick = { confirming = Confirmation.ERASE }) {
        Text("Erase the online copy", color = MaterialTheme.colorScheme.error)
    }

    confirming?.let { choice ->
        AlertDialog(
            onDismissRequest = { confirming = null },
            title = { Text(choice.title) },
            text = { Text(choice.explanation) },
            confirmButton = {
                TextButton(onClick = {
                    confirming = null
                    scope.launch {
                        when (choice) {
                            Confirmation.STOP -> SyncManager.stopSyncing()
                            Confirmation.ERASE -> problem = SyncManager.erase()
                        }
                    }
                }) { Text(choice.action) }
            },
            dismissButton = { TextButton(onClick = { confirming = null }) { Text("Cancel") } }
        )
    }
}

private enum class Confirmation(val title: String, val explanation: String, val action: String) {
    STOP(
        "Stop syncing?",
        "The online copy stays, and Claude can still read and change it. To prevent that, erase the online copy instead.",
        "Stop syncing"
    ),
    ERASE(
        "Erase the online copy?",
        "This removes every entry and earlier version from your server and stops syncing. The diary on this phone stays. " +
                "Cloudflare keeps its own recovery copy for up to 7 days.",
        "Erase"
    )
}

@Composable
private fun Problem(text: String) =
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)

@Composable
private fun VersionsDialog(entryId: String, onDismiss: () -> Unit, onRestore: (EntryVersion) -> Unit) {
    var versions by remember { mutableStateOf<List<EntryVersion>?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(entryId) {
        try {
            versions = SyncManager.versions(entryId)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            problem = (e as? SyncException)?.message ?: "Couldn't load the earlier versions. Check the connection."
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Earlier versions") },
        text = {
            Column(
                modifier = Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                problem?.let { Problem(it) }
                if (problem == null && versions == null) Text("Loading…")
                versions?.forEach { version ->
                    var expanded by remember(version) { mutableStateOf(false) }
                    val writer = if (version.editedBy == "claude") "Claude's version" else "Your version"
                    Text(
                        "$writer, replaced " + DateUtils.getRelativeTimeSpanString(version.savedAt),
                        style = MaterialTheme.typography.labelLarge
                    )
                    if (version.title.isNotBlank()) Text(version.title, fontWeight = FontWeight.SemiBold)
                    Text(
                        version.content,
                        maxLines = if (expanded) Int.MAX_VALUE else 6,
                        overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodyMedium
                    )
                    Row {
                        TextButton(onClick = { expanded = !expanded }) { Text(if (expanded) "Show less" else "Show all") }
                        TextButton(onClick = { onRestore(version) }) { Text("Use this version") }
                    }
                    HorizontalDivider()
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Close") } }
    )
}
