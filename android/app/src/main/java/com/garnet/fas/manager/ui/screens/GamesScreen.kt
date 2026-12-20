package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.background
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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.GlDriverMode
import com.garnet.fas.manager.data.OwnershipMode
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.SegmentedStrip
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState

@Composable
fun GamesScreen(
    state: FasUiState,
    onUpsertGame: (GameProfileEntry) -> Unit
) {
    val c = GarnetTheme.colors
    val connected = state.connection is ConnectionState.Connected
    val cfg = state.config
    val tier = state.snapshot?.activation_tier ?: cfg?.general?.activation_tier ?: ActivationTier.MONITOR_ONLY
    val killSwitch = state.snapshot?.disable_all_tweaks ?: cfg?.general?.disable_all_tweaks ?: false
    val ownership = state.snapshot?.ownership_mode ?: OwnershipMode.UNKNOWN_OWNERSHIP
    val standaloneActive = ownership == OwnershipMode.STANDALONE && tier != ActivationTier.MONITOR_ONLY && !killSwitch
    val macroCaps = state.snapshot?.macro_caps
    val macroUnlocked = connected && !state.isBusy && standaloneActive
    val angleOk = macroCaps?.angle_driver_available == true
    val gmOk = macroCaps?.gamemanager_downscale_available == true
    val configuredPackages = state.games.map { it.pkg }.toSet()
    val unconfiguredInstalled = state.installedCandidates.filter { it.packageName !in configuredPackages }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
    ) {
        item {
            SectionHeader(
                title = "Per-Game Rules",
                meta = "${state.games.size} configured"
            )
        }

        if (state.games.isEmpty()) {
            item {
                Text(
                    text = if (connected) "No games configured." else "Connect to daemon to edit game rules.",
                    fontSize = 13.sp,
                    color = c.textMuted,
                    modifier = Modifier.padding(GarnetSpacing.lg)
                )
            }
        }

        itemsIndexed(state.games, key = { _, g -> g.pkg }) { idx, game ->
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(if (idx % 2 == 0) c.surfaceBand else c.canvas)
                    .padding(horizontal = GarnetSpacing.lg, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(game.display_name, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = c.textPrimary)
                        Text(game.pkg, fontSize = 11.sp, color = c.textMuted)
                    }
                    StatusBadge(
                        text = if (!game.enabled) "Off" else if (game.monitoring_only) "Monitor" else "${game.target_fps} FPS",
                        fg = if (game.enabled && !game.monitoring_only) c.statusStable else c.textSecondary,
                        bg = if (game.enabled && !game.monitoring_only) c.statusStableBg else c.surfaceControl
                    )
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("Enabled", fontSize = 13.sp, color = c.textPrimary)
                    Switch(
                        checked = game.enabled,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = { onUpsertGame(game.copy(enabled = it)) }
                    )
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Watch Only", fontSize = 13.sp, color = c.textPrimary)
                        Text("Track FPS without boosting this game", fontSize = 11.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = game.monitoring_only,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = { onUpsertGame(game.copy(monitoring_only = it)) }
                    )
                }

                SegmentedStrip(
                    options = listOf(30 to "30", 45 to "45", 60 to "60", 90 to "90", 120 to "120"),
                    selected = game.target_fps,
                    enabled = connected && !state.isBusy,
                    onSelect = { onUpsertGame(game.copy(target_fps = it)) }
                )

                SegmentedStrip(
                    options = listOf(
                        FasProfile.BALANCED to "Balanced",
                        FasProfile.GAMING to "Gaming",
                        FasProfile.COMPETITIVE to "Competitive",
                        FasProfile.CUSTOM to "Custom"
                    ),
                    selected = game.profile,
                    enabled = connected && !state.isBusy,
                    onSelect = { onUpsertGame(game.copy(profile = it)) }
                )

                Text("Graphics Driver (ANGLE)", fontSize = 11.sp, color = if (angleOk) c.textPrimary else c.textSecondary)
                SegmentedStrip(
                    options = listOf(
                        GlDriverMode.DEFAULT to "Default",
                        GlDriverMode.ANGLE to "ANGLE",
                        GlDriverMode.NATIVE to "Native"
                    ),
                    selected = game.gl_driver,
                    enabled = macroUnlocked && angleOk,
                    onSelect = { onUpsertGame(game.copy(gl_driver = it)) }
                )
                Text(
                    macroCaps?.angle_reason?.ifBlank { null }
                        ?: if (angleOk) "Paired journaled ANGLE driver selection (applies on next launch)."
                        else "Unavailable: no exact ANGLE package or system ANGLE libraries found.",
                    fontSize = 10.sp,
                    color = c.textMuted
                )

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Light Boost Mode", fontSize = 12.sp, color = c.textPrimary)
                        Text("Uses a gentler boost to save battery and reduce heat (never overrides thermal limits)", fontSize = 10.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = game.lite_mode,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = { onUpsertGame(game.copy(lite_mode = it)) }
                    )
                }

                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = 44.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Do Not Disturb While Playing", fontSize = 12.sp, color = if (macroUnlocked) c.textPrimary else c.textSecondary)
                        Text("Switches zen_mode=1 only when currently Off; restores on focus loss.", fontSize = 10.sp, color = c.textMuted)
                    }
                    Switch(
                        checked = game.dnd_during_game,
                        enabled = macroUnlocked,
                        onCheckedChange = { onUpsertGame(game.copy(dnd_during_game = it)) }
                    )
                }

                val hzOptions = listOf<Pair<Int?, String>>(null to "Auto", 60 to "60", 90 to "90", 120 to "120")
                Text("Screen Refresh Override", fontSize = 11.sp, color = if (macroUnlocked) c.textPrimary else c.textSecondary)
                SegmentedStrip(
                    options = hzOptions,
                    selected = game.display_refresh_override_hz,
                    enabled = macroUnlocked,
                    onSelect = { onUpsertGame(game.copy(display_refresh_override_hz = it)) }
                )

                Text("Render Resolution (GameManager Downscale)", fontSize = 11.sp, color = if (gmOk) c.textPrimary else c.textSecondary)
                val dsOptions = listOf<Pair<Float?, String>>(
                    null to "100%", 0.90f to "90%", 0.80f to "80%", 0.70f to "70%", 0.60f to "60%"
                )
                SegmentedStrip(
                    options = dsOptions,
                    selected = game.gamemanager_downscale,
                    enabled = macroUnlocked && gmOk,
                    onSelect = { onUpsertGame(game.copy(gamemanager_downscale = it)) }
                )
                Text(
                    macroCaps?.gamemanager_reason?.ifBlank { null }
                        ?: if (gmOk) "Lossless round-trip GameManager downscale (0.60..=0.90, next launch)."
                        else "Unavailable: ROM cmd game lacks verified list-modes/list-configs/--downscale.",
                    fontSize = 10.sp,
                    color = c.textMuted
                )
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        if (unconfiguredInstalled.isNotEmpty()) {
            item {
                SectionHeader(title = "Add Installed Game", meta = "${unconfiguredInstalled.size} found")
            }
            itemsIndexed(unconfiguredInstalled, key = { _, item -> item.packageName }) { idx, cand ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(cand.label, fontSize = 13.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                        Text(cand.packageName, fontSize = 11.sp, color = c.textMuted)
                    }
                    OutlinedButton(
                        enabled = connected && !state.isBusy,
                        onClick = {
                            onUpsertGame(
                                GameProfileEntry(
                                    pkg = cand.packageName,
                                    display_name = cand.label,
                                    enabled = true,
                                    target_fps = 120,
                                    profile = FasProfile.GAMING,
                                    monitoring_only = true
                                )
                            )
                        },
                        modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                    ) {
                        Text("Add", fontSize = 12.sp)
                    }
                }
                if (idx < unconfiguredInstalled.lastIndex) {
                    HorizontalDivider(color = c.hairline.copy(alpha = 0.5f), modifier = Modifier.padding(horizontal = GarnetSpacing.lg))
                }
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}
