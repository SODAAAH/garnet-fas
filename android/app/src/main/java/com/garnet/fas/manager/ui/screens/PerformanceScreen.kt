package com.garnet.fas.manager.ui.screens

import androidx.compose.animation.animateContentSize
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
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
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import java.util.Locale
import kotlin.math.roundToInt

@Composable
fun PerformanceScreen(
    state: FasUiState,
    onSetMode: (OperatingMode) -> Unit,
    onSetProfile: (FasProfile) -> Unit,
    onSaveTuning: (FasProfile, ProfileTuning) -> Unit,
    onSetControlMode: (ControlLawMode) -> Unit = {},
    onSetEbpfEnabled: (Boolean) -> Unit = {},
    onSetActivationTier: (ActivationTier) -> Unit = {},
    onSetSystemProfileMode: (SystemProfileMode) -> Unit = {},
    onSetDisableAllTweaks: (Boolean) -> Unit = {},
    onSaveMacroConfig: (MacroConfig) -> Unit = {},
    onNavigateToGames: () -> Unit = {},
    onDisableGameMonitoringOnly: (GameProfileEntry) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val connected = state.connection is ConnectionState.Connected
    val cfg = state.config
    val activeMode = state.snapshot?.operating_mode ?: cfg?.general?.operating_mode ?: OperatingMode.MONITORING_ONLY
    val activeProfile = state.snapshot?.profile ?: cfg?.general?.profile ?: FasProfile.GAMING

    val currentCustom = cfg?.profiles?.custom ?: ProfileTuning()
    var targetFps by remember(currentCustom) { mutableIntStateOf(currentCustom.target_fps) }
    var sensitivity by remember(currentCustom) { mutableFloatStateOf(currentCustom.sensitivity.toFloat()) }
    var cooldownMs by remember(currentCustom) { mutableFloatStateOf(currentCustom.cooldown_ms.toFloat()) }
    var maxUclamp by remember(currentCustom) { mutableFloatStateOf(currentCustom.max_uclamp_min.toFloat()) }

    LaunchedEffect(cfg) {
        cfg?.profiles?.custom?.let {
            targetFps = it.target_fps
            sensitivity = it.sensitivity.toFloat()
            cooldownMs = it.cooldown_ms.toFloat()
            maxUclamp = it.max_uclamp_min.toFloat()
        }
    }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
    ) {
        item {
            SectionHeader(
                title = "Operating Mode",
                meta = if (connected) "Live" else "Offline"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .animateContentSize()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                SegmentedStrip(
                    options = listOf(
                        OperatingMode.DISABLED to "Off",
                        OperatingMode.MONITORING_ONLY to "Watch Only",
                        OperatingMode.ADAPTIVE to "Smart Boost"
                    ),
                    selected = activeMode,
                    enabled = connected && !state.isBusy,
                    onSelect = onSetMode
                )
                val tier = state.snapshot?.activation_tier ?: cfg?.general?.activation_tier ?: ActivationTier.MONITOR_ONLY
                val sysMode = state.snapshot?.system_profile_mode ?: cfg?.general?.system_profile_mode ?: SystemProfileMode.AUTO
                val killSwitch = state.snapshot?.disable_all_tweaks ?: cfg?.general?.disable_all_tweaks ?: false
                val ownership = state.snapshot?.ownership_mode ?: OwnershipMode.UNKNOWN_OWNERSHIP
                val macroCfg = cfg?.macro_orch ?: MacroConfig()
                val macroCaps = state.snapshot?.macro_caps
                val standaloneActive = ownership == OwnershipMode.STANDALONE && tier != ActivationTier.MONITOR_ONLY && !killSwitch

                Text("Control Level", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                Text(
                    when (tier) {
                        ActivationTier.MONITOR_ONLY -> "Watch Only: tracks FPS and heat without changing phone speed (safest)."
                        ActivationTier.CONTROLLED -> "Manual: boosts games using the power profile you pick below."
                        ActivationTier.AUTONOMOUS -> "Automatic: switches profiles for you when gaming, idle, or low battery."
                    },
                    fontSize = 11.sp,
                    color = c.textMuted
                )
                SegmentedStrip(
                    options = listOf(
                        ActivationTier.MONITOR_ONLY to "Watch Only",
                        ActivationTier.CONTROLLED to "Manual",
                        ActivationTier.AUTONOMOUS to "Automatic"
                    ),
                    selected = tier,
                    enabled = connected && !state.isBusy,
                    onSelect = onSetActivationTier
                )

                Text("Power Profile", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                Text("Choose how aggressive the phone should feel. Does not change Control Level above.", fontSize = 11.sp, color = c.textMuted)
                SegmentedStrip(
                    options = listOf(
                        SystemProfileMode.AUTO to "Auto",
                        SystemProfileMode.GAMING to "Gaming",
                        SystemProfileMode.BALANCED to "Balanced",
                        SystemProfileMode.ECO to "Battery",
                        SystemProfileMode.DISABLED to "Off"
                    ),
                    selected = sysMode,
                    enabled = connected && !state.isBusy,
                    onSelect = onSetSystemProfileMode
                )

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 48.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Pause All Tweaks", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = if (killSwitch) c.statusWarn else c.textPrimary)
                        Text("Quickly stop all boosts and restore default phone settings", fontSize = 11.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = killSwitch,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = onSetDisableAllTweaks
                    )
                }

                HorizontalDivider(color = c.hairline.copy(alpha = 0.55f))
                Text(
                    text = "Extra Performance Options (Optional)",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = c.textSecondary
                )
                if (!standaloneActive) {
                    Text(
                        text = if (killSwitch) "Turn off Pause All Tweaks to enable these options."
                        else if (tier == ActivationTier.MONITOR_ONLY) "Switch Control Level to Manual or Automatic to unlock these options."
                        else "Locked because another system tool may be modifying these settings.",
                        fontSize = 10.sp,
                        color = c.textMuted
                    )
                }

                val macroUnlocked = connected && !state.isBusy && standaloneActive
                val waltOk = macroCaps?.walt_available == true
                val ufsOk = macroCaps?.ufs_read_ahead_paths?.isNotEmpty() == true
                val bgOk = macroCaps?.bg_contention_file != null
                val hwuiOk = macroCaps?.hwui_override_supported == true
                val advisedMib = macroCaps?.advised_preload_mib ?: 0L
                val activeMacros = macroCaps?.active_macros ?: emptyList()

                if (activeMacros.isNotEmpty()) {
                    Text(
                        text = "Active: ${activeMacros.joinToString(" · ")}",
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Medium,
                        color = c.statusStable
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("CPU Scheduler Tuning (WALT)", fontSize = 12.sp, color = if (waltOk) c.textPrimary else c.textSecondary)
                        Text(
                            if (waltOk) "Applies probed allowlisted WALT presets per profile; restored on exit/thermal limit."
                            else "Unavailable: no writable walt/* tunables found on active CPU governor.",
                            fontSize = 10.sp,
                            color = c.textMuted
                        )
                    }
                    Switch(
                        checked = macroCfg.enable_walt_tuning,
                        enabled = macroUnlocked && waltOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_walt_tuning = it)) }
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Faster Storage Reading (UFS)", fontSize = 12.sp, color = if (ufsOk) c.textPrimary else c.textSecondary)
                        Text(
                            if (ufsOk) "Tunes read_ahead_kb during Gaming on ${macroCaps?.ufs_read_ahead_paths?.size ?: 0} UFS node(s); iostats untouched."
                            else "Unavailable: no writable /sys/block/sd*/queue/read_ahead_kb nodes detected.",
                            fontSize = 10.sp,
                            color = c.textMuted
                        )
                    }
                    Switch(
                        checked = macroCfg.enable_ufs_tuning,
                        enabled = macroUnlocked && ufsOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_ufs_tuning = it)) }
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Limit Background Apps", fontSize = 12.sp, color = if (bgOk) c.textPrimary else c.textSecondary)
                        Text(
                            if (bgOk) "Proportional 50% reduction on background cgroup during Gaming; exact restore on exit."
                            else "Unavailable: background cgroup CPU weight/shares node not discovered.",
                            fontSize = 10.sp,
                            color = c.textMuted
                        )
                    }
                    Switch(
                        checked = macroCfg.enable_bg_contention_mgmt,
                        enabled = macroUnlocked && bgOk,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_bg_contention_mgmt = it)) }
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Preload Game Files (Advisory)", fontSize = 12.sp, color = c.textPrimary)
                        Text(
                            "posix_fadvise WILLNEED up to min(256 MiB, 15% free RAM) · advised: ${advisedMib} MiB (not guaranteed resident).",
                            fontSize = 10.sp,
                            color = c.textMuted
                        )
                    }
                    Switch(
                        checked = macroCfg.enable_game_preload,
                        enabled = macroUnlocked,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_game_preload = it)) }
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Game Thread Priority (Tier 1)", fontSize = 12.sp, color = c.textPrimary)
                        Text("Sets nice -6 & BE/0 ioprio strictly on SCHED_OTHER Tier 1 threads with start_ticks restore.", fontSize = 10.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = macroCfg.enable_thread_priority,
                        enabled = macroUnlocked,
                        onCheckedChange = { onSaveMacroConfig(macroCfg.copy(enable_thread_priority = it)) }
                    )
                }

                Text(
                    "Graphics Renderer (All New Apps)",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                    color = if (hwuiOk) c.textPrimary else c.textSecondary
                )
                Text(
                    macroCaps?.hwui_reason?.ifBlank { null }
                        ?: if (hwuiOk) "Global launch-time debug.hwui.renderer via JournalManager."
                        else "Unavailable: resetprop missing and debug.hwui.renderer is unset.",
                    fontSize = 10.sp,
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

                Column(modifier = Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("Screen Color Boost (Locked)", fontSize = 12.sp, color = c.textSecondary)
                    Text("Disabled for safety until your ROM can cleanly restore original colors.", fontSize = 10.sp, color = c.textMuted)
                    Text("Bypass Charging Guard (Locked)", fontSize = 12.sp, color = c.textSecondary, modifier = Modifier.padding(top = 4.dp))
                    Text("Not enabled yet — waiting for real-device charging safety tests.", fontSize = 10.sp, color = c.statusWarn)
                }

                val modeDesc = when (activeMode) {
                    OperatingMode.DISABLED -> "Idle — phone runs on factory defaults."
                    OperatingMode.MONITORING_ONLY -> "Watches FPS and temperatures without changing speed."
                    OperatingMode.ADAPTIVE -> "Adjusts CPU boost automatically while keeping temperatures safe."
                }
                Text(modeDesc, fontSize = 12.sp, color = c.textSecondary)

                val controlMode = state.snapshot?.actuation?.control_mode
                    ?: cfg?.general?.control_mode
                    ?: ControlLawMode.ADPF_PID
                Text("Boost Style", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                Text("Smart Boost (PID) reacts smoothly to frame drops; Simple Steps uses fixed levels.", fontSize = 10.sp, color = c.textMuted)
                SegmentedStrip(
                    options = listOf(
                        ControlLawMode.ADPF_PID to "Smart Boost",
                        ControlLawMode.DISCRETE_TIERS to "Simple Steps"
                    ),
                    selected = controlMode,
                    enabled = connected && !state.isBusy,
                    onSelect = onSetControlMode
                )

                val ebpfEnabled = cfg?.observer?.use_ebpf_uprobe ?: true
                val ebpfSubtitle = when {
                    state.snapshot?.observer_backend == "dual_plane_ebpf" -> "Active — fast low-latency frame reader"
                    !state.snapshot?.ebpf_fallback_reason.isNullOrBlank() -> "Using standard FPS reader (fast sensor unavailable on this kernel)"
                    ebpfEnabled -> "On — switches to standard FPS reader automatically if needed"
                    else -> "Off — using standard Android FPS reader"
                }
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = 52.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Fast Frame Sensor (eBPF)", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                        Text(ebpfSubtitle, fontSize = 11.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = ebpfEnabled,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = onSetEbpfEnabled
                    )
                }

                val activeGame = state.snapshot?.active_game
                val globalProf = cfg?.general?.profile
                val perGameMon = activeGame != null && activeGame.monitoring_only && activeMode == OperatingMode.ADAPTIVE
                val perGameProfOverride = activeGame != null && globalProf != null && activeGame.profile != globalProf
                if (perGameMon || perGameProfOverride) {
                    val gameEntry = state.games.find { it.pkg == activeGame!!.pkg }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(6.dp))
                            .background(c.statusWarnBg)
                            .border(1.dp, c.statusWarn.copy(alpha = 0.45f), RoundedCornerShape(6.dp))
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        val msg = buildString {
                            append("${activeGame!!.display_name} override: ")
                            if (perGameMon) append("Monitor-Only enabled")
                            if (perGameMon && perGameProfOverride) append(" · ")
                            if (perGameProfOverride) append("profile=${activeGame.profile.name}")
                        }
                        Text(msg, fontSize = 11.sp, color = c.statusWarn)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (perGameMon && gameEntry != null) {
                                OutlinedButton(onClick = { onDisableGameMonitoringOnly(gameEntry) }) {
                                    Text("Disable Monitor-Only", fontSize = 11.sp)
                                }
                            }
                            OutlinedButton(onClick = onNavigateToGames) {
                                Text("Edit Game", fontSize = 11.sp)
                            }
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        item {
            SectionHeader(title = "Global Profile", meta = activeProfile.name)
            val profiles = listOf(
                Triple(FasProfile.BALANCED, "Balanced", "Cooler & lighter battery use · gentle speed boost"),
                Triple(FasProfile.GAMING, "Gaming", "Smooth everyday gaming · good balance of heat & FPS"),
                Triple(FasProfile.COMPETITIVE, "Competitive", "Fastest reaction to frame drops · higher heat & battery use"),
                Triple(FasProfile.CUSTOM, "Custom", "Adjust sliders yourself below")
            )
            profiles.forEachIndexed { idx, (prof, title, subtitle) ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = 52.dp)
                        .clickable(enabled = connected && !state.isBusy, role = Role.RadioButton) {
                            onSetProfile(prof)
                        }
                        .padding(horizontal = GarnetSpacing.lg, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    RadioButton(
                        selected = activeProfile == prof,
                        onClick = null,
                        enabled = connected && !state.isBusy,
                        colors = RadioButtonDefaults.colors(selectedColor = c.accentPrimary)
                    )
                    Column(modifier = Modifier.padding(start = 10.dp)) {
                        Text(title, fontSize = 14.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                        Text(subtitle, fontSize = 11.sp, color = c.textMuted)
                    }
                }
                if (idx < profiles.lastIndex) {
                    HorizontalDivider(color = c.hairline.copy(alpha = 0.5f), modifier = Modifier.padding(horizontal = GarnetSpacing.lg))
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        if (activeProfile == FasProfile.CUSTOM) {
            item {
                SectionHeader(title = "Custom Parameters", meta = "garnet-fas.toml")
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Text("Target FPS: $targetFps Hz", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                    SegmentedStrip(
                        options = listOf(60 to "60 Hz", 90 to "90 Hz", 120 to "120 Hz"),
                        selected = targetFps,
                        enabled = connected,
                        onSelect = { targetFps = it }
                    )

                    Text("Reaction Speed: ${String.format(Locale.US, "%.2f", sensitivity)}", fontSize = 12.sp, color = c.textPrimary)
                    Slider(
                        value = sensitivity,
                        onValueChange = { sensitivity = it },
                        valueRange = 0.2f..1.0f,
                        enabled = connected,
                        colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                    )

                    Text("Wait Time Between Changes: ${cooldownMs.roundToInt()} ms", fontSize = 12.sp, color = c.textPrimary)
                    Slider(
                        value = cooldownMs,
                        onValueChange = { cooldownMs = it },
                        valueRange = 300f..2000f,
                        enabled = connected,
                        colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                    )

                    Text("Max Boost Strength: ${((maxUclamp / 1024f) * 100f).roundToInt()}% (${maxUclamp.roundToInt()}/1024)", fontSize = 12.sp, color = c.textPrimary)
                    Slider(
                        value = maxUclamp,
                        onValueChange = { maxUclamp = it },
                        valueRange = 128f..896f,
                        enabled = connected,
                        colors = SliderDefaults.colors(thumbColor = c.accentPrimary, activeTrackColor = c.accentPrimary)
                    )

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        OutlinedButton(
                            onClick = {
                                targetFps = 120
                                sensitivity = 0.70f
                                cooldownMs = 750f
                                maxUclamp = 640f
                            },
                            enabled = connected && !state.isBusy,
                            modifier = Modifier
                                .weight(0.85f)
                                .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        ) {
                            Text("Reset")
                        }
                        Button(
                            onClick = {
                                onSaveTuning(
                                    FasProfile.CUSTOM,
                                    currentCustom.copy(
                                        target_fps = targetFps,
                                        sensitivity = sensitivity.toDouble(),
                                        cooldown_ms = cooldownMs.roundToInt().toLong(),
                                        max_uclamp_min = maxUclamp.roundToInt()
                                    )
                                )
                            },
                            enabled = connected && !state.isBusy,
                            colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                            modifier = Modifier
                                .weight(1.35f)
                                .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        ) {
                            Text("Save Custom")
                        }
                    }
                }
                HorizontalDivider(color = c.hairline, thickness = 1.dp)
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}
