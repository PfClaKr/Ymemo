package dev.ymemo.ymemo_mobile

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.view.WindowManager
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import dev.ymemo.ymemo_mobile.widget.Launch
import dev.ymemo.ymemo_mobile.widget.WidgetStore
import dev.ymemo.ymemo_mobile.widget.Widgets
import io.flutter.embedding.android.FlutterFragmentActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import kotlin.concurrent.thread

/** A provider of our own: two of the same class under different authorities clash. */
class OpenedFiles : FileProvider()

/**
 * The things Dart cannot do for itself.
 *
 * **Where the sync daemon's executable is.** Since Android 10 an app may only execute a binary
 * from its native library directory, so syncthing ships as `libsyncthing.so` in `jniLibs/` and
 * runs from wherever the installer unpacked it. `applicationInfo.nativeLibraryDir` is
 * per-install and per-ABI and no plugin exposes it. `null` means this build has no daemon, and
 * Dart then runs local-only rather than failing.
 *
 * **Hiding the window from the app switcher** (`FLAG_SECURE`). Android screenshots an app as
 * it leaves, and that thumbnail would show whatever memo was open. The flag follows the
 * "lock when the app is left" setting: someone who turned that off has chosen convenience,
 * and hiding their thumbnail anyway would be deciding for them.
 *
 * **Opening a link.** The update notice points at the release page, which needs an intent.
 *
 * **Hearing the LAN pairing broadcast.** The wifi stack drops packets that are not addressed
 * to this device unless a multicast lock is held, which would silently cost us every pairing
 * request from the other device. The lock is held only while the pairing screen is open — it
 * keeps the wifi radio from sleeping, so it is not something to leave on.
 *
 * It is a `FlutterFragmentActivity` rather than the template's `FlutterActivity` for one
 * reason: `local_auth` puts up a `BiometricPrompt`, which is a fragment and needs a
 * `FragmentActivity` to attach to. Nothing else here depends on the difference.
 *
 * **Whether this network costs money.** "Sync only on Wi-Fi" needs to know, and the answer
 * changes while the app runs — walking out of the house is exactly the moment it matters. So
 * there is both a question (`isUnmetered`) and a subscription: a `NetworkCallback` pushes
 * `networkChanged` whenever the answer flips. It is asked as *unmetered*, not as *Wi-Fi*,
 * because that is the thing that actually costs the user: a tethered hotspot is Wi-Fi and
 * charges by the byte, and an unlimited plan is mobile data and does not.
 *
 * **The home-screen widgets.** They are drawn by the launcher while the app is closed, so
 * they read a snapshot the app publishes rather than the vault (see `widget/Snapshot.kt`);
 * `widgetPublish` is Dart handing over a new one. In the other direction a tapped widget
 * starts this activity with an action in its extras, which Dart collects with
 * `takeWidgetAction` at startup and is handed through `widgetAction` while it is running.
 */
class MainActivity : FlutterFragmentActivity() {
    private companion object {
        /** Tells our own "save as" result apart from anything else the activity is handed. */
        const val SAVE_AS_REQUEST = 0x5A5E

        /** The same for a file being picked. */
        const val PICK_REQUEST = 0x5A5F
    }

    private val channelName = "dev.ymemo/native"
    private var multicastLock: WifiManager.MulticastLock? = null
    private var channel: MethodChannel? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    /**
     * What a widget or launcher shortcut asked for, until Dart comes to collect it.
     *
     * Read off the launch intent here rather than pushed at Dart, because at this point the
     * Dart side has not run a line: `takeWidgetAction` is the first thing it asks for.
     */
    private var pendingAction: Map<String, String>? = null

    /**
     * What to do with the place the user names, off the UI thread, and the Dart call waiting
     * for its answer. The system's own "save as" runs as a separate activity, so a photo's
     * bytes sit in here across it, and are dropped whichever way it goes.
     */
    private var pendingSave: ((Uri) -> Any)? = null
    private var pendingSaveResult: MethodChannel.Result? = null

    /** The Dart call waiting for a file to be picked. */
    private var pendingPick: MethodChannel.Result? = null

    /** The file Dart was last given to write; see [openForDart]. */
    private var created: Uri? = null

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        channel = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, channelName).also {
            it.setMethodCallHandler { call, result ->
                when (call.method) {
                    "syncBinaryPath" -> result.success(syncBinaryPath())
                    "deviceName" -> result.success(deviceName())
                    "openUrl" -> result.success(openUrl(call.arguments as? String))
                    "viewFile" -> result.success(viewFile(call.arguments as? String))
                    "pickFile" -> pickFile(result)
                    "setSecure" -> {
                        setSecure(call.arguments as? Boolean ?: false)
                        result.success(null)
                    }
                    "isUnmetered" -> result.success(isUnmetered())
                    "acquireMulticastLock" -> result.success(acquireMulticastLock())
                    "releaseMulticastLock" -> {
                        releaseMulticastLock()
                        result.success(null)
                    }
                    "widgetPublish" -> {
                        publishToWidgets(call.arguments as? String)
                        result.success(null)
                    }
                    "widgetPinned" -> result.success(Widgets.pinned(applicationContext))
                    "takeWidgetAction" -> {
                        result.success(pendingAction)
                        pendingAction = null
                    }
                    "saveAs" -> saveAs(
                        call.argument<String>("name") ?: "photo",
                        call.argument<String>("mime") ?: "application/octet-stream",
                        call.argument<ByteArray>("bytes") ?: ByteArray(0),
                        result,
                    )
                    "createFile" -> pickPlace(
                        call.argument<String>("name") ?: "file",
                        call.argument<String>("mime") ?: "",
                        result,
                        ::openForDart,
                    )
                    "discardFile" -> {
                        discardCreated()
                        result.success(null)
                    }
                    "toJpeg" -> toJpeg(call.arguments as? ByteArray ?: ByteArray(0), result)
                    "shareText" -> result.success(
                        shareText(call.argument<String>("title") ?: "", call.argument<String>("text") ?: ""),
                    )
                    else -> result.notImplemented()
                }
            }
        }
    }

    /** Hands a photo to the system's own file picker: "save as", not "download". */
    private fun saveAs(name: String, mime: String, bytes: ByteArray, result: MethodChannel.Result) =
        pickPlace(name, mime, result) { uri -> if (writeTo(uri, bytes)) "saved" else "failed" }

    /**
     * Asks where a file should go, and answers with what [then] makes of the place.
     *
     * `ACTION_CREATE_DOCUMENT` is the whole of the permission story — the user names the
     * place, and the app writes to the one Uri they chose. Nothing is asked for, and nothing
     * outside that file is reachable.
     */
    private fun pickPlace(
        name: String,
        mime: String,
        result: MethodChannel.Result,
        then: (Uri) -> Any,
    ) {
        if (pendingSaveResult != null) {
            // A second dialog would strand the first call, which Dart is still awaiting.
            result.success("failed")
            return
        }
        pendingSave = then
        pendingSaveResult = result
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mime.ifEmpty { "application/octet-stream" }
            putExtra(Intent.EXTRA_TITLE, name)
        }
        runCatching { startActivityForResult(intent, SAVE_AS_REQUEST) }.onFailure {
            // No file picker on this device: answer rather than leaving Dart waiting.
            finishSave("failed")
        }
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == PICK_REQUEST) {
            picked(data?.data.takeIf { resultCode == RESULT_OK })
            return
        }
        if (requestCode != SAVE_AS_REQUEST) return
        val uri = data?.data
        val save = pendingSave
        if (resultCode != RESULT_OK || uri == null || save == null) {
            finishSave("cancelled")
            return
        }
        // Off the UI thread: the place picked may be a cloud drive, and a photo is megabytes.
        thread {
            val outcome = save(uri)
            runOnUiThread { finishSave(outcome) }
        }
    }

    /** Asks for any file to read; like "save as", it reaches only the one that is chosen. */
    private fun pickFile(result: MethodChannel.Result) {
        if (pendingPick != null) {
            result.success(null)
            return
        }
        pendingPick = result
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
        }
        runCatching { startActivityForResult(intent, PICK_REQUEST) }.onFailure {
            pendingPick = null
            result.error("pick", it.message, null)
        }
    }

    /** Hands Dart the file's name and a descriptor for the Rust side to read and close. */
    private fun picked(uri: Uri?) {
        val result = pendingPick ?: return
        pendingPick = null
        if (uri == null) {
            result.success(null)
            return
        }
        // Off the UI thread: a file in a cloud drive is fetched as it is opened.
        thread {
            val answer = runCatching {
                val fd = contentResolver.openFileDescriptor(uri, "r")!!.detachFd()
                mapOf("name" to nameOf(uri), "fd" to fd)
            }
            runOnUiThread {
                answer.fold(result::success) { result.error("pick", it.message, null) }
            }
        }
    }

    private fun nameOf(uri: Uri): String = runCatching {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    }.getOrNull() ?: uri.lastPathSegment ?: "file"

    /** Lets another app read one of the copies under `opened`, and nothing else. */
    private fun viewFile(path: String?): Boolean = runCatching {
        val uri = FileProvider.getUriForFile(this, "$packageName.opened", File(path!!))
        val type = MimeTypeMap.getSingleton()
            .getMimeTypeFromExtension(path.substringAfterLast('.', "").lowercase())
        startActivity(
            Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, type ?: "application/octet-stream")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
        )
    }.isSuccess

    private fun writeTo(uri: Uri, bytes: ByteArray): Boolean {
        var begun = false
        val written = runCatching {
            // "wt": plain "w" need not cut a longer file that is being replaced.
            contentResolver.openOutputStream(uri, "wt")?.use {
                begun = true
                it.write(bytes)
            } != null
        }.getOrDefault(false)
        if (begun && !written) delete(uri)
        return written
    }

    /** The file as a descriptor for the Rust side to write and close, or "failed". */
    private fun openForDart(uri: Uri): Any = runCatching<Any> {
        val fd = contentResolver.openFileDescriptor(uri, "wt")!!.detachFd()
        created = uri
        fd
    }.getOrDefault("failed")

    /** Half a file would pass for a backup. */
    private fun discardCreated() {
        val uri = created ?: return
        created = null
        thread { delete(uri) }
    }

    private fun delete(uri: Uri) {
        runCatching { DocumentsContract.deleteDocument(contentResolver, uri) }
    }

    /** Re-encodes a HEIC or AVIF picture, the right way up; null when it cannot be decoded. */
    private fun toJpeg(bytes: ByteArray, result: MethodChannel.Result) {
        if (Build.VERSION.SDK_INT < 28) {
            result.success(null)
            return
        }
        thread {
            // Throwable: a very large picture runs out of memory, and is then kept as it is.
            val jpeg = try {
                val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
                val bitmap = ImageDecoder.decodeBitmap(source) { decoder, _, _ ->
                    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
                ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.JPEG, 92, it) }
                    .toByteArray()
            } catch (e: Throwable) {
                null
            }
            runOnUiThread { result.success(jpeg) }
        }
    }

    /**
     * Hands a memo's text to another app through the system share sheet. The chooser is
     * always shown, so nothing leaves without the user picking where it goes.
     */
    private fun shareText(title: String, text: String): Boolean {
        val send = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_TEXT, text)
            if (title.isNotEmpty()) putExtra(Intent.EXTRA_SUBJECT, title)
        }
        val chooser = Intent.createChooser(send, title.ifEmpty { null }).apply {
            // Not back into Ymemo itself: that would only make a copy of the memo.
            putExtra(
                Intent.EXTRA_EXCLUDE_COMPONENTS,
                arrayOf(android.content.ComponentName(this@MainActivity, ShareActivity::class.java)),
            )
        }
        return runCatching { startActivity(chooser) }.isSuccess
    }

    /** Answers the waiting Dart call and lets go of the bytes, whichever way it went. */
    private fun finishSave(outcome: Any) {
        pendingSave = null
        pendingSaveResult?.success(outcome)
        pendingSaveResult = null
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Back from the recent apps, or after Android killed the app, the intent is the one it
        // was first started with: what was shared then would be written down once more.
        val again = savedInstanceState != null ||
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        pendingAction = if (again) null else readAction(intent)
        watchNetwork()
    }

    /**
     * A widget tapped while the app is already open. `singleTop` means this rather than a
     * second copy of the activity, and Dart is told at once — nothing will ask for it again.
     */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val action = readAction(intent) ?: return
        val sink = channel
        if (sink == null) {
            pendingAction = action
        } else {
            sink.invokeMethod("widgetAction", action)
        }
    }

    override fun onDestroy() {
        // A lock outliving the activity would hold the radio awake for nothing.
        releaseMulticastLock()
        networkCallback?.let {
            try {
                connectivity()?.unregisterNetworkCallback(it)
            } catch (e: Exception) {
                // Already gone; nothing to undo.
            }
        }
        networkCallback = null
        channel = null
        super.onDestroy()
    }

    private fun connectivity(): ConnectivityManager? =
        applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

    /**
     * Whether the current network is one the user is not paying by the byte for.
     *
     * True is also the answer when there is no network at all: nothing is being sent either
     * way, and returning false would leave syncing switched off after the phone comes back.
     */
    private fun isUnmetered(): Boolean {
        val cm = connectivity() ?: return true
        return try {
            val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return true
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        } catch (e: Exception) {
            true
        }
    }

    /** Tells Dart when the answer to [isUnmetered] changes, so it can hold or release sync. */
    private fun watchNetwork() {
        val cm = connectivity() ?: return
        val cb = object : ConnectivityManager.NetworkCallback() {
            private var last: Boolean? = null

            // Only a flip: capabilities also change with every bar of signal, and each push
            // has the daemon asked about all of its folders.
            private fun push(unmetered: Boolean) {
                if (unmetered == last) return
                last = unmetered
                // The callback is not on the UI thread and a MethodChannel must be.
                runOnUiThread { channel?.invokeMethod("networkChanged", unmetered) }
            }
            override fun onAvailable(network: Network) = push(isUnmetered())
            override fun onLost(network: Network) = push(isUnmetered())
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) =
                push(caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        }
        try {
            cm.registerDefaultNetworkCallback(cb)
            networkCallback = cb
        } catch (e: Exception) {
            // Without the subscription the setting still works, it just waits for the next
            // time Dart asks rather than reacting the moment the network changes.
        }
    }

    /**
     * The action carried by a widget tap or a launcher shortcut, as `{action, id}`.
     *
     * Widgets put it in the extras: a collection widget's rows share one PendingIntent
     * template and can differ only by the extras of their fill-in intent. Shortcuts cannot
     * carry extras at all, so those arrive as actions of their own and are mapped here.
     *
     * Consumed as it is read, for an activity recreated in the same process; what Android
     * keeps of it is untouched by that, which `onCreate` looks out for.
     */
    private fun readAction(intent: Intent?): Map<String, String>? {
        if (intent == null) return null
        val name = intent.getStringExtra(Launch.EXTRA_ACTION)
            ?: when (intent.action) {
                Launch.SHORTCUT_NEW_MEMO -> Launch.NEW_MEMO
                Launch.SHORTCUT_NEW_PHOTO_MEMO -> Launch.NEW_PHOTO_MEMO
                else -> null
            }
            ?: return null
        val out = mutableMapOf("action" to name, "id" to (intent.getStringExtra(Launch.EXTRA_ID) ?: ""))
        for ((extra, key) in listOf(
            Launch.EXTRA_TEXT to "text",
            Launch.EXTRA_SUBJECT to "subject",
            Launch.EXTRA_FILE to "file",
            Launch.EXTRA_MIME to "mime",
        )) {
            intent.getStringExtra(extra)?.takeIf { key != "file" || isSharedCopy(it) }?.let { out[key] = it }
            intent.removeExtra(extra)
        }
        intent.removeExtra(Launch.EXTRA_ACTION)
        intent.removeExtra(Launch.EXTRA_ID)
        intent.action = Intent.ACTION_MAIN
        return out
    }

    /**
     * Whether [path] is a picture `ShareActivity` copied. Any app can start this activity, and
     * Dart deletes the file it is handed: a path into the vault would have lost a piece of it.
     */
    private fun isSharedCopy(path: String): Boolean = runCatching {
        File(path).canonicalFile.parentFile == File(cacheDir, "shared").canonicalFile
    }.getOrDefault(false)

    /** Stores the snapshot Dart just built and redraws whatever is on the home screen. */
    private fun publishToWidgets(json: String?) {
        if (json == null) return
        WidgetStore.publish(applicationContext, json)
        Widgets.refreshAll(applicationContext)
    }

    /** What to call this phone on the other devices' screens.
     *
     * Syncthing names a device after its hostname, which on Android is `localhost` — so every
     * phone a user pairs turned up under the same meaningless label. `Settings.Global`'s
     * `device_name` is the one the user chose in Settings ("About phone > Device name"); the
     * model is a reasonable second, and it is at least distinct between a phone and a tablet.
     * Readable without any permission.
     */
    private fun deviceName(): String {
        val chosen = android.provider.Settings.Global.getString(contentResolver, "device_name")
        if (!chosen.isNullOrBlank()) return chosen
        val model = android.os.Build.MODEL
        return if (model.isNullOrBlank()) "Android" else model
    }

    private fun syncBinaryPath(): String? {
        val file = File(applicationInfo.nativeLibraryDir, "libsyncthing.so")
        // Packaged with useLegacyPackaging, so it is a real file on disk; a build without the
        // daemon simply has nothing here.
        return if (file.canExecute()) file.absolutePath else null
    }

    /** Turns the screenshot/app-switcher block on or off. Must run on the UI thread. */
    private fun setSecure(secure: Boolean) {
        runOnUiThread {
            if (secure) {
                window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
            } else {
                window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
            }
        }
    }

    /** Hands a URL to the browser. False when there is nothing on the device to open it. */
    private fun openUrl(url: String?): Boolean {
        if (url.isNullOrEmpty()) return false
        return try {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
            true
        } catch (e: Exception) {
            false
        }
    }

    /** Returns whether the lock is held; pairing is worth attempting either way. */
    private fun acquireMulticastLock(): Boolean {
        if (multicastLock?.isHeld == true) return true
        return try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            val lock = wifi.createMulticastLock("ymemo-pairing")
            lock.setReferenceCounted(false)
            lock.acquire()
            multicastLock = lock
            true
        } catch (e: Exception) {
            // No wifi service, or the permission was refused: broadcasts may still arrive.
            false
        }
    }

    private fun releaseMulticastLock() {
        multicastLock?.let { if (it.isHeld) it.release() }
        multicastLock = null
    }
}
