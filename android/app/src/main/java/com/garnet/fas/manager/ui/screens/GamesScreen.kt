package com.garnet.fas.manager.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.GlDriverMode
import com.garnet.fas.manager.data.OwnershipMode
import com.garnet.fas.manager.ui.components.AppIconBadge
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.SegmentedStrip
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetPrimitives
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import java.util.Locale

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun GamesScreen(
    state: FasUiState,
    onOpenGameDraft: (GameProfileEntry) -> Unit = {},
    onUpdateGameDraft: (GameProfileEntry) -> Unit = {},
    onClearGameDraft: () -> Unit = {},
    onUpsertGame: (GameProfileEntry) -> Unit = {},
    onLoadGameIcon: (String) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val connected = state.connection is ConnectionState.Connected
    val cfg = state.config
    val globalProfile = cfg?.general?.profile ?: state.snapshot?.profile ?: FasProfile.GAMING
    val tier = state.snapshot?.activation_tier ?: cfg?.general?.activation_tier ?: ActivationTier.MONITOR_ONLY
    val killSwitch = state.snapshot?.disable_all_tweaks ?: cfg?.general?.disable_all_tweaks ?: false
    val ownership = state.snapshot?.ownership_mode ?: OwnershipMode.UNKNOWN_OWNERSHIP
    val standaloneActive = ownership == OwnershipMode.STANDALONE && tier != ActivationTier.MONITOR_ONLY && !killSwitch
    val macroCaps = state.snapshot?.macro_caps
    val macroUnlocked = connected && !state.isBusy && standaloneActive
    val angleOk = macroCaps?.angle_driver_available == true
    val gmOk = macroCaps?.gamemanager_downscale_available == true

    val configuredPackages = remember(state.games) { state.games.map { it.pkg }.toSet() }
    val unconfiguredInstalled = remember(state.installedCandidates, configuredPackages) {
        state.installedCandidates.filter { it.packageName !in configuredPackages }
    }

    var showAddGameSheet by rememberSaveable { mutableStateOf(false) }
    var showDiscardDialog by remember { mutableStateOf(false) }
    var displayAdvancedExpanded by rememberSaveable { mutableStateOf(false) }

    val activeDraft = state.editDraft.gameDraft

    fun requestCloseGameSheet() {
        if (activeDraft?.isDirty == true) {
            showDiscardDialog = true
        } else {
            onClearGameDraft()
            displayAdvancedExpanded = false
        }
    }

    if (showDiscardDialog && activeDraft != null) {
        AlertDialog(
            onDismissRequest = { showDiscardDialog = false },
            containerColor = c.surfaceBand,
            title = { Text("Discard changes?", color = c.textPrimary) },
            text = {
                Text(
                    "You have unsaved changes for ${activeDraft.draft.display_name}.",
                    color = c.textSecondary,
                    fontSize = 13.sp
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        showDiscardDialog = false
                        onUpsertGame(activeDraft.draft)
                        displayAdvancedExpanded = false
                    },
                    enabled = connected && !state.isBusy,
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                    modifier = Modifier.testTag("discard_dialog_save")
                ) {
                    Text("Save")
                }
            },
            dismissButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(
                        onClick = { showDiscardDialog = false },
                        modifier = Modifier.testTag("discard_dialog_keep")
                    ) {
                        Text("Continue editing", color = c.textSecondary)
                    }
                    TextButton(
                        onClick = {
                            showDiscardDialog = false
                            onClearGameDraft()
                            displayAdvancedExpanded = false
                        },
                        modifier = Modifier.testTag("discard_dialog_discard")
                    ) {
                        Text("Discard", color = c.accentText)
                    }
                }
            }
        )
    }

    // Add Game Bottom Sheet
    if (showAddGameSheet) {
        val addSheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        ModalBottomSheet(
            onDismissRequest = { showAddGameSheet = false },
            sheetState = addSheetState,
            containerColor = c.surfaceBand
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(bottom = 24.dp)
                    .testTag("add_game_sheet")
            ) {
                SectionHeader(
                    title = "Add game",
                    meta = "${unconfiguredInstalled.size} available"
                )
                if (unconfiguredInstalled.isEmpty()) {
                    Text(
                        text = "No unconfigured installed games found.",
                        fontSize = 13.sp,
                        color = c.textSecondary,
                        modifier = Modifier.padding(GarnetSpacing.lg)
                    )
                } else {
                    LazyColumn(modifier = Modifier.fillMaxWidth()) {
                        itemsIndexed(
                            items = unconfiguredInstalled,
                            key = { _, item -> item.packageName }
                        ) { idx, cand ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .defaultMinSize(minHeight = 56.dp)
                                    .padding(horizontal = GarnetSpacing.lg, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                AppIconBadge(
                                    label = cand.label,
                                    icon = state.appIcons[cand.packageName]
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = cand.label,
                                        fontSize = 14.sp,
                                        fontWeight = FontWeight.Medium,
                                        color = c.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                    Text(
                                        text = cand.packageName,
                                        fontSize = 11.sp,
                                        fontFamily = FontFamily.Monospace,
                                        color = c.textMuted,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis
                                    )
                                }
                                Spacer(modifier = Modifier.width(8.dp))
                                OutlinedButton(
                                    enabled = connected && !state.isBusy,
                                    onClick = {
                                        onUpsertGame(
                                            GameProfileEntry(
                                                pkg = cand.packageName,
                                                display_name = cand.label,
                                                enabled = true,
                                                target_fps = 120,
                                                profile = globalProfile,
                                                monitoring_only = true
                                            )
                                        )
                                        showAddGameSheet = false
                                    },
                                    modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                ) {
                                    Text("Add", fontSize = 12.sp)
                                }
                            }
                            if (idx < unconfiguredInstalled.lastIndex) {
                                HorizontalDivider(
                                    color = c.hairline.copy(alpha = 0.5f),
                                    modifier = Modifier.padding(horizontal = GarnetSpacing.lg)
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    // Per-Game Details Bottom Sheet with dirty-draft dismissal protection
    if (activeDraft != null) {
        val draft = activeDraft.draft
        val sheetState = rememberModalBottomSheetState(
            skipPartiallyExpanded = true,
            confirmValueChange = { target ->
                if (target == SheetValue.Hidden && activeDraft.isDirty) {
                    showDiscardDialog = true
                    false
                } else {
                    true
                }
            }
        )
        BackHandler {
            requestCloseGameSheet()
        }
        ModalBottomSheet(
            onDismissRequest = { requestCloseGameSheet() },
            sheetState = sheetState,
            containerColor = c.surfaceBand
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = GarnetSpacing.lg)
                    .padding(bottom = 28.dp)
                    .testTag("game_details_sheet"),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    AppIconBadge(
                        label = draft.display_name,
                        icon = state.appIcons[draft.pkg]
                    )
                    Spacer(modifier = Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(draft.display_name, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, color = c.textPrimary)
                        Text(draft.pkg, fontSize = 11.sp, fontFamily = FontFamily.Monospace, color = c.textMuted)
                    }
                    if (activeDraft.isDirty) {
                        StatusBadge("Modified", c.statusWarnText, c.statusWarnBg)
                    }
                }

                HorizontalDivider(color = c.hairline)

                // Common controls first
                Row(
                    modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = GarnetSpacing.minTouch),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("Enabled", fontSize = 14.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                        Text("Include this game in Garnet FAS detection", fontSize = 12.sp, color = c.textSecondary)
                    }
                    Switch(
                        checked = draft.enabled,
                        enabled = connected && !state.isBusy,
                        onCheckedChange = { onUpdateGameDraft(draft.copy(enabled = it)) }
                    )
                }

                Text("Game mode", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                val modeSelection = when {
                    !draft.enabled -> "off"
                    draft.monitoring_only -> "monitor"
                    else -> "boost"
                }
                SegmentedStrip(
                    options = listOf(
                        "boost" to "Boost",
                        "monitor" to "Monitor Only",
                        "off" to "Off"
                    ),
                    selected = modeSelection,
                    enabled = connected && !state.isBusy,
                    onSelect = { sel ->
                        when (sel) {
                            "boost" -> onUpdateGameDraft(draft.copy(enabled = true, monitoring_only = false))
                            "monitor" -> onUpdateGameDraft(draft.copy(enabled = true, monitoring_only = true))
                            else -> onUpdateGameDraft(draft.copy(enabled = false))
                        }
                    }
                )

                Text("Target FPS", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                SegmentedStrip(
                    options = listOf(30 to "30", 45 to "45", 60 to "60", 90 to "90", 120 to "120"),
                    selected = draft.target_fps,
                    enabled = connected && !state.isBusy,
                    onSelect = { onUpdateGameDraft(draft.copy(target_fps = it)) }
                )

                // Match Global is intentionally hidden (unsupported in current Rust GameProfileEntry; deferred to v3.3.0).
                Text("Profile", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                SegmentedStrip(
                    options = listOf(
                        FasProfile.BALANCED to "Balanced",
                        FasProfile.GAMING to "Gaming",
                        FasProfile.COMPETITIVE to "Competitive",
                        FasProfile.CUSTOM to "Custom"
                    ),
                    selected = draft.profile,
                    enabled = connected && !state.isBusy,
                    onSelect = { onUpdateGameDraft(draft.copy(profile = it)) }
                )

                HorizontalDivider(color = c.hairline)

                // Collapsible Display & Graphics (Advanced)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        .clickable { displayAdvancedExpanded = !displayAdvancedExpanded }
                        .testTag("display_graphics_toggle"),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "Display & Graphics (Advanced)",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = c.textPrimary
                    )
                    Text(
                        text = if (displayAdvancedExpanded) "Hide" else "Show",
                        fontSize = 12.sp,
                        color = c.accentText
                    )
                }

                AnimatedVisibility(
                    visible = displayAdvancedExpanded,
                    enter = expandVertically(tween(GarnetPrimitives.MotionFastMs)),
                    exit = shrinkVertically(tween(GarnetPrimitives.MotionFastMs))
                ) {
                    Column(
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.testTag("display_graphics_content")
                    ) {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text("Graphics driver (ANGLE)", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                                StatusBadge(
                                    text = if (angleOk) "Live" else "Unsupported",
                                    fg = if (angleOk) c.statusStableText else c.textMuted,
                                    bg = if (angleOk) c.statusStableBg else c.surfaceControl
                                )
                            }
                            Text(
                                text = "Applies on next game launch",
                                fontSize = 11.sp,
                                color = c.statusWarnText,
                                modifier = Modifier.testTag("next_launch_notice_angle")
                            )
                            SegmentedStrip(
                                options = listOf(
                                    GlDriverMode.DEFAULT to "Default",
                                    GlDriverMode.ANGLE to "ANGLE",
                                    GlDriverMode.NATIVE to "Native"
                                ),
                                selected = draft.gl_driver,
                                enabled = macroUnlocked && angleOk,
                                onSelect = { onUpdateGameDraft(draft.copy(gl_driver = it)) }
                            )
                            if (!angleOk) {
                                Text(
                                    text = macroCaps?.angle_reason?.ifBlank { null }
                                        ?: "Unavailable: no verified ANGLE package or system ANGLE libraries found.",
                                    fontSize = 11.sp,
                                    color = c.textMuted
                                )
                            }
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = GarnetSpacing.minTouch),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f).padding(end = 10.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    Text("Light Boost", fontSize = 13.sp, color = c.textPrimary)
                                    StatusBadge("Partial", c.statusWarnText, c.statusWarnBg)
                                }
                                Text(
                                    "Lowers scheduling boost floors only. Max CPU frequency capping is unsupported.",
                                    fontSize = 11.sp,
                                    color = c.textMuted
                                )
                            }
                            Switch(
                                checked = draft.lite_mode,
                                enabled = connected && !state.isBusy,
                                onCheckedChange = { onUpdateGameDraft(draft.copy(lite_mode = it)) }
                            )
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth().defaultMinSize(minHeight = GarnetSpacing.minTouch),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f).padding(end = 10.dp)) {
                                Text("Do Not Disturb", fontSize = 13.sp, color = c.textPrimary)
                                Text(
                                    "Sets zen_mode=1 only when currently off; restores on focus loss.",
                                    fontSize = 11.sp,
                                    color = c.textMuted
                                )
                            }
                            Switch(
                                checked = draft.dnd_during_game,
                                enabled = macroUnlocked,
                                onCheckedChange = { onUpdateGameDraft(draft.copy(dnd_during_game = it)) }
                            )
                        }

                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text("Screen refresh override", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                            SegmentedStrip(
                                options = listOf<Pair<Int?, String>>(null to "Auto", 60 to "60", 90 to "90", 120 to "120"),
                                selected = draft.display_refresh_override_hz,
                                enabled = macroUnlocked,
                                onSelect = { onUpdateGameDraft(draft.copy(display_refresh_override_hz = it)) }
                            )
                        }

                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text("Render resolution (GameManager)", fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                                StatusBadge(
                                    text = if (gmOk) "Live" else "Unsupported",
                                    fg = if (gmOk) c.statusStableText else c.textMuted,
                                    bg = if (gmOk) c.statusStableBg else c.surfaceControl
                                )
                            }
                            Text(
                                text = "Applies on next game launch",
                                fontSize = 11.sp,
                                color = c.statusWarnText,
                                modifier = Modifier.testTag("next_launch_notice_downscale")
                            )
                            SegmentedStrip(
                                options = listOf<Pair<Float?, String>>(
                                    null to "100%",
                                    0.90f to "90%",
                                    0.80f to "80%",
                                    0.70f to "70%",
                                    0.60f to "60%"
                                ),
                                selected = draft.gamemanager_downscale,
                                enabled = macroUnlocked && gmOk,
                                onSelect = { onUpdateGameDraft(draft.copy(gamemanager_downscale = it)) }
                            )
                            if (!gmOk) {
                                Text(
                                    text = macroCaps?.gamemanager_reason?.ifBlank { null }
                                        ?: "Unavailable: ROM cmd game lacks verified downscale support.",
                                    fontSize = 11.sp,
                                    color = c.textMuted
                                )
                            }
                        }
                    }
                }

                Spacer(modifier = Modifier.height(6.dp))

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    OutlinedButton(
                        onClick = { requestCloseGameSheet() },
                        modifier = Modifier
                            .weight(0.9f)
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                    ) {
                        Text("Close")
                    }
                    Button(
                        onClick = {
                            onUpsertGame(draft)
                            displayAdvancedExpanded = false
                        },
                        enabled = connected && !state.isBusy && activeDraft.isDirty,
                        colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                        modifier = Modifier
                            .weight(1.3f)
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            .testTag("game_sheet_save")
                    ) {
                        Text("Save changes")
                    }
                }
            }
        }
    }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("games_screen")
    ) {
        item {
            SectionHeader(
                title = "Games (${state.games.size})",
                trailing = {
                    OutlinedButton(
                        onClick = { showAddGameSheet = true },
                        modifier = Modifier
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            .testTag("add_game_button")
                    ) {
                        Text("+ Add Game", fontSize = 12.sp)
                    }
                }
            )
        }

        if (state.games.isEmpty()) {
            item {
                Text(
                    text = if (connected) "No games configured yet. Tap + Add Game to start." else "Daemon offline. Connect to edit game profiles.",
                    fontSize = 13.sp,
                    color = c.textSecondary,
                    modifier = Modifier
                        .padding(GarnetSpacing.lg)
                        .testTag("games_empty_state")
                )
            }
        }

        itemsIndexed(
            items = state.games,
            key = { _, g -> g.pkg }
        ) { idx, game ->
            LaunchedEffect(game.pkg) {
                onLoadGameIcon(game.pkg)
            }
            val overridesGlobal = game.profile != globalProfile
            val modeLabel = when {
                !game.enabled -> "Off"
                game.monitoring_only -> "Monitor"
                else -> "${game.target_fps} FPS"
            }
            val modeFg = when {
                !game.enabled -> c.textMuted
                game.monitoring_only -> c.statusWarnText
                else -> c.statusStableText
            }
            val modeBg = when {
                !game.enabled -> c.surfaceControl
                game.monitoring_only -> c.statusWarnBg
                else -> c.statusStableBg
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(if (idx % 2 == 0) c.surfaceBand else c.canvas)
                    .clickable {
                        displayAdvancedExpanded = false
                        onOpenGameDraft(game)
                    }
                    .defaultMinSize(minHeight = 64.dp)
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                    .testTag("game_row_${game.pkg}"),
                verticalAlignment = Alignment.CenterVertically
            ) {
                AppIconBadge(
                    label = game.display_name,
                    icon = state.appIcons[game.pkg]
                )
                Spacer(modifier = Modifier.width(12.dp))
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = game.display_name,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.Medium,
                        color = c.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = game.pkg,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                        color = c.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                    val profText = game.profile.name.lowercase(Locale.US).replaceFirstChar { it.uppercase() }
                    Text(
                        text = if (overridesGlobal) "Overrides global · $profText" else "Profile: $profText",
                        fontSize = 11.sp,
                        color = if (overridesGlobal) c.statusWarnText else c.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                Spacer(modifier = Modifier.width(8.dp))
                StatusBadge(modeLabel, modeFg, modeBg)
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}
