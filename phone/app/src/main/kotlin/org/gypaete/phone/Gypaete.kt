package org.gypaete.phone

import android.app.Application
import android.net.ConnectivityManager
import android.net.Network
import android.net.wifi.WifiManager
import android.os.Build
import android.provider.Settings
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.gypaete.core.Now
import org.gypaete.core.Phone
import org.gypaete.core.Trouble
import org.gypaete.core.Watcher

/** What the core says, for what draws it. */
sealed interface Core {
    data object Starting : Core

    data class Running(val phone: Phone) : Core

    data class Broken(val why: String) : Core
}

/** The application: the core, for as long as the process runs. */
class Gypaete : Application() {
    /** For what goes on when a page is left: an answer on its way. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val running = MutableStateFlow<Core>(Core.Starting)
    val core: StateFlow<Core> = running

    private val shown = MutableStateFlow(Now(emptyList(), emptyList(), emptyList()))
    val now: StateFlow<Now> = shown

    private var isSeen = false

    override fun onCreate() {
        super.onCreate()
        scope.launch { start() }
        ProcessLifecycleOwner.get().lifecycle.addObserver(
            object : DefaultLifecycleObserver {
                private val multicast by lazy {
                    val wifi = getSystemService(WifiManager::class.java)
                    wifi.createMulticastLock("gypaete").apply { setReferenceCounted(false) }
                }

                override fun onStart(owner: LifecycleOwner) {
                    isSeen = true
                    // Android drops what is said to everyone on the network
                    // unless it is asked not to.
                    runCatching { multicast.acquire() }
                    withPhone { it.rest(false) }
                }

                override fun onStop(owner: LifecycleOwner) {
                    isSeen = false
                    runCatching { multicast.release() }
                    withPhone { it.rest(true) }
                }
            },
        )
    }

    /** Has the core do something, away from the thread that draws. */
    fun withPhone(act: (Phone) -> Unit) {
        val phone = (running.value as? Core.Running)?.phone ?: return
        scope.launch(Dispatchers.Default) { act(phone) }
    }

    private suspend fun start() {
        val changed = Channel<Unit>(Channel.CONFLATED)
        val watcher = object : Watcher {
            override fun changed() {
                changed.trySend(Unit)
            }
        }
        val phone = try {
            withContext(Dispatchers.IO) { Phone.start(filesDir.path, name(), watcher) }
        } catch (trouble: Trouble) {
            running.value = Core.Broken(trouble.words())
            return
        }
        shown.value = withContext(Dispatchers.Default) { phone.now() }
        running.value = Core.Running(phone)
        // It went out of sight while the core started.
        if (!isSeen) withPhone { it.rest(true) }
        followTheNetwork(phone)
        for (change in changed) {
            shown.value = withContext(Dispatchers.Default) { phone.now() }
        }
    }

    private fun followTheNetwork(phone: Phone) {
        val networks = getSystemService(ConnectivityManager::class.java)
        networks.registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                private var before: Network? = networks.activeNetwork

                override fun onAvailable(network: Network) {
                    if (network != before) withPhone { phone.networkChanged() }
                    before = network
                }
            },
        )
    }

    /** What the computers are offered to call this phone. */
    private fun name(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL
}

fun Trouble.words(): String = when (this) {
    is Trouble.Said -> words
}
