package io.github.takasky85.storage

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.core.view.WindowCompat
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import kotlin.system.exitProcess

@InvokeArg
class AppearanceArgs {
  var dark: Boolean = false
}

@TauriPlugin
class StoragePlugin(private val activity: Activity) : Plugin(activity) {
  /** Whether shared storage may be read, and where each volume begins. */
  @Command
  fun status(invoke: Invoke) {
    val granted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
      Environment.isExternalStorageManager()
    } else {
      activity.checkSelfPermission(Manifest.permission.READ_EXTERNAL_STORAGE) ==
        PackageManager.PERMISSION_GRANTED
    }
    val roots = JSArray()
    // Every volume holds a folder of this app's own, under "Android".
    for (own in activity.getExternalFilesDirs(null)) {
      if (own != null) {
        roots.put(own.absolutePath.substringBefore("/Android/"))
      }
    }
    val result = JSObject()
    result.put("granted", granted)
    result.put("roots", roots)
    invoke.resolve(result)
  }

  /** Keeps the icons of the phone's own bars readable against the app. */
  @Command
  fun appearance(invoke: Invoke) {
    val args = invoke.parseArgs(AppearanceArgs::class.java)
    activity.runOnUiThread {
      val bars = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
      bars.isAppearanceLightStatusBars = !args.dark
      bars.isAppearanceLightNavigationBars = !args.dark
    }
    invoke.resolve(JSObject())
  }

  /** Leaves the app: out of sight at once, and ended a few seconds later. */
  @Command
  fun quit(invoke: Invoke) {
    invoke.resolve(JSObject())
    activity.runOnUiThread {
      activity.moveTaskToBack(true)
      // The page's saved settings need a moment to reach storage.
      Handler(Looper.getMainLooper()).postDelayed({
        // Not if the user has come back in the meantime.
        if (!activity.hasWindowFocus()) {
          activity.finishAndRemoveTask()
          exitProcess(0)
        }
      }, 6000)
    }
  }

  /** Shows the phone's own screen for allowing access. */
  @Command
  fun request(invoke: Invoke) {
    try {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        try {
          activity.startActivity(
            Intent(
              Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
              Uri.parse("package:" + activity.packageName)
            )
          )
        } catch (e: Exception) {
          // Some phones only have the list of all apps.
          activity.startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
        }
      } else {
        activity.requestPermissions(arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE), 1)
      }
      invoke.resolve(JSObject())
    } catch (e: Exception) {
      invoke.reject(e.message ?: "Could not ask for access")
    }
  }
}
