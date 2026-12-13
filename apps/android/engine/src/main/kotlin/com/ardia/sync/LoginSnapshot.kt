package com.ardia.sync

data class SyncedProfile(val syncId: String, val name: String, val isDefault: Boolean, val loginsOwner: String?)

data class SyncedLogin(val origin: String, val username: String, val sealed: String)

data class SyncedLoginOwner(val owner: String, val logins: List<SyncedLogin>)
