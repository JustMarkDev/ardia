package com.ardia.browser

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.security.KeyChain
import android.util.Log
import androidx.core.content.ContextCompat
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.Socket
import java.net.URL
import java.security.KeyStore
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager
import okhttp3.OkHttpClient

class SystemTrust(private val authorities: () -> KeyStore?) {
    private inner class Trusted {
        val manager: X509TrustManager by lazy {
            val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            factory.init(authorities())
            factory.trustManagers.filterIsInstance<X509TrustManager>().single()
        }

        fun sockets(): SSLSocketFactory = SSLContext.getInstance("TLS").apply { init(null, arrayOf(manager), null) }.socketFactory
    }

    private inner class CurrentSockets : SSLSocketFactory() {
        private var made: Pair<Trusted, SSLSocketFactory>? = null

        @Synchronized
        private fun current(): SSLSocketFactory {
            val now = trusted
            made?.let { (from, sockets) -> if (from === now) return sockets }
            return now.sockets().also { made = now to it }
        }

        override fun getDefaultCipherSuites(): Array<String> = current().defaultCipherSuites
        override fun getSupportedCipherSuites(): Array<String> = current().supportedCipherSuites
        override fun createSocket(): Socket = current().createSocket()
        override fun createSocket(socket: Socket, host: String, port: Int, autoClose: Boolean): Socket = current().createSocket(socket, host, port, autoClose)
        override fun createSocket(host: String, port: Int): Socket = current().createSocket(host, port)
        override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket = current().createSocket(host, port, localHost, localPort)
        override fun createSocket(host: InetAddress, port: Int): Socket = current().createSocket(host, port)
        override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket = current().createSocket(address, port, localAddress, localPort)
    }

    @Volatile
    private var trusted = Trusted()
    private val connections = CurrentSockets()

    fun changed() {
        trusted = Trusted()
    }

    fun client(): OkHttpClient.Builder = OkHttpClient.Builder().sslSocketFactory(CurrentSockets(), trusted.manager)

    fun open(url: URL): HttpURLConnection {
        val connection = url.openConnection() as? HttpURLConnection ?: throw IllegalArgumentException("only http and https addresses are allowed")
        if (connection is HttpsURLConnection) connection.sslSocketFactory = connections
        return connection
    }

    companion object {
        private const val TAG = "ArdiaTrust"
        private const val ANDROID_AUTHORITIES = "AndroidCAStore"
        private const val SYSTEM_ALIAS = "system:"
        private val system = SystemTrust { if (System.getProperty("java.vm.name") == "Dalvik") systemOnly { KeyStore.getInstance(ANDROID_AUTHORITIES).apply { load(null) } } else null }

        fun client(): OkHttpClient.Builder = system.client()

        fun open(url: URL): HttpURLConnection = system.open(url)

        fun watch(context: Context) {
            val changes = object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) = system.changed()
            }
            ContextCompat.registerReceiver(context, changes, IntentFilter(KeyChain.ACTION_TRUST_STORE_CHANGED), ContextCompat.RECEIVER_NOT_EXPORTED)
        }

        fun systemOnly(open: () -> KeyStore): KeyStore {
            val kept = KeyStore.getInstance(KeyStore.getDefaultType()).apply { load(null) }
            try {
                val all = open()
                for (alias in all.aliases()) if (alias.startsWith(SYSTEM_ALIAS)) kept.setCertificateEntry(alias, all.getCertificate(alias) ?: continue)
            } catch (error: Exception) {
                Log.w(TAG, "the certificate store couldn't be read", error)
            }
            return kept
        }
    }
}
