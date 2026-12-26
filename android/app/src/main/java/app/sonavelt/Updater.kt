// Self-update from GitHub releases, like the desktop's updater.rs: find a newer tag with an Android
// build, download it, hand it to the system installer. Android only accepts it if it's signed with
// the same key as the installed app, so a tampered download can't replace Sonavelt.
package app.sonavelt

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.File

object Updater {
    private const val REPO = "Agapenordev/sonavelt"
    /** Release asset holding the APK; desktop releases without one aren't updates for this app. */
    const val ASSET = "sonavelt-android.apk"

    data class Release(val version: String, val url: String, val notes: List<String> = emptyList())

    /** The latest release if it's newer than this build and has an APK; null when up to date. Throws when GitHub can't be reached. */
    fun check(): Release? {
        val c = open("https://api.github.com/repos/$REPO/releases/latest", 10_000, mapOf("Accept" to "application/vnd.github+json"))
        try {
            if (c.responseCode == 404) return null // no releases yet
            if (c.responseCode >= 400) error("Couldn't reach GitHub (${c.responseCode})")
            val j = JSONObject(c.inputStream.bufferedReader().readText())
            val version = j.optString("tag_name").removePrefix("v")
            if (!newer(version, VERSION)) return null
            val assets = j.optJSONArray("assets") ?: return null
            val url = (0 until assets.length()).map { assets.getJSONObject(it) }.firstOrNull { it.optString("name") == ASSET }?.optString("browser_download_url")
            // the update must come over https: the cleartext rules no longer stop a plain http address
            return url?.takeIf { it.startsWith("https://") }?.let { Release(version, it, notes(j.optString("body"))) }
        } finally { c.disconnect() }
    }

    /** Download the APK into the cache, refusing anything that isn't a whole APK (an error page, a cut-off file). */
    fun download(ctx: Context, r: Release): File {
        val f = File(File(ctx.cacheDir, "updates").apply { mkdirs() }, "sonavelt.apk")
        val c = open(r.url, 30_000)
        try {
            if (c.responseCode >= 400) error("Download failed (${c.responseCode})")
            val len = c.contentLengthLong
            c.inputStream.use { input -> f.outputStream().use { input.copyTo(it) } }
            val zip = f.inputStream().use { s -> ByteArray(2).also { s.read(it) } }.contentEquals(byteArrayOf('P'.code.toByte(), 'K'.code.toByte()))
            if (f.length() < 1 shl 20 || (len > 0 && f.length() != len) || !zip) {
                f.delete()
                error("The download wasn't a valid Sonavelt build")
            }
        } finally { c.disconnect() }
        return f
    }

    /** Why Android would refuse this update, which it only calls "App not installed"; null when it should go in. */
    fun refusal(ctx: Context, apk: File): String? {
        val pm = ctx.packageManager
        val flag = PackageManager.GET_SIGNING_CERTIFICATES
        fun keys(p: PackageInfo?) = p?.signingInfo?.apkContentsSigners?.map { it.toCharsString() }?.toSet()
        return refusal(runCatching { keys(pm.getPackageInfo(ctx.packageName, flag)) }.getOrNull(), runCatching { keys(pm.getPackageArchiveInfo(apk.path, flag)) }.getOrNull())
    }

    /** Keys that couldn't be read are left for Android to judge. */
    fun refusal(installed: Set<String>?, update: Set<String>?): String? =
        if (installed.isNullOrEmpty() || update.isNullOrEmpty() || installed == update) null
        else "Android won't update this copy, it was signed with another key. Sync your library, remove Sonavelt and install it from GitHub"

    /** Open the system installer on the APK; Android asks the user to allow installs from Sonavelt the first time. */
    fun install(ctx: Context, apk: File) {
        val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.files", apk)
        ctx.startActivity(
            Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
        )
    }

    /** What changed in this build, from its CHANGELOG.md section (put in at build time). */
    val whatsNew: List<String> by lazy { notes(BuildConfig.CHANGES) }

    /** The lines under `## version` in a changelog. */
    fun changes(changelog: String, version: String): List<String> =
        "\n$changelog".split("\n## ").drop(1).firstOrNull { it.trim().split(Regex("\\s+")).firstOrNull() == version }?.let(::notes).orEmpty()

    /** The points of a release's notes: its `- ` or `* ` lines, without GitHub's "by @someone in <link>". */
    fun notes(text: String): List<String> = text.lines().mapNotNull { l ->
        val t = l.trim()
        (t.removePrefix("- ").takeIf { it != t } ?: t.removePrefix("* ").takeIf { it != t })?.substringBefore(" by @")?.trim()?.takeIf { it.isNotEmpty() }
    }

    /** Numeric dotted-version comparison: is `a` newer than `b`? */
    fun newer(a: String, b: String): Boolean {
        fun parse(v: String) = v.split('.').map { it.toLongOrNull() ?: 0L }
        val (x, y) = parse(a) to parse(b)
        if (x.none { it > 0 }) return false
        for (i in 0 until maxOf(x.size, y.size)) {
            val d = x.getOrElse(i) { 0 }.compareTo(y.getOrElse(i) { 0 })
            if (d != 0) return d > 0
        }
        return false
    }
}

sealed interface Update {
    data object Idle : Update
    data object Checking : Update
    data object UpToDate : Update
    data class Available(val release: Updater.Release) : Update
    data class Installing(val version: String) : Update
    data class Failed(val message: String) : Update
}
