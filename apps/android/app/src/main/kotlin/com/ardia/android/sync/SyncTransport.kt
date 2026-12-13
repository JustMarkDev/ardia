package com.ardia.android.sync

import com.ardia.mobile.SyncFolder

interface SyncTransport : SyncFolder {
    val accessLost: Boolean

    fun resume()

    fun cancelAll()

    fun hasAccess(): Boolean
}

sealed interface SyncLocation {
    val identity: String
    val name: String

    data class Folder(val place: SyncFolderPlace) : SyncLocation {
        override val identity: String get() = place.identity
        override val name: String get() = place.name
    }

    data class Drive(val account: String) : SyncLocation {
        override val identity: String get() = "drive:$account"
        override val name: String get() = NAME

        companion object {
            const val NAME = "Google Drive"
        }
    }
}
