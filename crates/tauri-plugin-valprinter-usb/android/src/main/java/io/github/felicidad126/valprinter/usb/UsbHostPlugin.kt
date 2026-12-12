package io.github.felicidad126.valprinter.usb

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.Build
import androidx.core.content.ContextCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin

@InvokeArg
class DeviceArgs {
    var deviceName: String = ""
}

/**
 * Android half of ValPrinter's USB access: lists devices, asks for permission, and opens
 * the printer so Rust (nusb) can use its usbfs file descriptor.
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

    private fun granted(value: Boolean): JSObject {
        val ret = JSObject()
        ret.put("granted", value)
        return ret
    }
}
