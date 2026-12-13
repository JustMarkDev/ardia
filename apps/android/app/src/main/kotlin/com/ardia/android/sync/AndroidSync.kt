package com.ardia.android.sync

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import com.ardia.android.core.CoreStore
import com.ardia.mobile.CachedSyncView
import com.ardia.mobile.ChainStatus
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.CoreException
import com.ardia.mobile.FolderCheck
import com.ardia.mobile.HistoryRemoval
import com.ardia.mobile.HistoryScope
import com.ardia.mobile.LocalFile
import com.ardia.mobile.LocalStore
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.PhraseCheck
import com.ardia.mobile.Received
import com.ardia.mobile.ReceivedTab
import com.ardia.mobile.SyncAttention
import com.ardia.mobile.SyncCode
import com.ardia.mobile.SyncSession
import com.ardia.mobile.SyncStart
import com.ardia.mobile.SyncView
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.UrlKind
import com.ardia.mobile.UrlSource
import com.ardia.mobile.cleanTitle
import com.ardia.mobile.kit.asFlow
import com.ardia.mobile.phraseCheck
import com.ardia.mobile.syncCheckFolder
import com.ardia.mobile.syncEntropyOf
import com.ardia.mobile.syncNewDeviceId
import com.ardia.mobile.syncPrepareFresh
import com.ardia.mobile.syncStoreAt
import com.ardia.mobile.validateExternalUrl
import java.io.File
import java.util.Arrays
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

sealed interface SyncHealth {
    data object Off : SyncHealth
    data object Connecting : SyncHealth
    data class Ok(val syncedAtMs: Long?) : SyncHealth
    data object Offline : SyncHealth
    data object FolderProblem : SyncHealth
    data object NeedsReset : SyncHealth
    data object ChainMissing : SyncHealth
}

data class SyncState(
    val health: SyncHealth = SyncHealth.Off,
    val pairing: SyncPairing? = null,
    val view: SyncView? = null,
    val pending: ULong = 0u,
    val cycling: Boolean = false,
    val stopping: Boolean = false,
    val connecting: Boolean = false,
    val phraseAdded: Boolean = false,
    val problem: String? = null,
    val lastSyncedAtMs: Long? = null,
) {
    val isEnabled: Boolean get() = pairing != null
}

data class ReceivedTabNotice(val title: String, val url: String, val device: String, val deviceId: String, val spaceId: String?)

class AndroidSync(
    context: Context,
    private val store: CoreStore,
    private val scope: CoroutineScope,
    defaultDeviceName: String,
) {
    private val app = context.applicationContext
    private val resolver = app.contentResolver
    private val directory = File(app.noBackupFilesDir, "sync")
    private val stateDirectory = File(directory, "state")
    private val ledgerFile = File(directory, "inbox.json")
    private val pairingStore = SyncPairingStore(directory)
    private val vault = SyncKeyVault(File(directory, "keys"))
    private val defaultName = SyncPairing.cleanDeviceName(defaultDeviceName).ifEmpty { "Android" }

    private val stateFlow = MutableStateFlow(SyncState())
    val state: StateFlow<SyncState> = stateFlow.asStateFlow()

    private val receivedFlow = MutableSharedFlow<List<ReceivedTabNotice>>(extraBufferCapacity = 8)
    val received: SharedFlow<List<ReceivedTabNotice>> = receivedFlow.asSharedFlow()

    private var session: SyncSession? = null
    private var folder: DocumentSyncFolder? = null
    private var localStore: LocalStore? = null
    private var pendingEntropy: ByteArray? = null
    private var cycleJob: Job? = null
    private var cycleAgain = false
    private var lastCycleSucceeded = false
    private var starting: Job? = null
    private var retiring: Job? = null
    private var foregroundTimer: Job? = null
    private var events: Job? = null
    private var fetchedDue: List<String> = emptyList()

    val deviceName: String get() = stateFlow.value.pairing?.deviceName ?: defaultName

    suspend fun start() {
        starting?.let { return it.join() }
        val job = scope.launch { performStart() }
        starting = job
        job.join()
        if (session == null && starting === job) starting = null
    }

    suspend fun backgroundRefresh(deadlineMs: UInt): Boolean {
        if (session == null) start()
        if (session == null) return false
        return cycleNow(deadlineMs)
    }

    fun foregrounded() {
        scope.launch {
            if (session == null) start()
            cycleNow()
        }
        foregroundTimer?.cancel()
        foregroundTimer = scope.launch {
            while (isActive) {
                delay(FOREGROUND_INTERVAL_MS)
                cycleNow()
            }
        }
    }

    fun backgrounded() {
        foregroundTimer?.cancel()
        foregroundTimer = null
        scope.launch {
            if (session != null) cycleNow()
            SyncJobs.update(app, wanted = io { wantsBackground() }, flush = stateFlow.value.pending > 0u)
        }
    }

    fun cancelCycle() {
        session?.cancel()
        folder?.cancelAll()
        cycleJob?.cancel()
    }

    fun checkPhrase(text: String): PhraseCheck = phraseCheck(words(text))

    fun usePhrase(text: String): Boolean {
        val trimmed = text.take(MOST_PHRASE_CHARS)
        if (!checkPhrase(trimmed).isValid) return false
        val entropy = try {
            syncEntropyOf(words(trimmed).joinToString(" "))
        } catch (error: CoreException) {
            return false
        }
        pendingEntropy?.let { Arrays.fill(it, 0) }
        pendingEntropy = entropy
        stateFlow.update { it.copy(phraseAdded = true, problem = null) }
        return true
    }

    fun forgetPhrase() {
        pendingEntropy?.let { Arrays.fill(it, 0) }
        pendingEntropy = null
        stateFlow.update { it.copy(phraseAdded = false) }
    }

    suspend fun useFolder(treeUri: Uri): Boolean {
        val tree = treeUri.toString()
        val kept = io {
            try {
                resolver.takePersistableUriPermission(treeUri, READ_AND_WRITE)
                true
            } catch (error: SecurityException) {
                false
            }
        }
        if (!kept) return fail("Ardia can’t keep access to this folder. Choose another.")
        stateFlow.update { it.copy(connecting = true, problem = null) }
        try {
            val place = io { DocumentSyncFolder.locate(resolver, tree) }
            if (place == null) {
                releaseUnless(tree)
                return fail("Ardia can’t read this folder. Choose another.")
            }
            val pairing = stateFlow.value.pairing
            val current = session
            if (pairing != null && current != null) return changeFolder(place, pairing, current)
            if (pairing != null) {
                val key = io { vault.read(pairing.deviceId) }
                if (key is SyncKeyRead.Found) return reconnect(place, pairing, key.entropy)
            }
            val entropy = pendingEntropy
            if (entropy == null) {
                releaseUnless(tree)
                return fail("Add your recovery phrase first.")
            }
            return pair(place, entropy)
        } finally {
            stateFlow.update { it.copy(connecting = false) }
        }
    }

    fun setDeviceName(name: String) {
        val clean = SyncPairing.cleanDeviceName(name)
        val pairing = stateFlow.value.pairing ?: return
        if (clean.isEmpty() || clean == pairing.deviceName) return
        val updated = pairing.copy(deviceName = clean)
        scope.launch {
            if (io { pairingStore.save(updated) }) {
                stateFlow.update { it.copy(pairing = updated) }
                cycleNow()
            } else {
                fail("Ardia couldn’t save the new name. Try again.")
            }
        }
    }

    suspend fun send(url: String, title: String, toDeviceId: String, profileSyncId: String): Boolean {
        val current = session ?: return false
        val key = UUID.randomUUID().toString().lowercase()
        return try {
            current.send(url, title, toDeviceId, profileSyncId, key)
            scope.launch { cycleNow() }
            true
        } catch (error: CoreException) {
            Log.w(TAG, "sync.send ${describe(error)}")
            false
        }
    }

    suspend fun cycleNow(deadlineMs: UInt? = null): Boolean {
        if (session == null) return false
        cycleJob?.let { running ->
            cycleAgain = true
            running.join()
            return lastCycleSucceeded
        }
        val job = scope.launch {
            do {
                cycleAgain = false
                runCycle(deadlineMs)
            } while (cycleAgain && isActive)
        }
        cycleJob = job
        job.invokeOnCompletion { if (cycleJob === job) cycleJob = null }
        job.join()
        return lastCycleSucceeded
    }

    suspend fun stop(): Boolean {
        val pairing = stateFlow.value.pairing ?: return true
        stateFlow.update { it.copy(stopping = true) }
        try {
            foregroundTimer?.cancel()
            cancelCycle()
            cycleJob?.join()
            val current = session
            var landed = false
            if (current != null) {
                folder?.resume()
                val local = io { LocalBrowsingBuilder.build(store, deviceName, emptyList()) }
                landed = try {
                    current.stop(local)
                } catch (error: CoreException) {
                    Log.w(TAG, "sync.stop ${describe(error)}")
                    false
                }
                if (!landed) runCatching { current.retire() }
            }
            io {
                val pendingKept = !landed && SyncStopping.record(pairing, directory)
                if (!pendingKept) vault.delete(pairing.deviceId)
                if (landed) SyncStopping.ghost(pairing.ghosts, directory)
                pairingStore.remove()
                if (!pendingKept) release(pairing.treeUri)
            }
            closeSession()
            starting = null
            fetchedDue = emptyList()
            stateFlow.value = SyncState(phraseAdded = pendingEntropy != null)
            SyncJobs.update(app, wanted = io { wantsBackground() }, flush = false)
            return true
        } finally {
            stateFlow.update { it.copy(stopping = false) }
        }
    }

    private suspend fun performStart() {
        listen()
        val pairing = io { loadPairing() }
        if (pairing == null) {
            stateFlow.update { it.copy(health = SyncHealth.Off, pairing = null) }
            retirePending()
            SyncJobs.update(app, wanted = io { wantsBackground() }, flush = false)
            return
        }
        stateFlow.update { it.copy(pairing = pairing, health = SyncHealth.Connecting) }
        SyncJobs.update(app, wanted = true, flush = false)
        when (val key = io { vault.read(pairing.deviceId) }) {
            is SyncKeyRead.Found -> {
                if (!io { DocumentSyncFolder.hasPersistedAccess(resolver, pairing.treeUri) }) {
                    Arrays.fill(key.entropy, 0)
                    stateFlow.update { it.copy(health = SyncHealth.FolderProblem, problem = "Ardia lost access to the sync folder. Choose it again.") }
                    return
                }
                begin(pairing, key.entropy)
            }
            SyncKeyRead.Unavailable -> stateFlow.update { it.copy(health = SyncHealth.Offline) }
            SyncKeyRead.Missing, SyncKeyRead.Damaged -> stateFlow.update { it.copy(health = SyncHealth.NeedsReset) }
        }
    }

    private fun loadPairing(): SyncPairing? {
        val pairing = pairingStore.load() ?: return null
        if (SyncStopping.load(directory)?.pending?.deviceId == pairing.deviceId) {
            pairingStore.remove()
            return null
        }
        return pairing
    }

    private fun listen() {
        if (events != null) return
        events = scope.launch {
            store.core.events().asFlow().collect { event ->
                when (event) {
                    is CoreEvent.SyncNeedsAttention -> when (event.reason) {
                        SyncAttention.STATE_UNREADABLE -> stateFlow.update { it.copy(health = SyncHealth.NeedsReset) }
                        SyncAttention.CHAIN_MISSING -> stateFlow.update { it.copy(health = SyncHealth.ChainMissing) }
                    }
                    is CoreEvent.SyncStatusChanged -> stateFlow.update { current ->
                        val health = if (event.status == ChainStatus.UNAVAILABLE && current.health is SyncHealth.Ok) SyncHealth.Offline else current.health
                        current.copy(pending = event.pending, health = health)
                    }
                    else -> Unit
                }
            }
        }
    }

    private suspend fun stateStore(): LocalStore? {
        localStore?.let { return it }
        return io {
            stateDirectory.mkdirs()
            try {
                syncStoreAt(stateDirectory.absolutePath)
            } catch (error: CoreException) {
                Log.w(TAG, "sync.store ${describe(error)}")
                null
            }
        }?.also { localStore = it }
    }

    private suspend fun begin(pairing: SyncPairing, entropy: ByteArray) {
        val opened = DocumentSyncFolder(resolver, pairing.folder)
        try {
            val localState = stateStore()
            if (localState == null) {
                stateFlow.update { it.copy(health = SyncHealth.Offline) }
                return
            }
            val started = store.core.startSync(
                SyncStart(pairing.deviceId, entropy, pairing.folderIdentity, pairing.chainSeen),
                opened,
                localState,
            )
            closeSession()
            session = started.session
            folder = opened
            val cached = started.cached
            if (cached is CachedSyncView.Read) showView(cached.snapshot.view, cached.snapshot.syncedAtMs)
            stateFlow.update { it.copy(health = SyncHealth.Ok(it.lastSyncedAtMs)) }
        } catch (error: CoreException) {
            Log.w(TAG, "sync.start ${describe(error)}")
            stateFlow.update { it.copy(health = healthFor(error, opened) ?: SyncHealth.Offline) }
            return
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.start unexpected ${error.javaClass.simpleName}")
            stateFlow.update { it.copy(health = SyncHealth.Offline) }
            return
        } finally {
            Arrays.fill(entropy, 0)
        }
        cycleNow()
    }

    private suspend fun runCycle(deadlineMs: UInt?) {
        lastCycleSucceeded = false
        val current = session ?: return
        val currentFolder = folder
        currentFolder?.resume()
        stateFlow.update { it.copy(cycling = true) }
        try {
            val local = io { LocalBrowsingBuilder.build(store, deviceName, fetchedDue) }
            val cycle = current.cycle(local, false, deadlineMs)
            if (session !== current) return
            fetchedDue = cycle.visitsDue
            stateFlow.update { it.copy(pending = cycle.pending) }
            val pairing = stateFlow.value.pairing
            if (cycle.chainSeen && pairing != null && !pairing.chainSeen) {
                val updated = pairing.copy(chainSeen = true)
                if (io { pairingStore.save(updated) }) stateFlow.update { it.copy(pairing = updated) }
            }
            cycle.snapshot?.let { showView(it.view, it.syncedAtMs) }
            when (cycle.status) {
                ChainStatus.OK -> {
                    val now = System.currentTimeMillis()
                    stateFlow.update { it.copy(lastSyncedAtMs = now, health = SyncHealth.Ok(now)) }
                    lastCycleSucceeded = true
                }
                ChainStatus.MISSING -> stateFlow.update { it.copy(health = SyncHealth.ChainMissing) }
                ChainStatus.UNAVAILABLE -> stateFlow.update { it.copy(health = SyncHealth.Offline) }
            }
            val notices = openReceived(cycle.received, current)
            removeHistory(cycle.historyRemoved, current)
            if (notices.isNotEmpty()) receivedFlow.tryEmit(notices)
        } catch (error: CoreException) {
            Log.w(TAG, "sync.cycle ${describe(error)}")
            healthFor(error, currentFolder)?.let { health -> stateFlow.update { it.copy(health = health) } }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.cycle unexpected ${error.javaClass.simpleName}")
            stateFlow.update { it.copy(health = SyncHealth.Offline) }
        } finally {
            stateFlow.update { it.copy(cycling = false) }
        }
    }

    private suspend fun openReceived(received: List<ReceivedTab>, current: SyncSession): List<ReceivedTabNotice> {
        if (received.isEmpty()) return emptyList()
        val ledger = io { SyncInboxLedger.load(ledgerFile) }
        val held = store.tabs.snapshot().open.mapNotNullTo(HashSet()) { it.receivedKey }
        val handled = ArrayList<ReceivedTab>()
        val opened = ArrayList<String>()
        val notices = ArrayList<ReceivedTabNotice>()
        for (tab in received.take(MOST_RECEIVED)) {
            if (SyncInboxLedger.tab(tab.key) in ledger) {
                handled += tab
                continue
            }
            if (tab.key in held) {
                opened += SyncInboxLedger.tab(tab.key)
                handled += tab
                continue
            }
            when (val outcome = openTab(tab)) {
                ReceivedOpen.Refused -> handled += tab
                ReceivedOpen.Failed -> Unit
                is ReceivedOpen.Opened -> {
                    held += tab.key
                    handled += tab
                    opened += SyncInboxLedger.tab(tab.key)
                    notices += outcome.notice
                }
            }
        }
        if (opened.isNotEmpty()) {
            try {
                store.core.checkpoint()
            } catch (error: CoreException) {
                Log.w(TAG, "sync.received.commit ${describe(error)}")
                return notices
            }
            ledger.remember(opened)
            if (!io { ledger.save() }) {
                Log.w(TAG, "sync.received.ledger")
                return notices
            }
        }
        if (handled.isNotEmpty()) {
            try {
                current.acknowledge(handled)
            } catch (error: CoreException) {
                Log.w(TAG, "sync.received.ack ${describe(error)}")
            }
        }
        return notices
    }

    private sealed interface ReceivedOpen {
        data class Opened(val notice: ReceivedTabNotice) : ReceivedOpen
        data object Refused : ReceivedOpen
        data object Failed : ReceivedOpen
    }

    private fun openTab(tab: ReceivedTab): ReceivedOpen {
        val validated = try {
            validateExternalUrl(tab.url, UrlSource.SYNC)
        } catch (error: CoreException) {
            return ReceivedOpen.Refused
        }
        if (validated.kind != UrlKind.Web) return ReceivedOpen.Refused
        val title = cleanTitle(tab.title)
        val spaceId = tab.profileSyncId.ifEmpty { null }
        val request = OpenRequest(
            url = validated.url,
            title = title,
            origin = TabOrigin.SENT,
            isPrivate = false,
            after = null,
            selecting = false,
            spaceId = spaceId,
            received = Received(tab.key, tab.fromDevice.ifEmpty { null }),
            pinnedKey = null,
        )
        val result = store.apply(TabAction.Open(request)) ?: return ReceivedOpen.Failed
        if (result.opened == null) return ReceivedOpen.Refused
        return ReceivedOpen.Opened(ReceivedTabNotice(title, validated.url, tab.fromDevice, tab.fromDeviceId, spaceId))
    }

    private suspend fun removeHistory(removals: List<HistoryRemoval>, current: SyncSession) {
        if (removals.isEmpty()) return
        val done = removals.filter { deleteHistory(it) }
        if (done.isEmpty()) return
        try {
            current.acknowledgeRemovals(done)
        } catch (error: CoreException) {
            Log.w(TAG, "sync.removals.ack ${describe(error)}")
        }
    }

    private suspend fun deleteHistory(removal: HistoryRemoval): Boolean {
        val space = removal.profileSyncId
        val where = if (space == null) HistoryScope.Everywhere else HistoryScope.Space(space)
        return try {
            store.history.deleteUrls(removal.urls, where)
            if (removal.includesUnassigned && space != null) store.history.deleteUrls(removal.urls, HistoryScope.NoSpace)
            true
        } catch (error: CoreException) {
            Log.w(TAG, "sync.removals.delete ${describe(error)}")
            false
        }
    }

    private fun showView(view: SyncView, syncedAtMs: Long?) {
        stateFlow.update { it.copy(view = view, lastSyncedAtMs = syncedAtMs ?: it.lastSyncedAtMs) }
    }

    private suspend fun pair(place: SyncFolderPlace, entropy: ByteArray): Boolean {
        val probe = DocumentSyncFolder(resolver, place)
        when (io { syncCheckFolder(entropy, probe) }) {
            FolderCheck.MATCHES, FolderCheck.NO_SYNC_DATA -> Unit
            FolderCheck.MISMATCH -> {
                releaseUnless(place.treeUri)
                return fail("This folder belongs to a different recovery phrase.")
            }
            FolderCheck.UNAVAILABLE -> {
                releaseUnless(place.treeUri)
                return fail("Ardia can’t read this folder. Make sure it’s on this phone.")
            }
        }
        retirePending()
        val previous = stateFlow.value.pairing
        val localState = stateStore() ?: return fail("Ardia couldn’t finish connecting. Try again.")
        val paired = io {
            val deviceId = try {
                syncNewDeviceId()
            } catch (error: CoreException) {
                return@io null
            }
            if (!vault.write(deviceId, entropy)) return@io null
            val stopped = SyncStopping.load(directory)?.deviceIds ?: emptyList()
            val replaced = (previous?.let { listOf(it.deviceId) + it.ghosts } ?: emptyList()) + stopped
            val ghosts = SyncPairing.uniqueIds(replaced, excluding = deviceId)
            val pairing = SyncPairing(
                deviceId = deviceId,
                deviceName = deviceName,
                treeUri = place.treeUri,
                subfolder = place.subfolder,
                folderName = place.name,
                folderIdentity = place.identity,
                ghosts = ghosts,
            )
            val prepared = try {
                syncPrepareFresh(localState, deviceId, ghosts)
                true
            } catch (error: CoreException) {
                Log.w(TAG, "sync.prepare ${describe(error)}")
                false
            }
            if (!prepared || !pairingStore.save(pairing)) {
                vault.delete(deviceId)
                return@io null
            }
            for (id in stopped) if (id != deviceId) vault.delete(id)
            SyncStopping.clear(directory)
            previous?.let { if (it.treeUri != pairing.treeUri) release(it.treeUri) }
            pairing
        }
        if (paired == null) return fail("Ardia couldn’t finish connecting. Try again.")
        val copy = entropy.copyOf()
        forgetPhrase()
        stateFlow.update { it.copy(pairing = paired, problem = null, health = SyncHealth.Connecting) }
        SyncJobs.update(app, wanted = true, flush = false)
        begin(paired, copy)
        return true
    }

    private suspend fun reconnect(place: SyncFolderPlace, pairing: SyncPairing, entropy: ByteArray): Boolean {
        val probe = DocumentSyncFolder(resolver, place)
        if (io { syncCheckFolder(entropy, probe) } != FolderCheck.MATCHES) {
            Arrays.fill(entropy, 0)
            releaseUnless(place.treeUri)
            return fail("This folder doesn’t have your Mac’s sync data.")
        }
        val updated = pairing.copy(treeUri = place.treeUri, subfolder = place.subfolder, folderName = place.name, folderIdentity = place.identity)
        if (!io { pairingStore.save(updated) }) {
            Arrays.fill(entropy, 0)
            return fail("Ardia couldn’t save the folder. Try again.")
        }
        if (pairing.treeUri != updated.treeUri) io { release(pairing.treeUri) }
        stateFlow.update { it.copy(pairing = updated, problem = null, health = SyncHealth.Connecting) }
        begin(updated, entropy)
        return true
    }

    private suspend fun changeFolder(place: SyncFolderPlace, pairing: SyncPairing, current: SyncSession): Boolean {
        val key = io { vault.read(pairing.deviceId) }
        if (key !is SyncKeyRead.Found) {
            releaseUnless(place.treeUri)
            stateFlow.update { it.copy(health = SyncHealth.NeedsReset) }
            return fail("Ardia lost this phone’s sync key. Stop syncing, then connect again with your recovery phrase.")
        }
        val check = io { syncCheckFolder(key.entropy, DocumentSyncFolder(resolver, place)) }
        Arrays.fill(key.entropy, 0)
        if (check != FolderCheck.MATCHES) {
            releaseUnless(place.treeUri)
            return fail("This folder doesn’t have your Mac’s sync data.")
        }
        val moved = DocumentSyncFolder(resolver, place)
        try {
            current.changeFolder(moved, place.identity)
        } catch (error: CoreException) {
            Log.w(TAG, "sync.folder ${describe(error)}")
            releaseUnless(place.treeUri)
            return fail("Ardia couldn’t switch to this folder. Try again.")
        }
        val updated = pairing.copy(treeUri = place.treeUri, subfolder = place.subfolder, folderName = place.name, folderIdentity = place.identity)
        if (!io { pairingStore.save(updated) }) Log.w(TAG, "sync.folder.save")
        if (pairing.treeUri != updated.treeUri) io { release(pairing.treeUri) }
        folder = moved
        stateFlow.update { it.copy(pairing = updated, problem = null) }
        cycleNow()
        return true
    }

    private suspend fun retirePending() {
        retiring?.let { return it.join() }
        if (stateFlow.value.pairing != null) return
        val stopped = io { SyncStopping.load(directory)?.pending } ?: return
        val job = scope.launch { retire(stopped) }
        retiring = job
        job.join()
        retiring = null
    }

    private suspend fun retire(stopped: SyncPairing) {
        val key = io { vault.read(stopped.deviceId) }
        if (key !is SyncKeyRead.Found) {
            if (key == SyncKeyRead.Missing || key == SyncKeyRead.Damaged) io { SyncStopping.landed(stopped.deviceId, directory) }
            return
        }
        if (!io { DocumentSyncFolder.hasPersistedAccess(resolver, stopped.treeUri) }) {
            Arrays.fill(key.entropy, 0)
            return
        }
        val localState = stateStore()
        if (localState == null) {
            Arrays.fill(key.entropy, 0)
            return
        }
        io { runCatching { localState.remove(LocalFile.SNAPSHOT) } }
        val started = try {
            store.core.startSync(
                SyncStart(stopped.deviceId, key.entropy, stopped.folderIdentity, stopped.chainSeen),
                DocumentSyncFolder(resolver, stopped.folder),
                localState,
            )
        } catch (error: CoreException) {
            Log.w(TAG, "sync.retire.start ${describe(error)}")
            return
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            Log.e(TAG, "sync.retire.start unexpected ${error.javaClass.simpleName}")
            return
        } finally {
            Arrays.fill(key.entropy, 0)
        }
        started.session.use { retiringSession ->
            val landed = try {
                retiringSession.stop(LocalBrowsingBuilder.bare(stopped.deviceName))
            } catch (error: CoreException) {
                Log.w(TAG, "sync.retire.stop ${describe(error)}")
                false
            }
            if (!landed) {
                runCatching { retiringSession.retire() }
                return
            }
        }
        io {
            vault.delete(stopped.deviceId)
            SyncStopping.landed(stopped.deviceId, directory)
            if (stateFlow.value.pairing?.treeUri != stopped.treeUri) release(stopped.treeUri)
        }
    }

    private fun wantsBackground(): Boolean =
        stateFlow.value.pairing != null || SyncStopping.load(directory)?.pending != null

    private fun closeSession() {
        val closing = session
        session = null
        folder = null
        closing?.let { runCatching { it.close() } }
    }

    private fun healthFor(error: CoreException, current: DocumentSyncFolder?): SyncHealth? = when (error) {
        is CoreException.Cancelled -> null
        is CoreException.Sync -> when (error.code) {
            SyncCode.DAMAGED, SyncCode.STATE_UNREADABLE, SyncCode.BAD_KEYS, SyncCode.RETIRED -> SyncHealth.NeedsReset
            SyncCode.FOLDER_MISSING -> SyncHealth.FolderProblem
            SyncCode.FOLDER_UNAVAILABLE ->
                if (current != null && (current.accessLost || !current.hasAccess())) SyncHealth.FolderProblem else SyncHealth.Offline
            else -> SyncHealth.Offline
        }
        else -> SyncHealth.Offline
    }

    private fun fail(message: String): Boolean {
        stateFlow.update { it.copy(problem = message) }
        return false
    }

    private suspend fun releaseUnless(treeUri: String) {
        if (stateFlow.value.pairing?.treeUri == treeUri) return
        io { release(treeUri) }
    }

    private fun release(treeUri: String) {
        if (pairingStore.load()?.treeUri == treeUri) return
        if (SyncStopping.load(directory)?.pending?.treeUri == treeUri) return
        try {
            resolver.releasePersistableUriPermission(Uri.parse(treeUri), READ_AND_WRITE)
        } catch (error: SecurityException) {
        }
    }

    private suspend fun <T> io(block: suspend () -> T): T = withContext(Dispatchers.IO) { block() }

    companion object {
        private const val TAG = "ArdiaSync"
        const val FOREGROUND_INTERVAL_MS = 60_000L
        private const val MOST_RECEIVED = 64
        private const val MOST_PHRASE_CHARS = 1024
        private const val MOST_WORDS = 64
        const val READ_AND_WRITE = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION

        private fun words(text: String): List<String> =
            text.take(MOST_PHRASE_CHARS).split(Regex("\\s+")).filter(String::isNotEmpty).take(MOST_WORDS)

        private fun describe(error: CoreException): String = when (error) {
            is CoreException.Sync -> "sync ${error.code.name}"
            is CoreException.Storage -> "storage ${error.code.name}"
            else -> error.javaClass.simpleName
        }
    }
}
