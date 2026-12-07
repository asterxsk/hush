package com.asterxsk.hush

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.content.FileProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import org.json.JSONArray
import java.io.File
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.atomic.AtomicBoolean

data class AppRelease(
    val version: String,
    val tag: String,
    val publishedAt: String?,
    val notes: String,
    val apkUrl: String,
    val apkBytes: Long,
    val sha256: String? = null,
) {
    val hasApk: Boolean get() = apkUrl.isNotBlank()
}

enum class UpdatePhase { IDLE, CHECKING, CURRENT, AVAILABLE, FAILED }

data class UpdateState(
    val phase: UpdatePhase = UpdatePhase.IDLE,
    val installed: String = BuildConfig.VERSION_NAME,
    val releases: List<AppRelease> = emptyList(),
    val latest: AppRelease? = null,
    val selected: AppRelease? = null,
    val downloadedPath: String? = null,
    val downloadedVersion: String? = null,
    val progress: Float = 0f,
    val downloading: Boolean = false,
    val justChecked: Boolean = false,
    val message: String? = null,
) {
    val hasUpdate: Boolean
        get() = latest != null && installed.isNotBlank() && isNewerVersion(latest.version, installed)

    val busy: Boolean
        get() = phase == UpdatePhase.CHECKING || downloading
}

/**
 * Built-in GitHub release updater modeled after Accrue:
 * checks once when the app opens (never on periodic intervals), supports manual re-checks,
 * falls back to GitHub's Atom feed when the API is rate-limited, verifies SHA-256 / APK ZIP
 * integrity, and hands the downloaded APK to Android's package installer via FileProvider.
 */
object HushUpdater {
    const val REPO = "asterxsk/hush"
    const val MINIMUM_RELEASE = "0.1.3"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val startupChecked = AtomicBoolean(false)
    private var settleJob: Job? = null
    @Volatile
    private var apiBlockedUntilMs: Long = 0L

    val state = MutableStateFlow(UpdateState())

    fun checkOnceOnOpen(context: Context) {
        if (startupChecked.compareAndSet(false, true)) {
            check(context.applicationContext, silentIfCurrent = true)
        }
    }

    fun selectRelease(release: AppRelease) {
        val cur = state.value
        state.value = cur.copy(selected = release, message = null)
    }

    fun check(context: Context, silentIfCurrent: Boolean = false) {
        val cur = state.value
        if (cur.phase == UpdatePhase.CHECKING) return
        settleJob?.cancel()
        val installed = BuildConfig.VERSION_NAME
        state.value = cur.copy(
            phase = UpdatePhase.CHECKING,
            installed = installed,
            justChecked = false,
            message = if (silentIfCurrent) cur.message else null,
        )
        val appContext = context.applicationContext
        scope.launch(Dispatchers.IO) {
            try {
                val rows = fetchReleases(installed)
                val eligible = rows.filter {
                    it.hasApk && compareVersions(it.version, MINIMUM_RELEASE) >= 0
                }
                val latest = eligible.firstOrNull()
                val available = latest != null && installed.isNotBlank() && isNewerVersion(latest.version, installed)
                val existingDownload = state.value.downloadedPath?.takeIf { File(it).isFile }
                val existingVersion = if (existingDownload != null) state.value.downloadedVersion else null
                val nextSelected = if (available) latest else state.value.selected ?: latest

                state.value = state.value.copy(
                    phase = if (available) UpdatePhase.AVAILABLE else UpdatePhase.CURRENT,
                    installed = installed,
                    releases = eligible,
                    latest = latest,
                    selected = nextSelected,
                    downloadedPath = existingDownload,
                    downloadedVersion = existingVersion,
                    justChecked = !available && !silentIfCurrent,
                    message = when {
                        available -> null
                        silentIfCurrent -> null
                        else -> "No updates. You are on the latest build."
                    },
                )
                if (!available && !silentIfCurrent) {
                    settleJob = scope.launch {
                        delay(2000L)
                        val now = state.value
                        if (now.phase == UpdatePhase.CURRENT && now.justChecked) {
                            state.value = now.copy(justChecked = false, message = null)
                        }
                    }
                }
            } catch (e: HttpFailure) {
                if (silentIfCurrent) {
                    state.value = state.value.copy(phase = UpdatePhase.IDLE)
                } else {
                    val msg = if (e.rateLimited) {
                        "GitHub is limiting update checks${formatUntil(e.resetAtMs)}. Try again after that."
                    } else {
                        "GitHub answered HTTP ${e.status} while checking. Try again."
                    }
                    state.value = state.value.copy(phase = UpdatePhase.FAILED, message = msg)
                }
            } catch (_: IllegalArgumentException) {
                if (silentIfCurrent) {
                    state.value = state.value.copy(phase = UpdatePhase.IDLE)
                } else {
                    state.value = state.value.copy(
                        phase = UpdatePhase.FAILED,
                        message = "The release list came back unreadable. Try again.",
                    )
                }
            } catch (_: Throwable) {
                if (silentIfCurrent) {
                    state.value = state.value.copy(phase = UpdatePhase.IDLE)
                } else {
                    state.value = state.value.copy(
                        phase = UpdatePhase.FAILED,
                        message = "Could not reach GitHub. Check your connection and try again.",
                    )
                }
            }
            // Keep cache tidy without touching active download.
            val activePath = state.value.downloadedPath
            runCatching {
                updateDir(appContext).listFiles()?.forEach { file ->
                    if (file.name.endsWith(".part") && file.absolutePath != activePath) {
                        file.delete()
                    }
                }
            }
        }
    }

    fun download(context: Context, release: AppRelease) {
        val cur = state.value
        if (cur.downloading || !release.hasApk) return
        val appContext = context.applicationContext
        state.value = cur.copy(
            selected = release,
            downloading = true,
            progress = 0f,
            downloadedPath = null,
            downloadedVersion = null,
            message = null,
        )
        scope.launch(Dispatchers.IO) {
            val dir = updateDir(appContext)
            val target = File(dir, "Hush-${release.version}-android.apk")
            val part = File(dir, "Hush-${release.version}-android.apk.part")
            var conn: HttpURLConnection? = null
            try {
                dir.listFiles()?.forEach { stale ->
                    if (stale.isFile && (stale.name.endsWith(".apk") || stale.name.endsWith(".part")) && stale.absolutePath != target.absolutePath) {
                        runCatching { stale.delete() }
                    }
                }
                conn = openGetConnection(
                    release.apkUrl,
                    userAgent = "Hush/${state.value.installed}",
                    connectTimeoutMs = 20_000,
                    readTimeoutMs = 60_000,
                )
                val code = conn.responseCode
                if (code != HttpURLConnection.HTTP_OK) {
                    throw HttpFailure(code, null)
                }
                val headerLen = conn.contentLengthLong
                val total = if (headerLen > 0L) headerLen else release.apkBytes
                val digest = MessageDigest.getInstance("SHA-256")
                var received = 0L
                var shown = 0f
                conn.inputStream.use { input ->
                    part.outputStream().use { output ->
                        val buf = ByteArray(16 * 1024)
                        while (true) {
                            val read = input.read(buf)
                            if (read <= 0) break
                            output.write(buf, 0, read)
                            digest.update(buf, 0, read)
                            received += read
                            if (total > 0L) {
                                val next = (received.toFloat() / total.toFloat()).coerceIn(0f, 1f)
                                if (next - shown >= 0.01f || next >= 1f) {
                                    shown = next
                                    state.value = state.value.copy(progress = next)
                                }
                            }
                        }
                        output.flush()
                    }
                }
                if (target.exists()) target.delete()
                check(part.renameTo(target)) { "Could not save downloaded APK." }

                val expectedSha = release.sha256
                if (expectedSha != null) {
                    val actualSha = digest.digest().joinToString("") { "%02x".format(it) }
                    if (!actualSha.equals(expectedSha, ignoreCase = true)) {
                        target.delete()
                        state.value = state.value.copy(
                            downloading = false,
                            progress = 0f,
                            message = "The download came through damaged. Try again.",
                        )
                        return@launch
                    }
                }
                if (release.apkBytes > 0L && target.length() != release.apkBytes) {
                    target.delete()
                    state.value = state.value.copy(
                        downloading = false,
                        progress = 0f,
                        message = "The download is incomplete. Try again.",
                    )
                    return@launch
                }
                if (expectedSha == null && !looksLikeApk(target)) {
                    target.delete()
                    state.value = state.value.copy(
                        downloading = false,
                        progress = 0f,
                        message = "The download came through damaged. Try again.",
                    )
                    return@launch
                }
                state.value = state.value.copy(
                    downloading = false,
                    progress = 1f,
                    downloadedPath = target.absolutePath,
                    downloadedVersion = release.version,
                    message = null,
                )
            } catch (_: Throwable) {
                runCatching { part.delete() }
                runCatching { target.delete() }
                state.value = state.value.copy(
                    downloading = false,
                    progress = 0f,
                    downloadedPath = null,
                    downloadedVersion = null,
                    message = "The download did not finish. Try again.",
                )
            } finally {
                conn?.disconnect()
            }
        }
    }

    fun install(context: Context) {
        val path = state.value.downloadedPath
        if (path.isNullOrBlank()) return
        val file = File(path)
        if (!file.isFile) {
            state.value = state.value.copy(
                downloadedPath = null,
                downloadedVersion = null,
                message = "The download is gone. Download it again.",
            )
            return
        }
        val extraFlags = if (context is Activity) 0 else Intent.FLAG_ACTIVITY_NEW_TASK
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !context.packageManager.canRequestPackageInstalls()) {
            runCatching {
                context.startActivity(
                    Intent(
                        Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                        Uri.parse("package:${context.packageName}"),
                    ).addFlags(extraFlags),
                )
            }.onFailure {
                runCatching {
                    context.startActivity(Intent(Settings.ACTION_SECURITY_SETTINGS).addFlags(extraFlags))
                }
            }
            state.value = state.value.copy(
                message = "Allow Hush to install apps, then tap Install again.",
            )
            return
        }
        runCatching {
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or extraFlags)
            }
            context.startActivity(intent)
            state.value = state.value.copy(message = null)
        }.onFailure { err ->
            state.value = state.value.copy(
                message = err.message ?: "Android refused the installer.",
            )
        }
    }

    private fun updateDir(context: Context): File = File(context.cacheDir, "updates").apply { mkdirs() }

    private fun fetchReleases(installed: String): List<AppRelease> {
        val now = System.currentTimeMillis()
        if (apiBlockedUntilMs > now) {
            return fetchAtomReleases(installed)
        }
        return try {
            fetchApiReleases(installed)
        } catch (failure: HttpFailure) {
            if (!failure.rateLimited) throw failure
            apiBlockedUntilMs = failure.resetAtMs ?: (System.currentTimeMillis() + 5 * 60_000L)
            fetchAtomReleases(installed)
        }
    }

    private fun fetchApiReleases(installed: String): List<AppRelease> {
        val body = httpGetText(
            "https://api.github.com/repos/$REPO/releases?per_page=20",
            userAgent = "Hush-updater/$installed",
            headers = mapOf("Accept" to "application/vnd.github+json"),
        )
        return parseGithubReleasesJson(body)
    }

    private fun fetchAtomReleases(installed: String): List<AppRelease> {
        val body = httpGetText(
            "https://github.com/$REPO/releases.atom",
            userAgent = "Hush-updater/$installed",
        )
        val rows = parseAtomReleases(body, REPO)
        require(rows.isNotEmpty()) { "no releases in feed" }
        return rows
    }

    private fun openGetConnection(
        url: String,
        userAgent: String,
        headers: Map<String, String> = emptyMap(),
        connectTimeoutMs: Int = 15_000,
        readTimeoutMs: Int = 20_000,
    ): HttpURLConnection {
        var currentUrl = url
        repeat(6) {
            val conn = (URL(currentUrl).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                requestMethod = "GET"
                connectTimeout = connectTimeoutMs
                readTimeout = readTimeoutMs
                setRequestProperty("User-Agent", userAgent)
                headers.forEach { (k, v) -> setRequestProperty(k, v) }
            }
            val code = conn.responseCode
            if (code in listOf(301, 302, 303, 307, 308)) {
                val location = conn.getHeaderField("Location")
                conn.disconnect()
                if (location.isNullOrBlank()) throw HttpFailure(code, null)
                currentUrl = URL(URL(currentUrl), location).toString()
            } else {
                return conn
            }
        }
        throw HttpFailure(310, null)
    }

    private fun httpGetText(
        url: String,
        userAgent: String,
        headers: Map<String, String> = emptyMap(),
    ): String {
        val conn = openGetConnection(url, userAgent = userAgent, headers = headers)
        try {
            val code = conn.responseCode
            if (code != HttpURLConnection.HTTP_OK) {
                val resetSec = conn.getHeaderField("x-ratelimit-reset")?.toLongOrNull()
                val retrySec = conn.getHeaderField("retry-after")?.toLongOrNull()
                val resetAtMs = when {
                    resetSec != null -> resetSec * 1000L
                    retrySec != null -> System.currentTimeMillis() + retrySec * 1000L
                    else -> null
                }
                throw HttpFailure(code, resetAtMs)
            }
            return conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private class HttpFailure(val status: Int, val resetAtMs: Long?) : Exception("HTTP $status") {
        val rateLimited: Boolean get() = status == 403 || status == 429
    }
}

internal fun parseGithubReleasesJson(body: String): List<AppRelease> {
    val array = JSONArray(body)
    val rows = mutableListOf<AppRelease>()
    for (i in 0 until array.length()) {
        val row = array.optJSONObject(i) ?: continue
        if (row.optBoolean("draft", false) || row.optBoolean("prerelease", false)) continue
        val rawTag = row.optString("tag_name", "").trim()
        val version = rawTag.removePrefix("v").removePrefix("V")
        if (version.isEmpty()) continue
        val assets = row.optJSONArray("assets")
        var apkUrl = ""
        var apkBytes = 0L
        var sha256: String? = null
        if (assets != null) {
            for (j in 0 until assets.length()) {
                val asset = assets.optJSONObject(j) ?: continue
                val name = asset.optString("name", "")
                if (name.endsWith(".apk", ignoreCase = true)) {
                    apkUrl = asset.optString("browser_download_url", "")
                    apkBytes = asset.optLong("size", 0L)
                    val digest = asset.optString("digest", "").removePrefix("sha256:").trim()
                    sha256 = digest.takeIf { it.isNotEmpty() }
                    break
                }
            }
        }
        rows += AppRelease(
            version = version,
            tag = rawTag,
            publishedAt = row.optString("published_at", "").takeIf { it.isNotBlank() },
            notes = row.optString("body", "").trim(),
            apkUrl = apkUrl,
            apkBytes = apkBytes,
            sha256 = sha256,
        )
    }
    return rows.sortedWith { a, b -> compareVersions(b.version, a.version) }
}

internal fun parseAtomReleases(xml: String, repo: String = HushUpdater.REPO): List<AppRelease> {
    val entryRe = Regex("<entry>([\\s\\S]*?)</entry>")
    val hrefRe = Regex("<link rel=\"alternate\"[^>]*href=\"([^\"]+)\"")
    val updatedRe = Regex("<updated>([^<]+)</updated>")
    val contentRe = Regex("<content type=\"html\">([\\s\\S]*?)</content>")
    val rows = mutableListOf<AppRelease>()
    for (match in entryRe.findAll(xml)) {
        val body = match.groupValues[1]
        val href = hrefRe.find(body)?.groupValues?.get(1).orEmpty()
        if (!href.contains("/tag/")) continue
        val tag = href.substringAfterLast("/tag/").replace(Regex("[/\"]"), "").trim()
        val version = tag.removePrefix("v").removePrefix("V")
        if (version.isEmpty()) continue
        val updated = updatedRe.find(body)?.groupValues?.get(1)
        val content = contentRe.find(body)?.groupValues?.get(1).orEmpty()
        rows += AppRelease(
            version = version,
            tag = tag,
            publishedAt = updated,
            notes = htmlToPlainText(content),
            apkUrl = "https://github.com/$repo/releases/download/$tag/Hush-$version-android.apk",
            apkBytes = 0L,
            sha256 = null,
        )
    }
    return rows.sortedWith { a, b -> compareVersions(b.version, a.version) }
}

internal fun htmlToPlainText(html: String): String {
    val decoded = html
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</li>", "\n")
        .replace(Regex("<[^>]*>"), "")
    return decoded
        .lineSequence()
        .map { it.trim() }
        .filter { it.isNotEmpty() }
        .joinToString("\n")
}

internal fun compareVersions(a: String, b: String): Int {
    val left = versionParts(a)
    val right = versionParts(b)
    if (left == null && right == null) return 0
    if (left == null) return -1
    if (right == null) return 1
    for (i in 0 until 3) {
        val diff = left[i] - right[i]
        if (diff != 0) return diff
    }
    return 0
}

internal fun isNewerVersion(candidate: String, current: String): Boolean =
    compareVersions(candidate, current) > 0

private fun versionParts(version: String): IntArray? {
    val match = Regex("^v?(\\d+)\\.(\\d+)\\.(\\d+)").find(version.trim()) ?: return null
    return intArrayOf(
        match.groupValues[1].toInt(),
        match.groupValues[2].toInt(),
        match.groupValues[3].toInt(),
    )
}

internal fun looksLikeApk(file: File): Boolean {
    return runCatching {
        val length = file.length()
        if (length < 64L) return false
        RandomAccessFile(file, "r").use { raf ->
            val head = ByteArray(4)
            if (raf.read(head) < 4) return false
            if (head[0] != 0x50.toByte() || head[1] != 0x4B.toByte()) return false
            val tailStart = maxOf(0L, length - 65558L)
            val tailLen = (length - tailStart).toInt()
            val tail = ByteArray(tailLen)
            raf.seek(tailStart)
            raf.readFully(tail)
            for (i in tail.size - 22 downTo 0) {
                if (tail[i] == 0x50.toByte() &&
                    tail[i + 1] == 0x4B.toByte() &&
                    tail[i + 2] == 0x05.toByte() &&
                    tail[i + 3] == 0x06.toByte()
                ) {
                    return true
                }
            }
            false
        }
    }.getOrDefault(false)
}

internal fun shortReleaseNotes(notes: String): String {
    return notes
        .lineSequence()
        .map { it.trim() }
        .filter { it.isNotEmpty() && !it.startsWith("#") }
        .take(5)
        .joinToString("\n")
        .replace(Regex("[*_`]"), "")
}

internal fun formatReleaseDate(iso: String?): String? {
    if (iso.isNullOrBlank()) return null
    val patterns = listOf("yyyy-MM-dd'T'HH:mm:ss'Z'", "yyyy-MM-dd'T'HH:mm:ssXXX")
    for (pattern in patterns) {
        val parsed = runCatching {
            SimpleDateFormat(pattern, Locale.US).apply {
                timeZone = TimeZone.getTimeZone("UTC")
            }.parse(iso)
        }.getOrNull()
        if (parsed != null) {
            return SimpleDateFormat("MMM d, yyyy", Locale.getDefault()).format(parsed)
        }
    }
    return iso.take(10)
}

private fun formatUntil(resetAtMs: Long?): String {
    if (resetAtMs == null) return ""
    val fmt = SimpleDateFormat("HH:mm", Locale.getDefault())
    return " until ${fmt.format(Date(resetAtMs))}"
}
