package com.asterxsk.hush

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.*
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.*
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.*
import androidx.lifecycle.*
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.text.SimpleDateFormat
import java.util.*

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent { HushApp() }
    }

    override fun onResume() {
        super.onResume()
        if (!HushAccessibilityService.enabled.value &&
            SensitiveAppWatchService.pausedForApp.value != null &&
            AccessibilityAutoToggle.hasWriteSecureSettings(this)
        ) {
            AccessibilityAutoToggle.enableService(this, forceToggleIfStale = true)
        }
    }
}

private val engine get() = HushEngineController
private val prefs get() = engine.settings
private val mono = TextStyle(fontFamily = FontFamily.Monospace, fontFeatureSettings = "tnum", fontSize = 12.sp)
private val languages = linkedMapOf(
    "auto" to "Auto-detect",
    "bg" to "Bulgarian",
    "hr" to "Croatian",
    "cs" to "Czech",
    "da" to "Danish",
    "nl" to "Dutch",
    "en" to "English",
    "et" to "Estonian",
    "fi" to "Finnish",
    "fr" to "French",
    "de" to "German",
    "el" to "Greek",
    "hu" to "Hungarian",
    "it" to "Italian",
    "lv" to "Latvian",
    "lt" to "Lithuanian",
    "mt" to "Maltese",
    "pl" to "Polish",
    "pt" to "Portuguese",
    "ro" to "Romanian",
    "sk" to "Slovak",
    "sl" to "Slovenian",
    "es" to "Spanish",
    "sv" to "Swedish",
    "ru" to "Russian",
    "uk" to "Ukrainian",
)
private val LocalBorder = staticCompositionLocalOf { Color(0xFF262629) }
private val LocalMuted = staticCompositionLocalOf { Color(0xFF8A8A93) }

private fun openAccessibilitySettings(context: Context) {
    if (AccessibilityAutoToggle.hasWriteSecureSettings(context) &&
        AccessibilityAutoToggle.enableService(context, forceToggleIfStale = true)
    ) {
        return
    }
    HushAccessibilityService.requestReturnToApp(context)
    context.startActivity(AccessibilityAutoToggle.accessibilitySettingsIntent(context))
}

@Composable
fun HushApp() {
    prefs.changes.collectAsState().value
    val theme = prefs.string("theme", "Dark")
    val dark = theme == "Dark" || (theme == "System" && isSystemInDarkTheme())
    val colors = if (dark) {
        darkColorScheme(
            primary = Color(0xFFF5F5F5),
            onPrimary = Color(0xFF262626),
            background = Color(0xFF0E0E10),
            surface = Color(0xFF141416),
            onSurface = Color(0xFFF5F5F5),
            onBackground = Color(0xFFF5F5F5),
            surfaceVariant = Color(0xFF111113),
            secondary = Color(0xFF8A8A93),
        )
    } else {
        lightColorScheme(
            primary = Color(0xFF262626),
            onPrimary = Color(0xFFFAFAFA),
            background = Color.White,
            surface = Color.White,
            onSurface = Color(0xFF262626),
            onBackground = Color(0xFF262626),
            surfaceVariant = Color(0xFFFAFAFA),
            secondary = Color(0xFF6E6E73),
        )
    }
    MaterialTheme(
        colorScheme = colors,
        typography = Typography(
            bodyMedium = TextStyle(fontSize = 14.sp),
            titleMedium = TextStyle(fontSize = 16.sp, fontWeight = FontWeight.SemiBold),
        ),
    ) {
        CompositionLocalProvider(
            LocalBorder provides if (dark) Color(0xFF262629) else Color(0xFFE5E5E7),
            LocalMuted provides if (dark) Color(0xFF8A8A93) else Color(0xFF6E6E73),
        ) {
            val state by engine.state.collectAsState()
            val updateState by HushUpdater.state.collectAsState()
            val appContext = LocalContext.current
            LaunchedEffect(Unit) { HushUpdater.checkOnceOnOpen(appContext) }
            var tab by rememberSaveable { mutableIntStateOf(0) }
            var setup by rememberSaveable { mutableStateOf(!prefs.bool("onboarded")) }
            var step by rememberSaveable { mutableIntStateOf(0) }
            var showUpdates by rememberSaveable { mutableStateOf(false) }
            BackHandler(enabled = showUpdates) { showUpdates = false }
            val import = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) {
                it?.let(engine::importModel)
            }
            Scaffold(
                containerColor = colors.background,
                topBar = {
                    Column(Modifier.background(colors.surfaceVariant).statusBarsPadding()) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            if (showUpdates) {
                                IconButton(
                                    onClick = { showUpdates = false },
                                    modifier = Modifier.size(28.dp),
                                ) {
                                    Icon(Icons.AutoMirrored.Outlined.ArrowBack, "Back", modifier = Modifier.size(20.dp))
                                }
                                Column {
                                    Text("Updates", fontWeight = FontWeight.SemiBold)
                                    Text(
                                        "v${updateState.installed}",
                                        fontSize = 9.sp,
                                        color = LocalMuted.current,
                                        maxLines = 1,
                                    )
                                }
                            } else {
                                HushMark()
                                Column {
                                    Text(if (setup) "Hush Setup" else "Hush", fontWeight = FontWeight.SemiBold)
                                    if (!setup) {
                                        Text(
                                            engine.selectedModel()?.name?.removeSuffix(".gguf") ?: "No active voice model",
                                            fontSize = 9.sp,
                                            color = LocalMuted.current,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                            Spacer(Modifier.weight(1f))
                            if (!setup && !showUpdates && updateState.hasUpdate) {
                                UpdateChip(
                                    version = updateState.latest?.version.orEmpty(),
                                    onClick = { showUpdates = true },
                                )
                            }
                            Badge(state.stage)
                        }
                        HorizontalDivider(color = LocalBorder.current)
                    }
                },
                bottomBar = {
                    if (!setup && !showUpdates) {
                        Column(Modifier.background(colors.surfaceVariant).navigationBarsPadding()) {
                            HorizontalDivider(color = LocalBorder.current)
                            Row(Modifier.fillMaxWidth()) {
                                val icons = listOf(
                                    Icons.Outlined.Tune,
                                    Icons.Outlined.History,
                                    Icons.Outlined.Settings,
                                    Icons.Outlined.Info,
                                )
                                listOf("General", "History", "Advanced", "About").forEachIndexed { index, label ->
                                    Column(
                                        Modifier.weight(1f).clickable { tab = index }.padding(vertical = 12.dp),
                                        horizontalAlignment = Alignment.CenterHorizontally,
                                        verticalArrangement = Arrangement.spacedBy(5.dp),
                                    ) {
                                        Icon(
                                            icons[index],
                                            label,
                                            tint = if (tab == index) colors.primary else LocalMuted.current,
                                            modifier = Modifier.size(20.dp),
                                        )
                                        Text(
                                            label,
                                            fontSize = 11.sp,
                                            color = if (tab == index) colors.primary else LocalMuted.current,
                                        )
                                    }
                                }
                            }
                        }
                    }
                },
            ) { padding ->
                Column(Modifier.padding(padding).fillMaxSize()) {
                    if (state.message.isNotBlank()) {
                        Box(
                            Modifier.fillMaxWidth()
                                .background(Color(0xFFF59E0B).copy(alpha = .10f))
                                .padding(16.dp),
                        ) {
                            Text(state.message, fontSize = 12.sp, color = colors.onBackground)
                        }
                    }
                    if (showUpdates) {
                        UpdatesPage()
                    } else if (setup) {
                        Page {
                            Text(
                                "${step + 1} / 2  ·  ${if (step == 0) "Voice Model" else "Permissions & Floating Button"}",
                                style = mono,
                                color = LocalMuted.current,
                            )
                            if (step == 0) {
                                Heading(
                                    "Your voice. On your device.",
                                    "Download a voice model to get started with private, local dictation.",
                                )
                                ModelSection { import.launch(arrayOf("*/*")) }
                                Button(onClick = { step = 1 }, modifier = Modifier.fillMaxWidth()) {
                                    Text(if (engine.models.collectAsState().value.isEmpty()) "Skip for now" else "Continue")
                                }
                            } else {
                                Heading(
                                    "Dictate wherever you type.",
                                    "Hush floats above your existing keyboard. Enable the permissions below, then give it a try.",
                                )
                                PermissionsSection()
                                Sandbox()
                                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    OutlinedButton(onClick = { step = 0 }) { Text("Back") }
                                    Button(
                                        onClick = {
                                            prefs.set("onboarded", true)
                                            setup = false
                                        },
                                        modifier = Modifier.weight(1f),
                                    ) { Text("Open Hush") }
                                }
                            }
                        }
                    } else {
                        when (tab) {
                            0 -> Page {
                                Heading("General", "Local dictation, exactly how you like it.")
                                ModelSection { import.launch(arrayOf("*/*")) }
                                PillStatus(onOpenAutoPauseSetup = { tab = 2 })
                                Section("Dictation") {
                                    Choice("Activation Mode", "activation", listOf("Auto (Tap / Hold)", "Toggle", "Push to Talk"), "Auto (Tap / Hold)")
                                    LanguageChoice()
                                    Toggle("Audio Feedback", "audio_feedback", true)
                                    Choice("Sound Theme", "sound", listOf("marimba", "pop", "soft", "tick"), "marimba")
                                    SettingRow("Preview chime") {
                                        TextButton(onClick = { HushSoundPlayer.play(engine.context, true, true) }) {
                                            Text("Play")
                                        }
                                    }
                                    SliderRow("Feedback volume", "audio_feedback_volume", 60, 0..100)
                                }
                                Sandbox()
                            }
                            1 -> HistoryPage()
                            2 -> AdvancedPage()
                            else -> Page {
                                Heading("About", "A quiet place for your voice.")
                                Section("Appearance & Build") {
                                    Choice("Theme", "theme", listOf("Dark", "Light", "System"), "Dark")
                                    SettingRow("Hush Version", "Native Rust local dictation") {
                                        Text("v${BuildConfig.VERSION_NAME}", style = mono)
                                    }
                                    SettingRow(
                                        "Updates",
                                        when {
                                            updateState.hasUpdate -> "Version ${updateState.latest?.version} available"
                                            updateState.phase == UpdatePhase.CHECKING -> "Checking GitHub releases…"
                                            else -> "Checks once on open · never in the background"
                                        },
                                    ) {
                                        if (updateState.hasUpdate) {
                                            TextButton(onClick = { showUpdates = true }) {
                                                Text("Update", color = Color(0xFF10B981))
                                            }
                                        } else {
                                            TextButton(onClick = { showUpdates = true }) { Text("Open") }
                                        }
                                    }
                                    SettingRow("Inference Runtime", "transcribe.cpp · ggml") {
                                        Text("${prefs.string("engine_version", "unknown")} · arm64-v8a", style = mono)
                                    }
                                    SettingRow("Setup Guide", "Configure your model and permissions") {
                                        TextButton(onClick = { step = 0; setup = true }) { Text("Open") }
                                    }
                                }
                                Section("Data & Diagnostics") {
                                    SettingRow("App Data Directory", engine.context.filesDir.path)
                                    SettingRow("Voice Models", engine.modelsDir.path)
                                    SettingRow("Cache & Recordings", "Clear saved audio while keeping transcripts") {
                                        TextButton(
                                            onClick = {
                                                engine.context.cacheDir.listFiles()?.forEach { it.deleteRecursively() }
                                                engine.clearRecordings()
                                            },
                                        ) { Text("Clear") }
                                    }
                                }
                                Section("Open-Source Acknowledgments") {
                                    listOf(
                                        "transcribe.cpp & ggml" to "MIT",
                                        "Fluid Speech Pro" to "CC BY 4.0",
                                        "Silero VAD" to "MIT",
                                        "Handy Sound Assets" to "MIT",
                                        "Kenney Interface Sounds" to "CC0 1.0",
                                    ).forEach { (name, license) ->
                                        SettingRow(name) { Text(license, style = mono, color = LocalMuted.current) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Page(content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(22.dp),
        content = content,
    )
}

@Composable
private fun Heading(title: String, description: String) {
    Column(verticalArrangement = Arrangement.spacedBy(7.dp)) {
        Text(title, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
        Text(description, fontSize = 13.sp, color = LocalMuted.current, lineHeight = 20.sp)
    }
}

@Composable
private fun HushMark() {
    Canvas(Modifier.size(28.dp).clip(RoundedCornerShape(7.dp)).background(Color(0xFF171717))) {
        val heights = listOf(7f, 14f, 10f, 5f)
        heights.forEachIndexed { i, h ->
            val x = size.width * (.24f + i * .17f)
            drawLine(
                if (i == 0 || i == 3) Color(0xFFA3A3A3) else Color(0xFFFAFAFA),
                androidx.compose.ui.geometry.Offset(x, center.y - h * size.height / 56),
                androidx.compose.ui.geometry.Offset(x, center.y + h * size.height / 56),
                strokeWidth = size.width * .075f,
                cap = StrokeCap.Round,
            )
        }
    }
}

@Composable
private fun UpdateChip(version: String, onClick: () -> Unit) {
    val accent = Color(0xFF10B981)
    Row(
        Modifier.clip(RoundedCornerShape(30.dp))
            .background(accent.copy(alpha = .12f))
            .border(1.dp, accent.copy(alpha = .28f), RoundedCornerShape(30.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 9.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(Icons.Outlined.Download, "Update available", tint = accent, modifier = Modifier.size(12.dp))
        Text("v$version", fontSize = 10.sp, color = accent, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun UpdatesPage() {
    val context = LocalContext.current
    val updates by HushUpdater.state.collectAsState()
    val latest = updates.latest
    val selected = updates.selected
    val offer = when {
        updates.hasUpdate -> latest
        selected != null && selected.version != updates.installed -> selected
        else -> null
    }
    Page {
        Heading(
            "Updates",
            "You are on v${updates.installed}. Hush checks once when opened and never runs interval checks in the background.",
        )
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            OutlinedButton(
                onClick = { HushUpdater.check(context, silentIfCurrent = false) },
                enabled = !updates.busy,
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (updates.phase == UpdatePhase.CHECKING) {
                    CircularProgressIndicator(modifier = Modifier.size(15.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(8.dp))
                    Text("Checking…")
                } else {
                    Icon(Icons.Outlined.Refresh, null, Modifier.size(16.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Check for updates")
                }
            }
            if (!updates.message.isNullOrBlank()) {
                Text(
                    updates.message!!,
                    fontSize = 12.sp,
                    color = if (updates.phase == UpdatePhase.FAILED) Color(0xFFF59E0B) else LocalMuted.current,
                    lineHeight = 18.sp,
                )
            }
        }

        if (offer != null) {
            val subtitle = buildList {
                formatReleaseDate(offer.publishedAt)?.let { add(it) }
                if (offer.apkBytes > 0L) {
                    add("${"%.1f".format(offer.apkBytes / (1024.0 * 1024.0))} MB")
                }
            }.joinToString(" · ").ifEmpty { "Published on GitHub" }

            Section("Version ${offer.version}") {
                SettingRow("Hush v${offer.version}", subtitle) {
                    if (isNewerVersion(offer.version, updates.installed)) {
                        Badge("New")
                    }
                }
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    val notes = shortReleaseNotes(offer.notes)
                    if (notes.isNotBlank()) {
                        Text(
                            notes,
                            fontSize = 12.sp,
                            color = MaterialTheme.colorScheme.onSurface,
                            lineHeight = 18.sp,
                        )
                    }
                    when {
                        updates.downloading -> {
                            LinearProgressIndicator(
                                progress = { updates.progress },
                                modifier = Modifier.fillMaxWidth(),
                            )
                            Text(
                                "Downloading… ${(updates.progress * 100).toInt()}%",
                                style = mono,
                                color = LocalMuted.current,
                            )
                        }
                        updates.downloadedPath != null && updates.downloadedVersion == offer.version -> {
                            Button(
                                onClick = { HushUpdater.install(context) },
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Icon(Icons.Outlined.SystemUpdate, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(7.dp))
                                Text("Install v${offer.version}")
                            }
                            Text(
                                "Android asks you to allow installs from Hush the first time, then shows its own install dialog.",
                                fontSize = 11.sp,
                                color = LocalMuted.current,
                                lineHeight = 16.sp,
                            )
                        }
                        else -> {
                            Button(
                                onClick = { HushUpdater.download(context, offer) },
                                enabled = !updates.busy && offer.hasApk,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Icon(Icons.Outlined.Download, null, Modifier.size(16.dp))
                                Spacer(Modifier.width(7.dp))
                                Text("Download v${offer.version}")
                            }
                        }
                    }
                }
            }
        } else if (updates.releases.isEmpty() && updates.phase != UpdatePhase.CHECKING) {
            Text(
                if (updates.phase == UpdatePhase.CURRENT) {
                    "No newer release is published."
                } else {
                    "Tap check to ask GitHub for the latest release."
                },
                fontSize = 12.sp,
                color = LocalMuted.current,
            )
        }

        if (updates.releases.isNotEmpty()) {
            Section("Releases") {
                Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
                    Text(
                        "Installing an older build over this one is refused by Android; downgrading requires uninstalling first.",
                        fontSize = 11.sp,
                        color = LocalMuted.current,
                        lineHeight = 16.sp,
                    )
                }
                HorizontalDivider(color = LocalBorder.current, thickness = .5.dp)
                updates.releases.forEach { release ->
                    val isInstalled = release.version == updates.installed
                    val isSelected = selected?.version == release.version
                    val whenStr = formatReleaseDate(release.publishedAt)
                    SettingRow("v${release.version}", whenStr) {
                        when {
                            isInstalled -> Badge("Installed")
                            isSelected -> Badge("Selected")
                        }
                        IconButton(
                            onClick = { HushUpdater.download(context, release) },
                            enabled = release.hasApk && !updates.busy,
                        ) {
                            Icon(Icons.Outlined.Download, "Download v${release.version}", Modifier.size(18.dp))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Badge(text: String) {
    val color = when (text) {
        "Ready", "Enabled", "Allowed", "Active", "New", "Installed" -> Color(0xFF10B981)
        "Recording" -> Color(0xFFEF4444)
        "Transcribing" -> Color(0xFF3B82F6)
        "Loading", "No Model" -> Color(0xFFF59E0B)
        else -> LocalMuted.current
    }
    Text(
        text,
        Modifier.background(color.copy(alpha = .10f), RoundedCornerShape(30.dp))
            .border(1.dp, color.copy(alpha = .2f), RoundedCornerShape(30.dp))
            .padding(horizontal = 9.dp, vertical = 4.dp),
        fontSize = 10.sp,
        color = color,
        fontWeight = FontWeight.Medium,
    )
}

@Composable
private fun Section(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(9.dp)) {
        Text(title, fontSize = 12.sp, fontWeight = FontWeight.Medium, color = LocalMuted.current)
        Column(
            Modifier.fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .border(1.dp, LocalBorder.current, RoundedCornerShape(12.dp))
                .background(MaterialTheme.colorScheme.surface),
            content = content,
        )
    }
}

@Composable
private fun SettingRow(
    title: String,
    description: String? = null,
    content: @Composable RowScope.() -> Unit = {},
) {
    Column {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 13.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(title, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                if (description != null) {
                    Text(description, fontSize = 11.sp, color = LocalMuted.current, lineHeight = 16.sp)
                }
            }
            content()
        }
        HorizontalDivider(color = LocalBorder.current, thickness = .5.dp)
    }
}

@Composable
private fun Toggle(title: String, key: String, default: Boolean, description: String? = null) {
    SettingRow(title, description) {
        Switch(
            checked = prefs.bool(key, default),
            onCheckedChange = { prefs.set(key, it) },
            modifier = Modifier.height(28.dp),
            colors = SwitchDefaults.colors(
                checkedTrackColor = MaterialTheme.colorScheme.primary,
                checkedThumbColor = MaterialTheme.colorScheme.onPrimary,
            ),
        )
    }
}

@Composable
private fun Choice(
    title: String,
    key: String,
    options: List<String>,
    default: String,
    onSelected: ((String) -> Unit)? = null,
) {
    var open by remember { mutableStateOf(false) }
    SettingRow(title) {
        Box {
            TextButton(onClick = { open = true }, contentPadding = PaddingValues(0.dp)) {
                Text(prefs.string(key, default), fontSize = 11.sp)
                Icon(Icons.Outlined.ExpandMore, null, Modifier.size(15.dp))
            }
            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                options.forEach { option ->
                    DropdownMenuItem(
                        text = { Text(option, fontSize = 13.sp) },
                        onClick = {
                            if (onSelected != null) onSelected(option) else prefs.set(key, option)
                            open = false
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun LanguageChoice() {
    var open by remember { mutableStateOf(false) }
    SettingRow("Language") {
        Box {
            TextButton(onClick = { open = true }) {
                Text(languages[prefs.string("language", "auto")] ?: "Auto-detect", fontSize = 11.sp)
            }
            DropdownMenu(
                expanded = open,
                onDismissRequest = { open = false },
                modifier = Modifier.heightIn(max = 360.dp),
            ) {
                languages.forEach { (code, name) ->
                    DropdownMenuItem(
                        text = { Text(name) },
                        onClick = { prefs.set("language", code); open = false },
                    )
                }
            }
        }
    }
}

@Composable
private fun SliderRow(title: String, key: String, default: Int, range: IntRange) {
    Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
        Row {
            Text(title, Modifier.weight(1f), fontSize = 13.sp)
            Text(prefs.int(key, default).toString(), style = mono)
        }
        Slider(
            value = prefs.int(key, default).toFloat(),
            onValueChange = { prefs.set(key, it.toInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
        )
    }
}

@Composable
private fun FluidVoiceCard(
    state: EngineState,
    onImport: (() -> Unit)? = null,
) {
    SettingRow("Fluid Speech Pro", "Parakeet TDT 0.6B v3 · GGUF · Q8_0\n25 European languages · CC BY 4.0") {
        Text("705 MB", style = mono)
    }
    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("6.06% avg WER", style = mono, color = Color(0xFF10B981))
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            listOf("VoxPopuli" to "1.70%", "SPGISpeech" to "2.31%", "Noisy" to "9.83%").forEach { (label, value) ->
                Column {
                    Text(value, style = mono)
                    Text(label, fontSize = 10.sp, color = LocalMuted.current)
                }
            }
        }
        Text(
            "Downloads pre-converted GGUF directly from Hugging Face. No conversion needed. SHA-256 verification is performed by the native downloader.",
            fontSize = 11.sp,
            color = LocalMuted.current,
            lineHeight = 17.sp,
        )
        if (state.downloading) {
            LinearProgressIndicator(progress = { state.progress }, modifier = Modifier.fillMaxWidth())
            Text(
                "${(state.progress * 100).toInt()}% · ${state.speed / 1024} KB/s · ${state.downloadStage}",
                style = mono,
            )
            OutlinedButton(onClick = engine::cancelDownload) { Text("Cancel") }
        } else {
            Button(onClick = engine::download, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Outlined.Download, null, Modifier.size(16.dp))
                Spacer(Modifier.width(7.dp))
                Text("Download Q8_0")
            }
            if (onImport != null) {
                OutlinedButton(onClick = onImport, modifier = Modifier.fillMaxWidth()) {
                    Text("Import Local GGUF")
                }
            }
        }
    }
}

@Composable
private fun ModelSection(onImport: () -> Unit) {
    val models by engine.models.collectAsState()
    val state by engine.state.collectAsState()
    val hasRecommended = models.any {
        it.name.equals(HushEngineController.RECOMMENDED_MODEL_FILENAME, ignoreCase = true)
    }
    val hasOtherModelOnly = models.isNotEmpty() && !hasRecommended
    var recommendationExpanded by rememberSaveable { mutableStateOf(false) }

    Section("Voice Model") {
        // Only show the Fluid Speech Pro download prompt prominently when no model is installed.
        if (models.isEmpty()) {
            FluidVoiceCard(state = state, onImport = onImport)
        } else {
            models.forEach { file ->
                val isActive = engine.selectedModel() == file
                SettingRow(
                    file.name,
                    "${file.length() / 1024 / 1024} MB · ${if (isActive) "Active model" else "Available"}",
                ) {
                    if (isActive) {
                        Badge("Active")
                    } else {
                        TextButton(onClick = { engine.selectModel(file) }) { Text("Use", fontSize = 11.sp) }
                    }
                    var confirm by remember { mutableStateOf(false) }
                    IconButton(onClick = { confirm = true }) {
                        Icon(Icons.Outlined.Delete, "Delete model", Modifier.size(18.dp))
                    }
                    if (confirm) {
                        AlertDialog(
                            onDismissRequest = { confirm = false },
                            title = { Text("Delete model?") },
                            text = { Text(file.name) },
                            confirmButton = {
                                TextButton(onClick = { engine.deleteModel(file); confirm = false }) { Text("Delete") }
                            },
                            dismissButton = {
                                TextButton(onClick = { confirm = false }) { Text("Cancel") }
                            },
                        )
                    }
                }
            }
            Column(Modifier.padding(14.dp)) {
                OutlinedButton(onClick = onImport, modifier = Modifier.fillMaxWidth()) {
                    Text("Import Local GGUF")
                }
            }
        }
    }

    // If a different model is present (without Fluid Speech Pro), hide it under a foldable Recommendation toggle.
    if (hasOtherModelOnly) {
        val expanded = recommendationExpanded || state.downloading
        Section("Recommendation") {
            Row(
                Modifier.fillMaxWidth()
                    .clickable { recommendationExpanded = !recommendationExpanded }
                    .padding(horizontal = 14.dp, vertical = 13.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("Recommended Model", fontSize = 13.sp, fontWeight = FontWeight.Medium)
                    Text(
                        "Fluid Speech Pro (Q8_0) · 705 MB",
                        fontSize = 11.sp,
                        color = LocalMuted.current,
                    )
                }
                Icon(
                    if (expanded) Icons.Outlined.ExpandLess else Icons.Outlined.ExpandMore,
                    contentDescription = if (expanded) "Collapse recommendation" else "Expand recommendation",
                    tint = LocalMuted.current,
                    modifier = Modifier.size(20.dp),
                )
            }
            AnimatedVisibility(visible = expanded) {
                Column {
                    HorizontalDivider(color = LocalBorder.current, thickness = .5.dp)
                    FluidVoiceCard(state = state)
                }
            }
        }
    }
}

@Composable
private fun Sandbox() {
    var text by rememberSaveable { mutableStateOf("") }
    Section("Quick Dictation Sandbox") {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
            Text(
                "Tap below to open your keyboard. Tap the Hush circle to dictate, or drag it anywhere on screen.",
                fontSize = 12.sp,
                color = LocalMuted.current,
            )
            OutlinedTextField(
                value = text,
                onValueChange = { text = it },
                placeholder = { Text("Try dictating here…", fontSize = 13.sp) },
                modifier = Modifier.fillMaxWidth().heightIn(min = 110.dp),
                shape = RoundedCornerShape(9.dp),
            )
        }
    }
}

@Composable
private fun PillStatus(onOpenAutoPauseSetup: () -> Unit) {
    val enabled by HushAccessibilityService.enabled.collectAsState()
    val pausedApp by SensitiveAppWatchService.pausedForApp.collectAsState()
    val context = LocalContext.current
    var refresh by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) refresh++
        }
        lifecycle.lifecycle.addObserver(observer)
        onDispose { lifecycle.lifecycle.removeObserver(observer) }
    }
    val autoPauseOn = prefs.bool(HushAccessibilityService.PREF_AUTO_PAUSE, true)
    val fullAutoReady = remember(refresh) { AccessibilityAutoToggle.isFullAutoReady(context) }

    Section("Keyboard Floating Button") {
        SettingRow(
            when {
                enabled -> "Floating button enabled"
                pausedApp != null -> "Paused for $pausedApp"
                else -> "Enable your floating button"
            },
            if (!enabled && pausedApp != null) {
                "Auto-paused while a banking or UPI app was open"
            } else {
                "Keep your keyboard. Add your voice."
            },
        ) {
            if (enabled) {
                Badge("Enabled")
            } else {
                TextButton(onClick = { openAccessibilitySettings(context) }) {
                    Text(if (pausedApp != null) "Resume" else "Enable")
                }
            }
        }
        if (autoPauseOn && !fullAutoReady) {
            SettingRow(
                "Banking & UPI Auto-Resume",
                "Set up one-time permission so Hush turns back on automatically after payments",
            ) {
                TextButton(onClick = onOpenAutoPauseSetup) { Text("Setup") }
            }
        }
    }
}

@Composable
private fun PermissionsSection() {
    val context = LocalContext.current
    var refresh by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) refresh++
        }
        lifecycle.lifecycle.addObserver(observer)
        onDispose { lifecycle.lifecycle.removeObserver(observer) }
    }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { refresh++ }
    val mic = remember(refresh) {
        context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    }
    val notifications = Build.VERSION.SDK_INT < 33 ||
        context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
    val enabled by HushAccessibilityService.enabled.collectAsState()
    Section("Permissions") {
        SettingRow("Microphone", "Records only when you activate dictation") {
            if (mic) Badge("Allowed") else TextButton(onClick = { request.launch(Manifest.permission.RECORD_AUDIO) }) {
                Text("Allow")
            }
        }
        SettingRow("Notifications", "Shows a quiet notification while Hush is active") {
            if (notifications) {
                Badge("Allowed")
            } else {
                TextButton(onClick = { if (Build.VERSION.SDK_INT >= 33) request.launch(Manifest.permission.POST_NOTIFICATIONS) }) {
                    Text("Allow")
                }
            }
        }
        SettingRow("Keyboard Floating Button", "Enable Hush under Accessibility → Installed apps") {
            if (enabled) {
                Badge("Enabled")
            } else {
                TextButton(onClick = { openAccessibilitySettings(context) }) { Text("Enable") }
            }
        }
        Toggle(
            "Auto-Pause in Banking & UPI Apps",
            HushAccessibilityService.PREF_AUTO_PAUSE,
            true,
            "Turns Hush off when banking or UPI apps open and back on when you leave (configure Auto-Resume in Advanced).",
        )
        var tip by remember { mutableStateOf(false) }
        TextButton(onClick = { tip = !tip }) {
            Text(if (tip) "Hide sideloading tip" else "Android 13+ sideloading tip", fontSize = 12.sp)
        }
        if (tip) {
            Text(
                "For a sideloaded APK, Android may block accessibility. Open App Info → ⋮ → Allow restricted settings, then return to Accessibility and enable Hush.",
                Modifier.padding(horizontal = 14.dp),
                fontSize = 12.sp,
                color = LocalMuted.current,
                lineHeight = 19.sp,
            )
            TextButton(
                onClick = {
                    context.startActivity(
                        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${context.packageName}")),
                    )
                },
            ) { Text("Open App Info") }
        }
    }
}

@Composable
private fun AdvancedPage() {
    Page {
        Heading("Advanced", "Fine-tune your floating button and transcription.")
        Section("Floating Button") {
            val values = listOf("When Keyboard Is Open", "Always", "Hidden")
            var menu by remember { mutableStateOf(false) }
            SettingRow("Visibility") {
                Box {
                    TextButton(onClick = { menu = true }) {
                        Text(
                            when (prefs.string("visibility", PillVisibility.WHEN_KEYBOARD_OPEN.name)) {
                                "ALWAYS" -> "Always"
                                "HIDDEN" -> "Hidden"
                                else -> "When Keyboard Is Open"
                            },
                            fontSize = 10.sp,
                        )
                    }
                    DropdownMenu(menu, { menu = false }) {
                        values.forEachIndexed { i, label ->
                            DropdownMenuItem(
                                text = { Text(label) },
                                onClick = {
                                    prefs.set("visibility", PillVisibility.entries[i].name)
                                    menu = false
                                },
                            )
                        }
                    }
                }
            }
            Choice("Waveform Style", "style", listOf("Minimal", "Compact", "Waveform"), "Minimal")
            Choice("Dock Position", "dock", listOf("Right", "Center", "Left"), "Right") { dock ->
                prefs.setAll("dock" to dock, "pill_custom_pos" to false)
            }
            SettingRow("Button Position", "Drag the circle anywhere on screen") {
                TextButton(
                    onClick = {
                        prefs.setAll(
                            "pill_custom_pos" to false,
                            "pill_pos_x" to 0,
                            "pill_pos_y" to 0,
                            "pill_x" to 0,
                            "pill_y" to 0,
                        )
                    },
                ) { Text("Reset") }
            }
        }
        BankingAutoPauseSection()
        Section("Text Insertion") {
            Choice("Insertion Mode", "insertion", listOf("Smart Insert", "Paste Only", "Clipboard Only"), "Smart Insert")
            Toggle("Append Trailing Space", "trailing_space", true)
            Toggle("Clear Clipboard After Paste", "restore_clipboard", true, "After a successful paste, remove the dictation from your clipboard after 20 seconds")
        }
        Section("Model Lifecycle") {
            var open by remember { mutableStateOf(false) }
            val options = linkedMapOf(
                0 to "Immediately",
                2 to "2 min",
                5 to "5 min",
                10 to "10 min",
                30 to "30 min",
                -1 to "Never",
            )
            SettingRow("Auto-Unload Model", "Release model memory after inactivity") {
                Box {
                    TextButton(onClick = { open = true }) {
                        Text(options[prefs.int("unload", HushSettings.DEFAULT_UNLOAD_MINUTES)] ?: "Immediately")
                    }
                    DropdownMenu(open, { open = false }) {
                        options.forEach { (minutes, label) ->
                            DropdownMenuItem(
                                text = { Text(label) },
                                onClick = {
                                    prefs.set("unload", minutes)
                                    engine.onUnloadSettingChanged()
                                    open = false
                                },
                            )
                        }
                    }
                }
            }
        }
        Section("Transcript Cleanup") {
            Toggle("Filler Word Removal", "remove_fillers", true)
            VocabularyEditor()
            SliderRow("Fuzzy Match Threshold (%)", "fuzzy", 18, 0..50)
        }
        Section("History & Audio") {
            Toggle("Retain Recordings", "retain_recordings", true, "Store audio locally for playback and re-transcription")
            var open by remember { mutableStateOf(false) }
            SettingRow("History Limit") {
                Box {
                    TextButton(onClick = { open = true }) {
                        Text(prefs.int("history_limit", HushSettings.DEFAULT_HISTORY_LIMIT).toString(), style = mono)
                    }
                    DropdownMenu(open, { open = false }) {
                        listOf(5, 10, 25, 50, 100, 250, 500).forEach { n ->
                            DropdownMenuItem(
                                text = { Text(n.toString()) },
                                onClick = {
                                    prefs.set("history_limit", n)
                                    engine.applyHistoryLimit(n)
                                    open = false
                                },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BankingAutoPauseSection() {
    val context = LocalContext.current
    var refresh by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) refresh++
        }
        lifecycle.lifecycle.addObserver(observer)
        onDispose { lifecycle.lifecycle.removeObserver(observer) }
    }
    val hasUsage = remember(refresh) { AccessibilityAutoToggle.hasUsageAccess(context) }
    val hasSecure = remember(refresh) { AccessibilityAutoToggle.hasWriteSecureSettings(context) }
    val fullAuto = hasUsage && hasSecure
    val autoPauseOn = prefs.bool(HushAccessibilityService.PREF_AUTO_PAUSE, true)
    var showAdbGuide by rememberSaveable { mutableStateOf(!hasSecure) }
    var showCustomApps by rememberSaveable { mutableStateOf(false) }

    Section("Banking & UPI Auto-Pause") {
        Toggle(
            "Auto-Pause in Banking & UPI Apps",
            HushAccessibilityService.PREF_AUTO_PAUSE,
            true,
            when {
                fullAuto -> "Turns Hush off when banking, UPI, or security apps open, and automatically turns it right back on when you leave."
                hasUsage -> "Turns Hush off when a banking or UPI app opens and prompts you once you leave. Grant Auto-Resume below for hands-free resume."
                else -> "Turns Hush off when a banking or UPI app opens. Complete the one-time setup below so Hush detects app exit and turns itself back on."
            },
        )
        if (autoPauseOn) {
            SettingRow("Resume Mode", if (fullAuto) "Turns off on open, back on automatically when closed" else "Needs permissions below for automatic resume") {
                Badge(if (fullAuto) "Full Auto" else "Manual")
            }
            SettingRow("Usage Access", "Detects when a banking or UPI app closes") {
                if (hasUsage) {
                    Badge("Allowed")
                } else {
                    TextButton(onClick = { context.startActivity(AccessibilityAutoToggle.usageAccessSettingsIntent(context)) }) {
                        Text("Allow")
                    }
                }
            }
            SettingRow("Auto-Resume Permission", "Allows Hush to re-enable Accessibility automatically") {
                if (hasSecure) {
                    Badge("Ready")
                } else {
                    TextButton(onClick = { showAdbGuide = !showAdbGuide }) {
                        Text(if (showAdbGuide) "Hide" else "Setup")
                    }
                }
            }
            AnimatedVisibility(visible = !hasSecure && showAdbGuide) {
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        "Android requires a one-time ADB grant so an app can turn its own Accessibility service back on. It survives reboots and updates — turn USB Debugging & Developer Options right back off afterward (banking apps often check for Developer Options).",
                        fontSize = 11.sp,
                        color = LocalMuted.current,
                        lineHeight = 17.sp,
                    )
                    Box(
                        Modifier.fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(MaterialTheme.colorScheme.background)
                            .border(1.dp, LocalBorder.current, RoundedCornerShape(8.dp))
                            .padding(10.dp),
                    ) {
                        Text(
                            AccessibilityAutoToggle.ADB_SETUP_COMMAND,
                            style = mono.copy(fontSize = 10.sp, lineHeight = 15.sp),
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(
                            onClick = {
                                copyText(context, AccessibilityAutoToggle.ADB_SETUP_COMMAND)
                                Toast.makeText(context, "ADB command copied", Toast.LENGTH_SHORT).show()
                            },
                        ) { Text("Copy Command") }
                        TextButton(
                            onClick = {
                                refresh++
                                val ready = AccessibilityAutoToggle.isFullAutoReady(context)
                                Toast.makeText(
                                    context,
                                    if (ready) "Auto-Resume is ready!" else "Permission not granted yet",
                                    Toast.LENGTH_SHORT,
                                ).show()
                            },
                        ) { Text("Check Status") }
                    }
                }
            }
            SettingRow(
                "Protected App List",
                "Covers super.money, PhonePe, Paytm, GPay, BHIM, major banks & authenticators",
            ) {
                TextButton(onClick = { showCustomApps = !showCustomApps }) {
                    Text(if (showCustomApps) "Hide" else "Customize")
                }
            }
            AnimatedVisibility(visible = showCustomApps) {
                Column {
                    PackageChipEditor(
                        title = "Extra protected packages",
                        placeholder = "e.g. com.mybank.mobile",
                        prefKey = SensitiveApps.PREF_EXTRA_PACKAGES,
                    )
                    PackageChipEditor(
                        title = "Excluded packages (stay active)",
                        placeholder = "e.g. com.google.android.apps.nbu.paisa.user",
                        prefKey = SensitiveApps.PREF_EXCLUDED_PACKAGES,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PackageChipEditor(title: String, placeholder: String, prefKey: String) {
    var pkg by remember { mutableStateOf("") }
    val items = prefs.string(prefKey).split(',').map { it.trim() }.filter { it.isNotBlank() }
    Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(title, fontSize = 12.sp, color = LocalMuted.current)
        if (items.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                items.forEach { item ->
                    InputChip(
                        selected = false,
                        onClick = { prefs.set(prefKey, items.filter { it != item }.joinToString(",")) },
                        label = { Text(item, style = mono.copy(fontSize = 10.sp)) },
                        trailingIcon = { Icon(Icons.Outlined.Close, "Remove $item", Modifier.size(12.dp)) },
                    )
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                pkg,
                { pkg = it },
                Modifier.weight(1f),
                placeholder = { Text(placeholder, fontSize = 11.sp) },
                singleLine = true,
            )
            TextButton(
                onClick = {
                    val value = pkg.trim().replace(",", "")
                    if (value.isNotEmpty() && items.none { it.equals(value, true) }) {
                        prefs.set(prefKey, (items + value).joinToString(","))
                    }
                    pkg = ""
                },
            ) { Text("Add") }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VocabularyEditor() {
    var word by remember { mutableStateOf("") }
    val words = prefs.string("vocabulary").split(',').map { it.trim() }.filter { it.isNotBlank() }
    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Custom Vocabulary", fontSize = 13.sp)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            words.forEach { item ->
                InputChip(
                    selected = false,
                    onClick = { prefs.set("vocabulary", words.filter { it != item }.joinToString(",")) },
                    label = { Text(item, fontSize = 11.sp) },
                    trailingIcon = { Icon(Icons.Outlined.Close, "Remove $item", Modifier.size(12.dp)) },
                )
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                word,
                { word = it },
                Modifier.weight(1f),
                placeholder = { Text("Add a name or phrase", fontSize = 12.sp) },
                singleLine = true,
            )
            TextButton(
                onClick = {
                    val value = word.trim().replace(",", "")
                    if (value.isNotEmpty() && words.none { it.equals(value, true) }) {
                        prefs.set("vocabulary", (words + value).joinToString(","))
                    }
                    word = ""
                },
            ) { Text("Add") }
        }
    }
}

@Composable
private fun HistoryPage() {
    val entries by engine.history.entries.collectAsState()
    val playing by HushPlayback.playing.collectAsState()
    var query by rememberSaveable { mutableStateOf("") }
    val context = LocalContext.current
    DisposableEffect(Unit) { onDispose { HushPlayback.stop() } }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        Spacer(Modifier.height(5.dp))
        Heading("History", "Your dictations stay on this device.")
        OutlinedTextField(
            query,
            { query = it },
            modifier = Modifier.fillMaxWidth(),
            placeholder = { Text("Search dictations…", fontSize = 13.sp) },
            leadingIcon = { Icon(Icons.Outlined.Search, null) },
            singleLine = true,
            shape = RoundedCornerShape(12.dp),
        )
        Text("${entries.size} saved", style = mono, color = LocalMuted.current)
        val filtered = entries.filter { it.text.contains(query, true) || it.model.contains(query, true) }
        if (filtered.isEmpty()) {
            Column(
                Modifier.fillMaxWidth().padding(vertical = 40.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(Icons.Outlined.MicNone, null, tint = LocalMuted.current)
                Text(
                    if (entries.isEmpty()) "Your words will appear here." else "No matching dictations.",
                    color = LocalMuted.current,
                )
            }
        }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(bottom = 24.dp)) {
            items(filtered, key = { it.id }) { entry ->
                Section(SimpleDateFormat("MMM d · HH:mm", Locale.getDefault()).format(Date(entry.timestamp))) {
                    Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(entry.text, fontSize = 14.sp, lineHeight = 21.sp)
                        Text(
                            "${"%.1f".format(entry.duration / 1000f)}s · ${entry.language} · ${entry.model}",
                            style = mono,
                            color = LocalMuted.current,
                        )
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                            IconButton(
                                onClick = {
                                    engine.history.update(
                                        engine.history.entries.value.map {
                                            if (it.id == entry.id) it.copy(starred = !it.starred) else it
                                        },
                                    )
                                },
                            ) {
                                Icon(if (entry.starred) Icons.Outlined.Star else Icons.Outlined.StarBorder, "Star")
                            }
                            IconButton(onClick = { copyText(context, entry.text) }) {
                                Icon(Icons.Outlined.ContentCopy, "Copy")
                            }
                            IconButton(onClick = { HushPlayback.play(entry) }, enabled = entry.wav.isNotBlank()) {
                                Icon(
                                    if (playing == entry.id) Icons.Outlined.Stop else Icons.Outlined.PlayArrow,
                                    "Play recording",
                                )
                            }
                            IconButton(onClick = { engine.retranscribe(entry) }, enabled = entry.wav.isNotBlank()) {
                                Icon(Icons.Outlined.Refresh, "Re-transcribe")
                            }
                            IconButton(onClick = { engine.history.delete(entry) }) {
                                Icon(Icons.Outlined.Delete, "Delete")
                            }
                        }
                    }
                }
            }
        }
    }
}
