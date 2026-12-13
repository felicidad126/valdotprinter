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
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File
import java.io.IOException
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@InvokeArg
class DeviceArgs {
    var deviceName: String = ""
}

@InvokeArg
class SaveArgs {
    /** A file Rust wrote in the app's cache; deleted once copied. */
    var path: String = ""
    var extension: String = ""
    var mimeType: String = ""
}

/**
 * Android half of ValPrinter's USB access: lists devices, asks for permission, and opens
 * the printer so Rust (nusb) can use its usbfs file descriptor. It also saves scans where
 * the user can find them, which only Android's own APIs can do.
 */
@TauriPlugin
class UsbHostPlugin(private val activity: Activity) : Plugin(activity) {
    private val usbManager = activity.getSystemService(Context.USB_SERVICE) as UsbManager
    private val connections = mutableMapOf<String, UsbDeviceConnection>()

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
        val stamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())
        val name = "ValPrinter-$stamp.${args.extension}"
        try {
            val location = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                saveWithMediaStore(source, name, args.mimeType)
            } else {
                saveInAppFolder(source, name)
            }
            val ret = JSObject()
            ret.put("location", location)
            invoke.resolve(ret)
        } catch (e: Exception) {
            invoke.reject("Hasil scan gagal disimpan: ${e.message}")
        } finally {
            source.delete()
        }
    }

    @RequiresApi(Build.VERSION_CODES.Q)
    private fun saveWithMediaStore(source: File, name: String, mimeType: String): String {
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
        return "$folder/$name"
    }

    private fun saveInAppFolder(source: File, name: String): String {
        val documents = activity.getExternalFilesDir(Environment.DIRECTORY_DOCUMENTS)
            ?: throw IOException("penyimpanan tidak tersedia")
        val folder = File(documents, "ValPrinter")
        if (!folder.isDirectory && !folder.mkdirs()) throw IOException("tidak bisa membuat $folder")
        val target = File(folder, name)
        source.copyTo(target, overwrite = true)
        return target.absolutePath
    }

    private fun granted(value: Boolean): JSObject {
        val ret = JSObject()
        ret.put("granted", value)
        return ret
    }
}
