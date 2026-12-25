package dev.ymemo.ymemo_mobile

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import dev.ymemo.ymemo_mobile.widget.Launch
import dev.ymemo.ymemo_mobile.widget.Locales
import java.io.File
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset
import java.util.UUID
import kotlin.concurrent.thread

/**
 * "Share to Ymemo" from another app: turns what was shared into a new-memo request for
 * [MainActivity] and gets out of the way.
 *
 * A trampoline rather than an intent filter on MainActivity, because a share starts its target
 * **in the sharing app's task**: a second MainActivity there would be a second Flutter engine
 * over the one vault. Relaunching with the same flags the widgets use hands the request to the
 * running app instead (`onNewIntent`), or starts it once.
 *
 * A shared picture is copied into the app's private cache here, while the read grant the
 * sharing app gave *this* activity is still good; Dart attaches it and deletes the copy. The
 * bytes cannot ride along in the intent — extras are capped well below a phone photo.
 */
class ShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val shared = intent
        if (shared?.action != Intent.ACTION_SEND) {
            finish()
            return
        }
        // Off the UI thread: the picture may still be on its way from a cloud album. The
        // activity stays until it is copied, since its read grant ends with it.
        thread {
            var text = shared.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty()
            var picture: File? = null
            var mime = shared.type.orEmpty()
            var lost = false
            stream(shared)?.let { uri ->
                mime = runCatching { contentResolver.getType(uri) }.getOrNull() ?: mime
                if (mime.startsWith("image/") || shared.type?.startsWith("image/") == true) {
                    picture = copyToCache(uri)
                    lost = picture == null
                } else {
                    val written = readText(uri)
                    lost = written == null
                    text = listOf(text, written.orEmpty()).filter { it.isNotBlank() }.joinToString("\n")
                }
            }
            val forward = Launch.intent(this, Launch.SHARE).apply {
                shared.getStringExtra(Intent.EXTRA_SUBJECT)?.let { putExtra(Launch.EXTRA_SUBJECT, it) }
                putExtra(Launch.EXTRA_TEXT, text)
                picture?.let {
                    putExtra(Launch.EXTRA_FILE, it.absolutePath)
                    putExtra(Launch.EXTRA_MIME, mime)
                }
            }
            runOnUiThread {
                if (lost) {
                    val said = Locales.localized(this).getString(R.string.share_failed)
                    Toast.makeText(applicationContext, said, Toast.LENGTH_LONG).show()
                }
                if (!isDestroyed && (!lost || text.isNotBlank())) startActivity(forward)
                finish()
            }
        }
    }

    /**
     * A shared text file's writing, or null when it cannot be read or is too long to hand on:
     * an intent carries under a megabyte. Not UTF-8 means a Korean Windows file, as a rule.
     */
    private fun readText(uri: Uri): String? = runCatching {
        val bytes = contentResolver.openInputStream(uri)!!.use { input ->
            val head = ByteArray(MAX_TEXT + 1)
            var size = 0
            while (size < head.size) {
                val read = input.read(head, size, head.size - size)
                if (read < 0) break
                size += read
            }
            head.copyOf(size)
        }
        check(bytes.size <= MAX_TEXT)
        val decoded = try {
            Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString()
        } catch (e: CharacterCodingException) {
            Charset.forName("x-windows-949").newDecoder().decode(ByteBuffer.wrap(bytes)).toString()
        }
        decoded.removePrefix("\uFEFF")
    }.getOrNull()

    private fun stream(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= 33) {
            intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(Intent.EXTRA_STREAM)
        }

    /**
     * The shared file in `cache/shared/`, or null if it could not be read. A copy nobody came
     * for (the app was closed at its lock screen) goes after a day, not whenever Android asks.
     */
    private fun copyToCache(uri: Uri): File? {
        val dir = File(cacheDir, "shared").apply { mkdirs() }
        val old = System.currentTimeMillis() - 24 * 60 * 60 * 1000L
        dir.listFiles()?.filter { it.lastModified() < old }?.forEach { it.delete() }
        val file = File(dir, UUID.randomUUID().toString())
        return runCatching {
            contentResolver.openInputStream(uri)!!.use { input ->
                file.outputStream().use { input.copyTo(it) }
            }
            file
        }.onFailure { file.delete() }.getOrNull()
    }

    private companion object {
        /** The longest text file taken in, in bytes. */
        const val MAX_TEXT = 200_000
    }
}
