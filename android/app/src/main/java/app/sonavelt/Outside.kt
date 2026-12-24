// Addresses other people chose, like the desktop's outside.rs: the radio directory lets anyone add a station, with any
// address for its stream, its logo and its website. Those lead to the internet only, never into the network the phone is in.
package app.sonavelt

import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.IOException
import java.net.Inet4Address
import java.net.InetAddress
import java.net.Proxy
import java.util.concurrent.TimeUnit

/** A web address: the player would open a file just as well. */
fun isWeb(url: String) = url.startsWith("https://") || url.startsWith("http://")

object Outside {
    /** Asks only computers on the internet. Checked on the connection itself, so a name or a redirect that leads inside is refused too. */
    private val http by lazy {
        OkHttpClient.Builder().callTimeout(20, TimeUnit.SECONDS).connectTimeout(10, TimeUnit.SECONDS).readTimeout(10, TimeUnit.SECONDS)
            .addNetworkInterceptor { chain ->
                val route = chain.connection()!!.route()
                if (route.proxy.type() == Proxy.Type.DIRECT && !isPublic(route.socketAddress.address)) throw IOException("Not an address on the internet")
                chain.proceed(chain.request())
            }.build()
    }

    /** Up to 8 MB of a URL's body; null when it is longer, refused or didn't arrive whole. */
    fun bytes(url: String): ByteArray? = runCatching {
        http.newCall(Request.Builder().url(url).header("User-Agent", BROWSER_UA).build()).execute().use { r ->
            val body = r.body.source()
            if (!r.isSuccessful || body.request(MAX + 1)) null else body.readByteArray()
        }
    }.getOrNull()

    private const val MAX = 8L shl 20

    /** Not this phone, its network or a private one. 198.18.0.0/15 is let through: some VPN apps answer every name with it. */
    fun isPublic(ip: InetAddress): Boolean {
        val b = ip.address.map { it.toInt() and 0xff }
        if (ip is Inet4Address) {
            val shared = b[0] == 100 && b[1] in 64..127
            return !(b[0] == 0 || b[0] >= 224 || shared || ip.isLoopbackAddress || ip.isSiteLocalAddress || ip.isLinkLocalAddress)
        }
        fun v4(at: Int) = isPublic(InetAddress.getByAddress(ip.address.copyOfRange(at, at + 4)))
        return when {
            // an IPv4 address in IPv6 clothes: compatible (with :: and ::1), mapped, translated and 6to4
            b.take(12).all { it == 0 } || b.take(10).all { it == 0 } && b[10] == 0xff && b[11] == 0xff -> v4(12)
            b.take(12) == listOf(0, 0x64, 0xff, 0x9b, 0, 0, 0, 0, 0, 0, 0, 0) -> v4(12)
            b[0] == 0x20 && b[1] == 0x02 -> v4(2)
            // of the rest only 2000::/3 is the internet
            else -> b[0] and 0xe0 == 0x20
        }
    }
}
