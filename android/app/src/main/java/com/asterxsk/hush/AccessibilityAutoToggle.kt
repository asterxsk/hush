package com.asterxsk.hush

import android.Manifest
import android.app.AppOpsManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.provider.Settings

/**
 * Pure JVM helper for manipulating Android's colon-separated `enabled_accessibility_services`
 * setting without disturbing other enabled services and while matching both shortened
 * (`pkg/.Cls`) and full (`pkg/pkg.Cls`) component strings.
 */
object EnabledServicesList {
    private fun normalize(entry: String): Pair<String, String>? {
        val slash = entry.indexOf('/')
        if (slash <= 0 || slash >= entry.lastIndex) return null
        val pkg = entry.substring(0, slash).trim()
        val rawCls = entry.substring(slash + 1).trim()
        if (pkg.isEmpty() || rawCls.isEmpty()) return null
        val fullCls = if (rawCls.startsWith(".")) "$pkg$rawCls" else rawCls
        return pkg to fullCls
    }

    private fun parseEntries(existing: String?): List<String> =
        existing.orEmpty()
            .split(':')
            .map { it.trim() }
            .filter { it.isNotEmpty() }

    fun contains(existing: String?, packageName: String, className: String): Boolean {
        val target = packageName to className
        return parseEntries(existing).any { normalize(it) == target }
    }

    fun add(existing: String?, packageName: String, className: String): String {
        val target = packageName to className
        val kept = parseEntries(existing).filter { normalize(it) != target }
        return (kept + "$packageName/$className").joinToString(":")
    }

    fun remove(existing: String?, packageName: String, className: String): String {
        val target = packageName to className
        return parseEntries(existing).filter { normalize(it) != target }.joinToString(":")
    }
}

/**
 * Manages checking permissions and programmatically turning [HushAccessibilityService] back on
 * after Hush disables itself for a banking/UPI app.
 *
 * Android restricts writing `Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES` to apps holding
 * `WRITE_SECURE_SETTINGS` (granted once via ADB; survives reboots, updates, and turning Developer
 * Options / USB Debugging back off).
 */
object AccessibilityAutoToggle {
    const val ADB_SETUP_COMMAND =
        "adb shell \"pm grant com.asterxsk.hush android.permission.WRITE_SECURE_SETTINGS && appops set com.asterxsk.hush GET_USAGE_STATS allow\""

    private fun serviceComponent(context: Context): ComponentName =
        ComponentName(context.packageName, HushAccessibilityService::class.java.name)

    fun hasWriteSecureSettings(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) == PackageManager.PERMISSION_GRANTED

    @Suppress("DEPRECATION")
    fun hasUsageAccess(context: Context): Boolean {
        val appOps = context.getSystemService(AppOpsManager::class.java) ?: return false
        val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            appOps.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), context.packageName)
        } else {
            appOps.checkOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), context.packageName)
        }
        return mode == AppOpsManager.MODE_ALLOWED
    }

    fun isFullAutoReady(context: Context): Boolean =
        hasWriteSecureSettings(context) && hasUsageAccess(context)

    fun isServiceListedInSettings(context: Context): Boolean {
        val current = runCatching {
            Settings.Secure.getString(context.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
        }.getOrNull()
        val cn = serviceComponent(context)
        return EnabledServicesList.contains(current, cn.packageName, cn.className)
    }

    /**
     * Programmatically re-enables [HushAccessibilityService] via `Settings.Secure`.
     * Returns `true` if the settings write succeeded, `false` if permission is missing or blocked.
     */
    fun enableService(context: Context, forceToggleIfStale: Boolean = true): Boolean {
        if (!hasWriteSecureSettings(context)) return false
        val cr = context.contentResolver
        val cn = serviceComponent(context)
        return runCatching {
            val current = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            val alreadyListed = EnabledServicesList.contains(current, cn.packageName, cn.className)
            if (alreadyListed && forceToggleIfStale && !HushAccessibilityService.enabled.value) {
                val stripped = EnabledServicesList.remove(current, cn.packageName, cn.className)
                Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, stripped)
            }
            val updated = EnabledServicesList.add(current, cn.packageName, cn.className)
            val wroteList = Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, updated)
            val wroteMaster = Settings.Secure.putString(cr, Settings.Secure.ACCESSIBILITY_ENABLED, "1")
            wroteList && wroteMaster
        }.getOrDefault(false)
    }

    /**
     * Disables [HushAccessibilityService] cleanly, preserving any other enabled accessibility
     * services. Works without `WRITE_SECURE_SETTINGS` when the service is currently running.
     */
    fun disableService(context: Context): Boolean {
        val disabledSelf = HushAccessibilityService.disableIfRunning()
        if (!hasWriteSecureSettings(context)) return disabledSelf
        val cr = context.contentResolver
        val cn = serviceComponent(context)
        return runCatching {
            val current = Settings.Secure.getString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            if (!EnabledServicesList.contains(current, cn.packageName, cn.className)) {
                true
            } else {
                val updated = EnabledServicesList.remove(current, cn.packageName, cn.className)
                Settings.Secure.putString(cr, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES, updated)
            }
        }.getOrDefault(disabledSelf)
    }

    /**
     * Opens the public Android Accessibility Settings screen with a highlight hint for Hush.
     * Avoids hidden `@SystemApi` `ACCESSIBILITY_DETAILS_SETTINGS`, which throws SecurityException
     * on third-party apps on Android 11+.
     */
    fun accessibilitySettingsIntent(context: Context): Intent {
        val component = serviceComponent(context).flattenToString()
        val args = Bundle().apply { putString(":settings:fragment_args_key", component) }
        return Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
            .putExtra(":settings:fragment_args_key", component)
            .putExtra(":settings:show_fragment_args", args)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }

    fun usageAccessSettingsIntent(context: Context): Intent {
        val perApp = Intent(
            Settings.ACTION_USAGE_ACCESS_SETTINGS,
            Uri.parse("package:${context.packageName}"),
        ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (perApp.resolveActivity(context.packageManager) != null) return perApp
        return Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    }

    /** Returns the package name of the currently active input method (keyboard), if readable. */
    fun activeImePackage(context: Context): String? = runCatching {
        val raw = Settings.Secure.getString(context.contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
        raw?.substringBefore('/')?.takeIf { it.isNotBlank() }
    }.getOrNull()
}
