package com.garnet.fas.manager.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControlLawMode
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.HwuiRendererMode
import com.garnet.fas.manager.data.MacroConfig
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.OwnershipMode
import com.garnet.fas.manager.data.ProfileTuning
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.SegmentedStrip
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetPrimitives
import com.garnet.fas.manager.ui.theme.GarnetRadii
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.BoostModeChoice
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.MutationResult
import com.garnet.fas.manager.viewmodel.PerformanceProfileChoice
import com.garnet.fas.manager.viewmodel.TuneStateMapper
import java.util.Locale
import kotlin.math.roundToInt

@Composable
fun PerformanceScreen(
    state: FasUiState,
    onSelectBoostMode: (BoostModeChoice) -> Unit,
    onSelectPerformanceProfile: (PerformanceProfileChoice) -> Unit,
    onUpdateTuneCustomDraft: (ProfileTuning) -> Unit,
    onResetTuneDraft: () -> Unit,
    onSaveTuning: (FasProfile, ProfileTuning) -> Unit,
    onSetControlMode: (ControlLawMode) -> Unit = {},
    onSetEbpfEnabled: (Boolean) -> Unit = {},
    onSetDisableAllTweaks: (Boolean) -> Unit = {},
    onSaveMacroConfig: (MacroConfig) -> Unit = {},
    onNavigateToGames: () -> Unit = {},
    onDisableGameMonitoringOnly: (GameProfileEntry) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val connected = state.connection is ConnectionState.Connected
    val controlsEnabled = connected && !state.isBusy
    val cfg = state.config
    val snap = state.snapshot

    val persistedOpMode = cfg?.general?.operating_mode ?: snap?.operating_mode ?: OperatingMode.MONITORING_ONLY
    val persistedTier = cfg?.general?.activation_tier ?: snap?.activation_tier ?: ActivationTier.MONITOR_ONLY
    val persistedSysMode = cfg?.general?.system_profile_mode ?: snap?.system_profile_mode ?: SystemProfileMode.AUTO
    val persistedFasProfile = cfg?.general?.profile ?: snap?.profile ?: FasProfile.GAMING
    val persistedCustom = cfg?.profiles?.custom ?: ProfileTuning()
    val killSwitch = snap?.disable_all_tweaks ?: cfg?.general?.disable_all_tweaks ?: false
    val ownership = snap?.ownership_mode ?: OwnershipMode.UNKNOWN_OWNERSHIP
    val macroCfg = cfg?.macro_orch ?: MacroConfig()
    val macroCaps = snap?.macro_caps
    val standaloneActive = ownership == OwnershipMode.STANDALONE && persistedTier != ActivationTier.MONITOR_ONLY && !killSwitch

    val selectedBoostMode = TuneStateMapper.deriveBoostMode(persistedOpMode, persistedTier)
    val selectedProfileChoice = TuneStateMapper.deriveProfileChoice(persistedSysMode, persistedFasProfile)
    val effectiveDraft = state.effectiveTuneDraft()
    val customDraft = effectiveDraft.customTuning
    val customModified = customDraft != persistedCustom
    val anyModified = effectiveDraft.isDirty || customModified

    var advancedExpanded by rememberSaveable { mutableStateOf(false) }

    val tierLabel = when (persistedTier) {
        ActivationTier.MONITOR_ONLY -> "Monitor Only"
        ActivationTier.CONTROLLED -> "Manual (Fixed)"
        ActivationTier.AUTONOMOUS -> "Autonomous"
    }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("tune_screen")
    ) {
        // Axis 1: Boost Mode (actuation permission)
        item {
            SectionHeader(
                title = "Boost mode",
                meta = "Tier: $tierLabel"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                SegmentedStrip(
                    options = listOf(
                        BoostModeChoice.SMART_BOOST to "Smart Boost",
                        BoostModeChoice.MONITOR_ONLY to "Monitor Only",
                        BoostModeChoice.OFF to "Off"
                    ),
                    selected = selectedBoostMode,
                    enabled = controlsEnabled,
                    onSelect = onSelectBoostMode,
                    modifier = Modifier.testTag("boost_mode_strip")
                )
                Text(
                    text = selectedBoostMode.description,
                    fontSize = 12.sp,
                    color = c.textSecondary
                )
                if (!connected) {
                    Text(
                        text = "Daemon offline. Connect before changing boost settings.",
                        fontSize = 11.sp,
                        color = c.statusWarnText
                    )
                }

                // Mutation feedback (honest pending / partial failure / error)
                when (val mr = state.mutation.lastResult) {
                    is MutationResult.Pending -> StatusBadge("Pending: ${mr.label}", c.textSecondary, c.surfaceControl)
                    is MutationResult.PartialFailure -> Text(mr.message, fontSize = 11.sp, color = c.statusWarnText)
                    is MutationResult.Failed -> Text(mr.message, fontSize = 11.sp, color = c.accentText)
                    else -> {}
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // Axis 2: Performance Profile (5 frozen choices; enforces tier-preservation asymmetry)
        item {
            SectionHeader(
                title = "Performance profile",
                trailing = {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        if (anyModified) {
                            StatusBadge(
                                text = "Modified",
                                fg = c.statusWarnText,
                                bg = c.statusWarnBg,
                                modifier = Modifier.testTag("tune_modified_badge")
                            )
                        }
                        Text(
                            text = selectedProfileChoice.label,
                            fontSize = 11.sp,
                            color = c.textMuted
                        )
                    }
                }
            )
            Column(modifier = Modifier.fillMaxWidth()) {
                PerformanceProfileChoice.entries.forEachIndexed { idx, choice ->
                    val isSelected = selectedProfileChoice == choice
                    val tierHint = if (choice == PerformanceProfileChoice.ADAPTIVE) {
                        if (persistedOpMode == OperatingMode.ADAPTIVE && persistedTier != ActivationTier.MONITOR_ONLY) {
                            "Sets tier to Autonomous"
                        } else {
                            "Keeps Boost mode off or monitoring until enabled above"
                        }
                    } else if (persistedTier == ActivationTier.CONTROLLED) {
                        "Preserves Manual (Fixed) tier"
                    } else {
                        null
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .defaultMinSize(minHeight = 56.dp)
                            .clickable(enabled = controlsEnabled, role = Role.RadioButton) {
                                onSelectPerformanceProfile(choice)
                            }
                            .padding(horizontal = GarnetSpacing.lg, vertical = 8.dp)
                            .testTag("profile_choice_${choice.name.lowercase(Locale.US)}")
                            .semantics {
                                selected = isSelected
                                contentDescription = choice.label
                            },
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        RadioButton(
                            selected = isSelected,
                            onClick = null,
                            enabled = controlsEnabled,
                            colors = RadioButtonDefaults.colors(selectedColor = c.accentPrimary)
                        )
                        Column(modifier = Modifier.padding(start = 10.dp).weight(1f)) {
                            Text(
                                text = choice.label,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Medium,
                                color = if (controlsEnabled) c.textPrimary else c.textMuted
                            )
                            Text(
                                text = choice.description,
                                fontSize = 12.sp,
                                color = c.textSecondary
                            )
                            if (tierHint != null) {
                                Text(
                                    text = tierHint,
                                    fontSize = 11.sp,
                                    color = c.textMuted
                                )
                            }
                        }
                    }
                    if (idx < PerformanceProfileChoice.entries.lastIndex) {
                        HorizontalDivider(
                            color = c.hairline.copy(alpha = 0.5f),
                            modifier = Modifier.padding(horizontal = GarnetSpacing.lg)
                        )
                    }
                }
                if (anyModified) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = GarnetSpacing.lg, vertical = 8.dp),
                        horizontalArrangement = Arrangement.End
                    ) {
                        OutlinedButton(
                            onClick = onResetTuneDraft,
                            enabled = !state.isBusy,
                            modifier = Modifier
                                .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                .testTag("tune_reset_button")
                        ) {
                            Text("Reset unsaved", fontSize = 12.sp)
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // Pause All Tweaks — kept separate from Boost Mode choices
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 60.dp)
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                    Text(
                        text = "Pause all tweaks",
                        fontSize = 14.sp,
                        fontWeight = FontWeight.Medium,
                        color = if (killSwitch) c.statusWarnText else c.textPrimary
                    )
                    Text(
                        text = "Stops active tweaks immediately and restores defaults without changing Boost mode or profile.",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                }
                Switch(
                    checked = killSwitch,
                    enabled = controlsEnabled,
                    onCheckedChange = onSetDisableAllTweaks,
                    modifier = Modifier.testTag("pause_all_tweaks_switch")
                )
            }

            // Per-game override notice if foreground game differs from global configuration
            val activeGame = snap?.active_game
            val perGameMon = activeGame != null && activeGame.monitoring_only && persistedOpMode == OperatingMode.ADAPTIVE
            val perGameProfOverride = activeGame != null && activeGame.profile != persistedFasProfile
            if (perGameMon || perGameProfOverride) {
                val gameEntry = state.games.find { it.pkg == activeGame!!.pkg }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 6.dp)
                        .clip(RoundedCornerShape(GarnetRadii.pill))
                        .background(c.statusWarnBg)
                        .border(GarnetStroke.hairline, c.statusWarn.copy(alpha = 0.5f), RoundedCornerShape(GarnetRadii.pill))
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    val msg = buildString {
                        append("${activeGame!!.display_name} overrides global settings: ")
                        if (perGameMon) append("Monitor Only")
                        if (perGameMon && perGameProfOverride) append(" · ")
                        if (perGameProfOverride) append("profile ${activeGame.profile.name.lowercase(Locale.US)}")
                    }
                    Text(msg, fontSize = 12.sp, color = c.statusWarnText)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (perGameMon && gameEntry != null) {
                            OutlinedButton(
                                onClick = { onDisableGameMonitoringOnly(gameEntry) },
                                modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            ) {
                                Text("Enable boost", fontSize = 12.sp)
                            }
                        }
                        OutlinedButton(
                            onClick = onNavigateToGames,
                            modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        ) {
                            Text("Edit game", fontSize = 12.sp)
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // Per-screen collapsible Advanced Settings (Screen Color Boost & Bypass Charging Guard removed to System -> Hardware Capabilities)
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 52.dp)
                    .clickable { advancedExpanded = !advancedExpanded }
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                    .testTag("tune_advanced_toggle"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Advanced settings",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = c.textPrimary
                    )
                    Text(
                        text = "Boost style, frame sensor, kernel tunables, global renderer, and custom parameters",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                }
                Text(
                    text = if (advancedExpanded) "Hide" else "Show",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                    color = c.accentText
                )
            }

            AnimatedVisibility(
                visible = advancedExpanded,
                enter = expandVertically(tween(GarnetPrimitives.MotionFastMs)),
                exit = shrinkVertically(tween(GarnetPrimitives.MotionFastMs))
            ) {
                val macroUnlocked = controlsEnabled && standaloneActive
                val waltOk = macroCaps?.walt_available == true
                val ufsOk = macroCaps?.ufs_read_ahead_paths?.isNotEmpty() == true
                val bgOk = macroCaps?.bg_contention_file != null
                val hwuiOk = macroCaps?.hwui_override_supported == true
                val advisedMib = macroCaps?.advised_preload_mib ?: 0L
                val controlMode = snap?.actuation?.control_mode ?: cfg?.general?.control_mode ?: ControlLawMode.ADPF_PID
                val ebpfEnabled = cfg?.observer?.use_ebpf_uprobe ?: true

                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(c.surfaceBand)
                        .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp)
                        .testTag("tune_advanced_content"),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    Text("Boost style (control law)", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                    Text("PID reacts smoothly to frame drops; Discrete Steps uses fixed boost levels. Live.", fontSize = 11.sp, color = c.textMuted)
                    SegmentedStrip(
                        options = listOf(
                            ControlLawMode.ADPF_PID to "PID (Smooth)",
                            ControlLawMode.DISCRETE_TIERS to "Discrete Steps"
                        ),
                        selected = controlMode,
                        enabled = controlsEnabled,
                        onSelect = onSetControlMode
                    )

                    Row(
                        modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = GarnetSpacing.minTouch),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
                            Text("Fast frame sensor (eBPF)", fontSize = 13.sp, color = c.textPrimary)
                            val ebpfSub = when {
                                snap?.observer_backend == "dual_plane_ebpf" -> "Active: eBPF uprobe"
                                !snap?.ebpf_fallback_reason.isNullOrBlank() -> "Fallback active: ${snap?.ebpf_fallback_reason}"
                                ebpfEnabled -> "Enabled (falls back to SurfaceFlinger if unavailable)"
                                else -> "Disabled (using SurfaceFlinger)"
                            }
                            Text(ebpfSub, fontSize = 11.sp, color = c.textMuted)
                        }
                        Switch(
                            checked = ebpfEnabled,
                            enabled = controlsEnabled,
                            onCheckedChange = onSetEbpfEnabled
                        )
                    }

                    HorizontalDivider(color = c.hairline)

                    if (!standaloneActive) {
                        Text(
                            text = when {
                                killSwitch -> "Turn off Pause all tweaks to unlock optional tunables."
                                persistedTier == ActivationTier.MONITOR_ONLY -> "Switch Boost mode to Smart Boost to unlock optional tunables."
                                else -> "Unavailable: another system tool may share ownership of these nodes."
                            },
                            fontSize = 11.sp,
                            color = c.statusWarnText
                        )
                    }

                    AdvancedToggleRow(
                        title = "WALT scheduling control",
                        subtitle = if (waltOk) "Live (journaled). Applies probed WALT presets and releases on thermal limit."
                        else "Unavailable: no writable walt/* tunables on active CPU governor.",
                        statusLabel = if (waltOk) "Live" else "Unsupported",
                        checked = macroCfg.enable_walt_tuning,
                        enabled = macroUnlocked && waltOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_walt_tuning = it)) }
                    )

                    AdvancedToggleRow(
                        title = "UFS read-ahead tuning",
                        subtitle = if (ufsOk) "Live during Gaming (journaled). ${macroCaps?.ufs_read_ahead_paths?.size ?: 0} queue node(s)."
                        else "Unavailable: no writable UFS read_ahead_kb nodes detected.",
                        statusLabel = if (ufsOk) "Live" else "Unsupported",
                        checked = macroCfg.enable_ufs_tuning,
                        enabled = macroUnlocked && ufsOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_ufs_tuning = it)) }
                    )

                    AdvancedToggleRow(
                        title = "Game-file preload",
                        subtitle = "Advisory (posix_fadvise WILLNEED, up to 256 MiB / 15% free RAM). Advised: $advisedMib MiB.",
                        statusLabel = "Partial",
                        checked = macroCfg.enable_game_preload,
                        enabled = macroUnlocked,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_game_preload = it)) }
                    )

                    AdvancedToggleRow(
                        title = "Background cgroup management",
                        subtitle = if (bgOk) "Live during Gaming (journaled). 50% proportional reduction on background CPU share."
                        else "Unavailable: background cgroup weight/shares node not found.",
                        statusLabel = if (bgOk) "Live" else "Unsupported",
                        checked = macroCfg.enable_bg_contention_mgmt,
                        enabled = macroUnlocked && bgOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_bg_contention_mgmt = it)) }
                    )

                    AdvancedToggleRow(
                        title = "Tier 1 game-thread priority",
                        subtitle = "Live (journaled). Sets nice -6 and BE/0 ioprio on SCHED_OTHER Tier 1 threads.",
                        statusLabel = "Live",
                        checked = macroCfg.enable_thread_priority,
                        enabled = macroUnlocked,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_thread_priority = it)) }
                    )

                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = "HWUI graphics renderer (global)",
                                fontSize = 13.sp,
                                color = if (hwuiOk) c.textPrimary else c.textSecondary
                            )
                            StatusBadge(
                                text = if (hwuiOk) "Live" else "Unsupported",
                                fg = if (hwuiOk) c.statusStableText else c.textMuted,
                                bg = if (hwuiOk) c.statusStableBg else c.surfaceControl
                            )
                        }
                        Text(
                            text = macroCaps?.hwui_reason?.ifBlank { null }
                                ?: if (hwuiOk) "Applies on next app launch via debug.hwui.renderer."
                                else "Unavailable: resetprop missing and debug.hwui.renderer is unset.",
                            fontSize = 11.sp,
                            color = c.textMuted
                        )
                        SegmentedStrip(
                            options = listOf(
                                HwuiRendererMode.DEFAULT to "Default",
                                HwuiRendererMode.SKIA_GL to "OpenGL",
                                HwuiRendererMode.SKIA_VK to "Vulkan"
                            ),
                            selected = macroCfg.hwui_renderer,
                            enabled = macroUnlocked && hwuiOk,
                            onSelect = { mode ->
                                onSaveMacroConfig(
                                    macroCfg.copy(
                                        enable_hwui_renderer_override = mode != HwuiRendererMode.DEFAULT,
                                        hwui_renderer = mode
                                    )
                                )
                            }
                        )
                    }

                    HorizontalDivider(color = c.hairline)

                    // Custom Profile Parameters (saved via UpdateProfileTuning; Reset restores persisted config)
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text("Custom profile parameters", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                            if (customModified) {
                                StatusBadge("Modified", c.statusWarnText, c.statusWarnBg)
                            }
                        }
                        Text(
                            text = "Target FPS: ${customDraft.target_fps} FPS",
                            style = TextStyle(fontSize = 12.sp, color = c.textPrimary, fontFeatureSettings = "tnum")
                        )
                        SegmentedStrip(
                            options = listOf(60 to "60", 90 to "90", 120 to "120"),
                            selected = customDraft.target_fps,
                            enabled = connected,
                            onSelect = { onUpdateTuneCustomDraft(customDraft.copy(target_fps = it)) }
                        )
                        Text(
                            text = "Sensitivity: ${String.format(Locale.US, "%.2f", customDraft.sensitivity)}",
                            style = TextStyle(fontSize = 12.sp, color = c.textPrimary, fontFeatureSettings = "tnum")
                        )
                        Slider(
                            value = customDraft.sensitivity.toFloat(),
                            onValueChange = { onUpdateTuneCustomDraft(customDraft.copy(sensitivity = it.toDouble())) },
                            valueRange = 0.2f..1.0f,
                            enabled = connected,
                            colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                        )
                        Text(
                            text = "Cooldown: ${customDraft.cooldown_ms} ms",
                            style = TextStyle(fontSize = 12.sp, color = c.textPrimary, fontFeatureSettings = "tnum")
                        )
                        Slider(
                            value = customDraft.cooldown_ms.toFloat(),
                            onValueChange = { onUpdateTuneCustomDraft(customDraft.copy(cooldown_ms = it.roundToInt().toLong())) },
                            valueRange = 300f..2000f,
                            enabled = connected,
                            colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                        )
                        Text(
                            text = "Max boost strength: ${((customDraft.max_uclamp_min / 1024f) * 100f).roundToInt()}% (${customDraft.max_uclamp_min}/1024)",
                            style = TextStyle(fontSize = 12.sp, color = c.textPrimary, fontFeatureSettings = "tnum")
                        )
                        Slider(
                            value = customDraft.max_uclamp_min.toFloat(),
                            onValueChange = { onUpdateTuneCustomDraft(customDraft.copy(max_uclamp_min = it.roundToInt())) },
                            valueRange = 128f..896f,
                            enabled = connected,
                            colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            OutlinedButton(
                                onClick = onResetTuneDraft,
                                enabled = !state.isBusy && customModified,
                                modifier = Modifier
                                    .weight(0.9f)
                                    .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            ) {
                                Text("Reset", fontSize = 12.sp)
                            }
                            Button(
                                onClick = { onSaveTuning(FasProfile.CUSTOM, customDraft) },
                                enabled = controlsEnabled,
                                colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                                modifier = Modifier
                                    .weight(1.3f)
                                    .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            ) {
                                Text("Save custom", fontSize = 12.sp)
                            }
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}

@Composable
private fun AdvancedToggleRow(
    title: String,
    subtitle: String,
    statusLabel: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    val c = GarnetTheme.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .defaultMinSize(minHeight = GarnetSpacing.minTouch),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(title, fontSize = 13.sp, color = if (enabled) c.textPrimary else c.textSecondary)
                val badgeFg = when (statusLabel) {
                    "Live" -> c.statusStableText
                    "Partial" -> c.statusWarnText
                    else -> c.textMuted
                }
                val badgeBg = when (statusLabel) {
                    "Live" -> c.statusStableBg
                    "Partial" -> c.statusWarnBg
                    else -> c.surfaceControl
                }
                StatusBadge(statusLabel, badgeFg, badgeBg)
            }
            Text(subtitle, fontSize = 11.sp, color = c.textMuted)
        }
        Switch(
            checked = checked,
            enabled = enabled,
            onCheckedChange = onCheckedChange
        )
    }
}
