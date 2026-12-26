package io.github.felicidad126.valprinter.usb

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.webkit.WebView
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.IOException

@InvokeArg
class DeviceArgs {
    var deviceName: String = ""
}

@InvokeArg
class SaveArgs {
    /** A file Rust wrote in the app's cache; deleted once copied. */
    var path: String = ""
    /** File name with its ending. */
    var name: String = ""
    var mimeType: String = ""
}

@InvokeArg
class OpenArgs {
    var uri: String = ""
}

/**
 * Android half of ValPrinter's USB access: lists devices, asks for permission, and opens
 * the printer so Rust (nusb) can use its usbfs file descriptor. It also saves scans where
 * the user can find them and receives files other apps share, which only Android's own APIs
 * can do.
 */
@TauriPlugin
class UsbHostPlugin(private val activity: Activity) : Plugin(activity) {
    private val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
    private val connections = mutableMapOf<String, UsbDeviceConnection>()
    private var webView: WebView? = null

    /** The file from "Share" or "Open with", until the app asks for it. */
    private var shared: Uri? = null

    override fun load(webView: WebView) {
        this.webView = webView
        receive(activity.intent)
    }

    override fun onNewIntent(intent: Intent) {
        receive(intent)
    }

    private fun receive(intent: Intent?) {
        val uri = when (intent?.action) {
            Intent.ACTION_VIEW -> intent.data
            Intent.ACTION_SEND -> IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
            else -> null
        } ?: return
        // Reopened from the list of recent apps: the same intent again, long dealt with.
        if (intent!!.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        shared = uri
        webView?.evaluateJavascript("window.dispatchEvent(new Event('valprinter-file'))", null)
    }

    /** Copies the shared file into the cache for Rust, off the main thread. */
    @Command
    fun takeSharedFile(invoke: Invoke) {
        val uri = shared
        shared = null
        if (uri == null) {
            invoke.resolve(JSObject())
            return
        }
        Thread {
            try {
                val target = File.createTempFile("shared", null, activity.cacheDir)
                val source = activity.contentResolver.openInputStream(uri)
                    ?: throw IOException("file kosong")
                source.use { input -> target.outputStream().use { input.copyTo(it) } }
                val ret = JSObject()
                ret.put("name", displayName(uri))
                ret.put("path", target.absolutePath)
                invoke.resolve(ret)
            } catch (e: Exception) {
                invoke.reject("File yang dibagikan tidak bisa dibaca: ${e.message}")
            }
        }.start()
    }

    private fun displayName(uri: Uri): String {
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME)
        val name = try {
            activity.contentResolver.query(uri, columns, null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        } catch (e: Exception) {
            null
        }
        return name ?: uri.lastPathSegment ?: "File"
    }

    /** Shows a saved scan in whatever app the tablet uses for its kind. */
    @Command
    fun openUri(invoke: Invoke) {
        val uri = Uri.parse(invoke.parseArgs(OpenArgs::class.java).uri)
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, activity.contentResolver.getType(uri))
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            activity.startActivity(intent)
            invoke.resolve()
        } catch (e: Exception) {
            invoke.reject("File tidak bisa dibuka: ${e.message}")
        }
    }

    @Command
    fun listDevices(invoke: Invoke) {
        val devices = JSArray()
        for (device in usbManager.deviceList.values) {
            val item = JSObject()
            item.put("deviceName", device.deviceName)
            item.put("vendorId", device.vendorId)
            item.put("productId", device.productId)
            item.put("hasPermission", usbManager.hasPermission(device))
            devices.put(item)
        }
        val ret = JSObject()
        ret.put("devices", devices)
        invoke.resolve(ret)
    }

    @Command
    fun requestPermission(invoke: Invoke) {
        val args = invoke.parseArgs(DeviceArgs::class.java)
        val device = usbManager.deviceList[args.deviceName]
        if (device == null) {
            invoke.reject("Perangkat USB ${args.deviceName} tidak ada")
            return
        }
        if (usbManager.hasPermission(device)) {
            invoke.resolve(granted(true))
            return
        }

        val action = "${activity.packageName}.USB_PERMISSION"
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (intent.action != action) return
                context.unregisterReceiver(this)
                val ok = intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)
                invoke.resolve(granted(ok))
            }
        }
        ContextCompat.registerReceiver(
            activity,
            receiver,
            IntentFilter(action),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        // UsbManager adds extras to this intent, so it must be mutable on Android 12+.
        // setPackage keeps it explicit, which Android 14 requires for mutable intents.
        val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) PendingIntent.FLAG_MUTABLE else 0
        val intent = Intent(action).setPackage(activity.packageName)
        usbManager.requestPermission(device, PendingIntent.getBroadcast(activity, 0, intent, flags))
    }

    @Command
    fun openDevice(invoke: Invoke) {
        val args = invoke.parseArgs(DeviceArgs::class.java)
        val device = usbManager.deviceList[args.deviceName]
        if (device == null) {
            invoke.reject("Perangkat USB ${args.deviceName} tidak ada")
            return
        }
        if (!usbManager.hasPermission(device)) {
            invoke.reject("Izin USB untuk ${args.deviceName} belum diberikan")
            return
        }
        val connection = connections[args.deviceName] ?: usbManager.openDevice(device)
        if (connection == null) {
            invoke.reject("Android gagal membuka ${args.deviceName}")
            return
        }
        connections[args.deviceName] = connection
        val ret = JSObject()
        ret.put("fd", connection.fileDescriptor)
        invoke.resolve(ret)
    }

    @Command
    fun closeDevice(invoke: Invoke) {
        val args = invoke.parseArgs(DeviceArgs::class.java)
        connections.remove(args.deviceName)?.close()
        invoke.resolve()
    }

    /**
     * Copies a finished scan into shared storage: images to Pictures/ValPrinter (they show
     * up in the gallery), anything else to Download/ValPrinter. MediaStore needs no storage
     * permission for the app's own files. Before Android 10 the scan stays in the app's
     * own Documents folder instead.
     */
    @Command
    fun saveToShared(invoke: Invoke) {
        val args = invoke.parseArgs(SaveArgs::class.java)
        val source = File(args.path)
        try {
            val ret = JSObject()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val (location, uri) = saveWithMediaStore(source, args.name, args.mimeType)
                ret.put("location", location)
                ret.put("uri", uri.toString())
            } else {
                ret.put("location", saveInAppFolder(source, args.name))
            }
            invoke.resolve(ret)
        } catch (e: Exception) {
            invoke.reject("Hasil scan gagal disimpan: ${e.message}")
        } finally {
            source.delete()
        }
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun saveWithMediaStore(source: File, name: String, mimeType: String): Pair<String, Uri> {
        val image = mimeType.startsWith("image/")
        val folder = (if (image) Environment.DIRECTORY_PICTURES else Environment.DIRECTORY_DOWNLOADS) + "/ValPrinter"
        val collection = if (image) {
            MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        } else {
            MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        }
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, mimeType)
            put(MediaStore.MediaColumns.RELATIVE_PATH, folder)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val resolver = activity.contentResolver
        val uri = resolver.insert(collection, values) ?: throw IOException("MediaStore menolak file baru")
        try {
            val out = resolver.openOutputStream(uri) ?: throw IOException("tidak bisa menulis $uri")
            out.use { stream -> source.inputStream().use { it.copyTo(stream) } }
            values.clear()
            values.put(MediaStore.MediaColumns.IS_PENDING, 0)
            resolver.update(uri, values, null, null)
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            throw e
        }
        // MediaStore adds a number when the name is taken.
        return Pair("$folder/${displayName(uri)}", uri)
    }

    private fun saveInAppFolder(source: File, name: String): String {
        val documents = activity.getExternalFilesDir(Environment.DIRECTORY_DOCUMENTS)
            ?: throw IOException("penyimpanan tidak tersedia")
        val folder = File(documents, "ValPrinter")
        if (!folder.isDirectory && !folder.mkdirs()) throw IOException("tidak bisa membuat $folder")
        var target = File(folder, name)
        var n = 1
        while (target.exists()) {
            target = File(folder, "${name.substringBeforeLast('.')} (${n++}).${name.substringAfterLast('.')}")
        }
        source.copyTo(target)
        return target.absolutePath
    }

    private fun granted(value: Boolean): JSObject {
        val ret = JSObject()
        ret.put("granted", value)
        return ret
    }
}
