package com.garnet.fas.manager

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControlLawMode
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.MacroConfig
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.SessionRecordingMode
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.export.SessionExporter
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.screens.DashboardScreen
import com.garnet.fas.manager.ui.screens.GamesScreen
import com.garnet.fas.manager.ui.screens.HistoryScreen
import com.garnet.fas.manager.ui.screens.PerformanceScreen
import com.garnet.fas.manager.ui.screens.SessionDetailScreen
import com.garnet.fas.manager.ui.screens.SystemScreen
import com.garnet.fas.manager.ui.theme.GarnetFasTheme
import com.garnet.fas.manager.ui.theme.GarnetPrimitives
import com.garnet.fas.manager.ui.theme.GarnetRadii
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.BoostModeChoice
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.FasViewModel
import com.garnet.fas.manager.viewmodel.PerformanceProfileChoice
import com.garnet.fas.manager.viewmodel.SystemSection

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            val sysDark = isSystemInDarkTheme()
            var darkTheme by rememberSaveable { mutableStateOf(sysDark) }
            val vm: FasViewModel = viewModel()
            val state by vm.uiState.collectAsStateWithLifecycle()
            val lifecycleOwner = LocalLifecycleOwner.current

            DisposableEffect(lifecycleOwner) {
                val observer = LifecycleEventObserver { _, event ->
                    when (event) {
                        Lifecycle.Event.ON_START -> vm.onForegroundChanged(true)
                        Lifecycle.Event.ON_STOP -> vm.onForegroundChanged(false)
                        else -> {}
                    }
                }
                lifecycleOwner.lifecycle.addObserver(observer)
                onDispose {
                    lifecycleOwner.lifecycle.removeObserver(observer)
                    vm.onForegroundChanged(false)
                }
            }

            GarnetFasTheme(darkTheme = darkTheme) {
                GarnetManagerShell(
                    state = state,
                    darkTheme = darkTheme,
                    onToggleTheme = { darkTheme = !darkTheme },
                    onSelectBoostMode = vm::selectBoostMode,
                    onSelectPerformanceProfile = vm::selectPerformanceProfile,
                    onUpdateTuneCustomDraft = vm::updateTuneDraftCustom,
                    onResetTuneDraft = vm::resetTuneDraft,
                    onSaveTuning = vm::updateProfileTuning,
                    onSetControlMode = vm::setControlMode,
                    onSetEbpfEnabled = vm::setEbpfEnabled,
                    onSetDisableAllTweaks = vm::setDisableAllTweaks,
                    onSaveMacroConfig = vm::setMacroConfig,
                    onOpenGameDraft = vm::openGameDraft,
                    onUpdateGameDraft = vm::updateGameDraft,
                    onClearGameDraft = vm::clearGameDraft,
                    onUpsertGame = vm::upsertGameProfile,
                    onLoadGameIcon = vm::loadIconForPackage,
                    onRefresh = vm::refreshNow,
                    onExport = vm::exportDiagnostics,
                    onSafeDisable = vm::safeDisableDaemon,
                    onClearBanners = vm::clearBanners,
                    onRefreshSecondary = vm::refreshSecondaryData,
                    onRefreshHistory = { reset -> vm.refreshHistory(reset) },
                    onStartManualSession = vm::startManualSession,
                    onStopManualSession = vm::stopManualSession,
                    onSetSessionRecordingMode = vm::setSessionRecordingMode,
                    onOpenSessionDetail = vm::openSessionDetail,
                    onCloseSessionDetail = vm::closeSessionDetail,
                    onExportSessions = { list, forShare -> vm.exportSessions(list, includeLogs = true, forShare = forShare) },
                    onExportAllSessions = { forShare -> vm.exportAllSessions(forShare = forShare) },
                    onExportLogsOnly = { forShare -> vm.exportLogsOnly(forShare = forShare) },
                    onCancelExport = vm::cancelExport,
                    onCopyZipToUri = vm::copyZipToUri,
                    onClearExportTargets = vm::clearExportTargets,
                    onReportExportError = vm::reportExportError
                )
            }
        }
    }
}

internal object NavIcons {
    val Monitor: ImageVector by lazy {
        vectorIcon("Monitor") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
                moveTo(4f, 15.5f)
                arcTo(8.5f, 8.5f, 0f, isMoreThanHalf = true, isPositiveArc = true, 20f, 15.5f)
                moveTo(12f, 14f)
                lineTo(16f, 9.5f)
                moveTo(7f, 18.5f)
                lineTo(17f, 18.5f)
            }
        }
    }
    val Tune: ImageVector by lazy {
        vectorIcon("Tune") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round) {
                moveTo(4f, 6f); lineTo(8f, 6f)
                moveTo(12f, 6f); lineTo(20f, 6f)
                moveTo(10f, 4f); arcTo(2f, 2f, 0f, isMoreThanHalf = true, isPositiveArc = true, 9.99f, 4f)
                moveTo(4f, 12f); lineTo(14f, 12f)
                moveTo(18f, 12f); lineTo(20f, 12f)
                moveTo(16f, 10f); arcTo(2f, 2f, 0f, isMoreThanHalf = true, isPositiveArc = true, 15.99f, 10f)
                moveTo(4f, 18f); lineTo(10f, 18f)
                moveTo(14f, 18f); lineTo(20f, 18f)
                moveTo(12f, 16f); arcTo(2f, 2f, 0f, isMoreThanHalf = true, isPositiveArc = true, 11.99f, 16f)
            }
        }
    }
    val Games: ImageVector by lazy {
        vectorIcon("Games") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
                moveTo(6.5f, 8f); lineTo(17.5f, 8f)
                curveTo(20f, 8f, 21.5f, 10.5f, 21f, 14.5f)
                lineTo(20.2f, 17.5f)
                curveTo(19.6f, 19f, 17.8f, 19f, 16.8f, 17.6f)
                lineTo(14.8f, 15f); lineTo(9.2f, 15f)
                lineTo(7.2f, 17.6f)
                curveTo(6.2f, 19f, 4.4f, 19f, 3.8f, 17.5f)
                lineTo(3f, 14.5f)
                curveTo(2.5f, 10.5f, 4f, 8f, 6.5f, 8f); close()
                moveTo(6.2f, 11.5f); lineTo(9.2f, 11.5f)
                moveTo(7.7f, 10f); lineTo(7.7f, 13f)
                moveTo(15.2f, 10.8f); lineTo(15.3f, 10.8f)
                moveTo(17.3f, 12.4f); lineTo(17.4f, 12.4f)
            }
        }
    }
    val History: ImageVector by lazy {
        vectorIcon("History") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
                moveTo(3f, 12f)
                arcTo(9f, 9f, 0f, isMoreThanHalf = true, isPositiveArc = true, 6f, 18.7f)
                moveTo(12f, 7f); lineTo(12f, 12f); lineTo(15.5f, 14f)
            }
        }
    }
    val System: ImageVector by lazy {
        vectorIcon("System") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
                moveTo(6f, 6f); lineTo(18f, 6f); lineTo(18f, 18f); lineTo(6f, 18f); close()
                moveTo(9.5f, 9.5f); lineTo(14.5f, 9.5f); lineTo(14.5f, 14.5f); lineTo(9.5f, 14.5f); close()
                moveTo(9f, 3f); lineTo(9f, 6f)
                moveTo(15f, 3f); lineTo(15f, 6f)
                moveTo(9f, 18f); lineTo(9f, 21f)
                moveTo(15f, 18f); lineTo(15f, 21f)
                moveTo(3f, 9f); lineTo(6f, 9f)
                moveTo(3f, 15f); lineTo(6f, 15f)
                moveTo(18f, 9f); lineTo(21f, 9f)
                moveTo(18f, 15f); lineTo(21f, 15f)
            }
        }
    }
    val Sun: ImageVector by lazy {
        vectorIcon("Sun") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round) {
                moveTo(12f, 2.5f); lineTo(12f, 4.5f)
                moveTo(12f, 19.5f); lineTo(12f, 21.5f)
                moveTo(5.3f, 5.3f); lineTo(6.7f, 6.7f)
                moveTo(17.3f, 17.3f); lineTo(18.7f, 18.7f)
                moveTo(2.5f, 12f); lineTo(4.5f, 12f)
                moveTo(19.5f, 12f); lineTo(21.5f, 12f)
                moveTo(5.3f, 18.7f); lineTo(6.7f, 17.3f)
                moveTo(17.3f, 6.7f); lineTo(18.7f, 5.3f)
                moveTo(12f, 8f); arcTo(4f, 4f, 0f, isMoreThanHalf = true, isPositiveArc = false, 12f, 16f)
                arcTo(4f, 4f, 0f, isMoreThanHalf = true, isPositiveArc = false, 12f, 8f)
            }
        }
    }
    val Moon: ImageVector by lazy {
        vectorIcon("Moon") {
            path(stroke = SolidColor(Color.White), strokeLineWidth = 1.9f, strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round) {
                moveTo(20.5f, 13.5f)
                arcTo(8.5f, 8.5f, 0f, isMoreThanHalf = true, isPositiveArc = true, 10.5f, 3.5f)
                arcTo(6.5f, 6.5f, 0f, isMoreThanHalf = false, isPositiveArc = false, 20.5f, 13.5f)
                close()
            }
        }
    }

    private fun vectorIcon(name: String, block: ImageVector.Builder.() -> Unit): ImageVector =
        ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f
        ).apply(block).build()
}

private enum class NavDest(val label: String, val icon: ImageVector, val testTag: String) {
    MONITOR("Monitor", NavIcons.Monitor, "nav_monitor"),
    TUNE("Tune", NavIcons.Tune, "nav_tune"),
    GAMES("Games", NavIcons.Games, "nav_games"),
    HISTORY("History", NavIcons.History, "nav_history"),
    SYSTEM("System", NavIcons.System, "nav_system")
}

@Composable
fun GarnetManagerShell(
    state: FasUiState,
    darkTheme: Boolean,
    initialTab: Int = 0,
    onToggleTheme: () -> Unit = {},
    onSelectBoostMode: (BoostModeChoice) -> Unit = {},
    onSelectPerformanceProfile: (PerformanceProfileChoice) -> Unit = {},
    onUpdateTuneCustomDraft: (ProfileTuning) -> Unit = {},
    onResetTuneDraft: () -> Unit = {},
    onSaveTuning: (FasProfile, ProfileTuning) -> Unit = { _, _ -> },
    onSetControlMode: (ControlLawMode) -> Unit = {},
    onSetEbpfEnabled: (Boolean) -> Unit = {},
    onSetDisableAllTweaks: (Boolean) -> Unit = {},
    onSaveMacroConfig: (MacroConfig) -> Unit = {},
    onOpenGameDraft: (GameProfileEntry) -> Unit = {},
    onUpdateGameDraft: (GameProfileEntry) -> Unit = {},
    onClearGameDraft: () -> Unit = {},
    onUpsertGame: (GameProfileEntry) -> Unit = {},
    onLoadGameIcon: (String) -> Unit = {},
    onRefresh: () -> Unit = {},
    onExport: () -> Unit = {},
    onSafeDisable: () -> Unit = {},
    onClearBanners: () -> Unit = {},
    onRefreshSecondary: () -> Unit = {},
    onRefreshHistory: (Boolean) -> Unit = {},
    onStartManualSession: (String) -> Unit = {},
    onStopManualSession: (String?) -> Unit = {},
    onSetSessionRecordingMode: (Boolean, SessionRecordingMode) -> Unit = { _, _ -> },
    onOpenSessionDetail: (SessionSummary) -> Unit = {},
    onCloseSessionDetail: () -> Unit = {},
    onExportSessions: (List<SessionSummary>, Boolean) -> Unit = { _, _ -> },
    onExportAllSessions: (Boolean) -> Unit = {},
    onExportLogsOnly: (Boolean) -> Unit = {},
    onCancelExport: () -> Unit = {},
    onCopyZipToUri: (java.io.File, android.net.Uri) -> Unit = { _, _ -> },
    onClearExportTargets: () -> Unit = {},
    onReportExportError: (String) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val context = LocalContext.current
    val saveLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        val f = state.readySaveZip
        if (uri != null && f != null) {
            onCopyZipToUri(f, uri)
        } else {
            onClearExportTargets()
        }
    }

    LaunchedEffect(state.readyShareZip) {
        val f = state.readyShareZip ?: return@LaunchedEffect
        val chooserRes = SessionExporter.buildShareChooserIntent(
            context = context,
            zipFile = f,
            subject = "GARNET FAS Session Export",
            chooserTitle = "Share session export"
        )
        chooserRes.fold(
            onSuccess = { chooser ->
                val launchRes = runCatching { context.startActivity(chooser) }
                launchRes.onFailure { err ->
                    onReportExportError("Unable to open Android share sheet: ${err.message ?: "unknown error"}")
                }
            },
            onFailure = { err ->
                onReportExportError("Unable to prepare shared ZIP: ${err.message ?: "file unavailable"}")
            }
        )
        onClearExportTargets()
    }

    LaunchedEffect(state.readySaveZip) {
        val f = state.readySaveZip ?: return@LaunchedEffect
        saveLauncher.launch(f.name)
    }

    BackHandler(enabled = state.selectedSession != null) {
        onCloseSessionDetail()
    }
    var selectedTab by rememberSaveable { mutableIntStateOf(initialTab.coerceIn(0, NavDest.entries.lastIndex)) }
    var systemTarget by remember { mutableStateOf(SystemSection.TOP) }
    var systemNavNonce by remember { mutableIntStateOf(0) }
    var showShortSessions by rememberSaveable { mutableStateOf(false) }
    val dests = NavDest.entries

    fun navigateToSystem(section: SystemSection) {
        systemTarget = section
        systemNavNonce += 1
        selectedTab = NavDest.SYSTEM.ordinal
        onRefreshSecondary()
    }

    val managerVer = BuildConfig.VERSION_NAME
    val engineVer = state.snapshot?.engine_version?.takeIf { it.isNotBlank() }
    val deviceCode = state.snapshot?.device_codename?.takeIf { it.isNotBlank() } ?: "garnet"
    val connected = state.connection is ConnectionState.Connected
    val paused = state.liveTelemetry.isPaused

    Scaffold(
        containerColor = c.canvas,
        topBar = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.canvas)
                    .statusBarsPadding()
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = GarnetSpacing.sm),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Garnet FAS",
                            fontSize = 18.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = c.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            text = "Manager $managerVer · Engine ${engineVer ?: "—"} · $deviceCode",
                            fontSize = 11.sp,
                            color = c.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.testTag("header_versions")
                        )
                    }
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        if (connected && paused) {
                            StatusBadge(
                                text = "Paused",
                                fg = c.statusWarnText,
                                bg = c.statusWarnBg,
                                modifier = Modifier.testTag("header_paused_badge")
                            )
                        }
                        StatusBadge(
                            text = if (connected) "Live" else "Offline",
                            fg = if (connected) c.statusStableText else c.accentText,
                            bg = if (connected) c.statusStableBg else c.accentMuted,
                            modifier = Modifier.testTag("header_conn_badge")
                        )
                        IconButton(
                            onClick = onToggleTheme,
                            modifier = Modifier
                                .defaultMinSize(minWidth = GarnetSpacing.minTouch, minHeight = GarnetSpacing.minTouch)
                                .testTag("theme_toggle")
                        ) {
                            Icon(
                                imageVector = if (darkTheme) NavIcons.Sun else NavIcons.Moon,
                                contentDescription = if (darkTheme) "Switch to light theme" else "Switch to dark theme",
                                tint = c.textSecondary,
                                modifier = Modifier.size(20.dp)
                            )
                        }
                    }
                }

                AnimatedVisibility(
                    visible = state.errorBanner != null,
                    enter = fadeIn(tween(GarnetPrimitives.MotionFastMs)) + expandVertically(tween(GarnetPrimitives.MotionFastMs)),
                    exit = fadeOut(tween(GarnetPrimitives.MotionFastMs)) + shrinkVertically(tween(GarnetPrimitives.MotionFastMs))
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = GarnetSpacing.lg, vertical = 4.dp)
                            .background(c.accentMuted, RoundedCornerShape(GarnetRadii.pill))
                            .clickable { onClearBanners() }
                            .padding(horizontal = 10.dp, vertical = 8.dp)
                            .testTag("error_banner")
                    ) {
                        Text(state.errorBanner.orEmpty(), fontSize = 12.sp, color = c.textPrimary)
                    }
                }

                AnimatedVisibility(
                    visible = state.statusBanner != null,
                    enter = fadeIn(tween(GarnetPrimitives.MotionFastMs)) + expandVertically(tween(GarnetPrimitives.MotionFastMs)),
                    exit = fadeOut(tween(GarnetPrimitives.MotionFastMs)) + shrinkVertically(tween(GarnetPrimitives.MotionFastMs))
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = GarnetSpacing.lg, vertical = 4.dp)
                            .background(c.statusStableBg, RoundedCornerShape(GarnetRadii.pill))
                            .clickable { onClearBanners() }
                            .padding(horizontal = 10.dp, vertical = 8.dp)
                            .testTag("status_banner")
                    ) {
                        Text(state.statusBanner.orEmpty(), fontSize = 12.sp, color = c.textPrimary)
                    }
                }
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        },
        bottomBar = {
            Column {
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
                NavigationBar(
                    containerColor = c.surfaceBand,
                    tonalElevation = 0.dp
                ) {
                    dests.forEachIndexed { idx, dest ->
                        NavigationBarItem(
                            selected = selectedTab == idx,
                            onClick = {
                                selectedTab = idx
                                if (idx == NavDest.SYSTEM.ordinal || idx == NavDest.GAMES.ordinal) {
                                    onRefreshSecondary()
                                }
                                if (idx == NavDest.HISTORY.ordinal) {
                                    onRefreshHistory(true)
                                }
                            },
                            icon = { Icon(dest.icon, contentDescription = null, modifier = Modifier.size(20.dp)) },
                            label = { Text(dest.label, fontSize = 11.sp, maxLines = 1) },
                            modifier = Modifier.testTag(dest.testTag),
                            colors = NavigationBarItemDefaults.colors(
                                selectedIconColor = c.accentPrimary,
                                selectedTextColor = c.textPrimary,
                                indicatorColor = c.accentMuted,
                                unselectedIconColor = c.textMuted,
                                unselectedTextColor = c.textMuted
                            )
                        )
                    }
                }
            }
        }
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
        ) {
            Crossfade(
                targetState = dests[selectedTab],
                animationSpec = tween(GarnetPrimitives.MotionFastMs),
                label = "tab_crossfade"
            ) { currentDest ->
                when (currentDest) {
                    NavDest.MONITOR -> DashboardScreen(
                        state = state,
                        showShortSessions = showShortSessions,
                        onToggleShowShort = { showShortSessions = !showShortSessions },
                        onNavigateToGames = { selectedTab = NavDest.GAMES.ordinal },
                        onOpenSystem = { navigateToSystem(SystemSection.TOP) },
                        onOpenRecovery = { navigateToSystem(SystemSection.RECOVERY) },
                        onOpenDiagnostics = { navigateToSystem(SystemSection.DIAGNOSTICS) },
                        onDisableGameMonitoringOnly = { entry -> onUpsertGame(entry.copy(monitoring_only = false)) }
                    )
                    NavDest.TUNE -> PerformanceScreen(
                        state = state,
                        onSelectBoostMode = onSelectBoostMode,
                        onSelectPerformanceProfile = onSelectPerformanceProfile,
                        onUpdateTuneCustomDraft = onUpdateTuneCustomDraft,
                        onResetTuneDraft = onResetTuneDraft,
                        onSaveTuning = onSaveTuning,
                        onSetControlMode = onSetControlMode,
                        onSetEbpfEnabled = onSetEbpfEnabled,
                        onSetDisableAllTweaks = onSetDisableAllTweaks,
                        onSaveMacroConfig = onSaveMacroConfig,
                        onNavigateToGames = { selectedTab = NavDest.GAMES.ordinal },
                        onDisableGameMonitoringOnly = { entry -> onUpsertGame(entry.copy(monitoring_only = false)) }
                    )
                    NavDest.GAMES -> GamesScreen(
                        state = state,
                        onOpenGameDraft = onOpenGameDraft,
                        onUpdateGameDraft = onUpdateGameDraft,
                        onClearGameDraft = onClearGameDraft,
                        onUpsertGame = onUpsertGame,
                        onLoadGameIcon = onLoadGameIcon
                    )
                    NavDest.HISTORY -> {
                        val sel = state.selectedSession
                        if (sel != null) {
                            SessionDetailScreen(
                                session = sel,
                                parsedCsv = state.selectedSessionCsv,
                                isLoading = state.selectedSessionLoading,
                                errorText = state.selectedSessionError,
                                onBack = onCloseSessionDetail,
                                onShare = { s -> onExportSessions(listOf(s), true) },
                                onSave = { s -> onExportSessions(listOf(s), false) },
                                formatHint = state.sessionFormats[sel.session_id]
                            )
                        } else {
                            HistoryScreen(
                                state = state,
                                onRefreshHistory = onRefreshHistory,
                                onStartManual = onStartManualSession,
                                onStopManual = onStopManualSession,
                                onSetRecordingMode = onSetSessionRecordingMode,
                                onOpenDetail = onOpenSessionDetail,
                                onExportSessions = onExportSessions,
                                onExportAll = onExportAllSessions,
                                onExportLogs = onExportLogsOnly,
                                onCancelExport = onCancelExport
                            )
                        }
                    }
                    NavDest.SYSTEM -> SystemScreen(
                        state = state,
                        targetSection = systemTarget,
                        navigationNonce = systemNavNonce,
                        showShortSessions = showShortSessions,
                        onToggleShowShort = { showShortSessions = !showShortSessions },
                        onRefresh = onRefresh,
                        onExport = onExport,
                        onSafeDisable = onSafeDisable
                    )
                }
            }
        }
    }
}
