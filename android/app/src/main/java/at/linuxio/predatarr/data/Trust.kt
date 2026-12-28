package at.linuxio.predatarr.data

import android.annotation.SuppressLint
import java.security.KeyStore
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.Base64
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager
import okhttp3.internal.tls.OkHostnameVerifier

/** The server's certificate as somebody can compare it with what a browser on another device shows. */
data class Seen(val fingerprint: String, /** What is kept if it is right. */ val pin: String)

/**
 * Which certificates count. First those Android knows or the phone's owner has installed. A predatarr that makes its own
 * certificate has none of these, so somebody compares its fingerprint once, and from then on that [pin] counts as well: the hash
 * of the public key, which predatarr keeps when it renews the certificate.
 */
@SuppressLint("CustomX509TrustManager") // it adds one key that a person has compared to what the phone trusts, and takes nothing else
class Trust(private val pin: String?, private val phone: X509TrustManager = ofPhone()) : X509TrustManager, HostnameVerifier {
    /** What the server showed when it was refused. */
    @Volatile var refused: Seen? = null
        private set

    override fun checkServerTrusted(chain: Array<X509Certificate>, authType: String) {
        if (chain.isNotEmpty() && chain[0].pin() == pin) return
        try {
            phone.checkServerTrusted(chain, authType)
        } catch (e: CertificateException) {
            refused = chain.firstOrNull()?.seen()
            throw e
        }
    }

    /** A certificate with the known key is the known server, whatever name it is reached by. */
    override fun verify(host: String, session: javax.net.ssl.SSLSession): Boolean {
        val own = runCatching { session.peerCertificates.first() as X509Certificate }.getOrNull() ?: return false
        if (own.pin() == pin || OkHostnameVerifier.verify(host, own)) return true.also { refused = null }
        refused = own.seen()
        return false
    }

    override fun checkClientTrusted(chain: Array<X509Certificate>, authType: String) = throw CertificateException("no clients here")
    override fun getAcceptedIssuers(): Array<X509Certificate> = phone.acceptedIssuers

    fun sockets(): SSLSocketFactory = SSLContext.getInstance("TLS").apply { init(null, arrayOf(this@Trust), null) }.socketFactory

    companion object {
        fun ofPhone(): X509TrustManager = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).run {
            init(null as KeyStore?)
            trustManagers.firstNotNullOf { it as? X509TrustManager }
        }
    }
}

private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

fun X509Certificate.pin(): String = Base64.getEncoder().encodeToString(sha256(publicKey.encoded))

fun X509Certificate.seen() = Seen(sha256(encoded).joinToString(":") { "%02X".format(it) }, pin())
