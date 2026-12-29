package com.frictionfree.diary.sync

import androidx.compose.runtime.Composable
import com.frictionfree.diary.DiaryApplication

/** The offline edition has no sync. The connected edition has its own version of this object. */
@Suppress("UNUSED_PARAMETER")
object ConnectedEdition {
    const val ONBOARDING_PRIVACY =
        "Zero internet permissions declared. Your thoughts never touch the cloud and strictly belong to you."
    const val NETWORK_NOTE = "Zero cloud accounts\n• Zero network permission declared (cannot leak data)"

    var openEntryId: String? = null

    fun start(app: DiaryApplication) = Unit

    @Composable
    fun SettingsSection() = Unit

    @Composable
    fun EntryStatus(entryId: String, onRestore: (title: String, content: String) -> Unit) = Unit
}
