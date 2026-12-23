package com.garnet.fas.manager

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.FrameMetrics
import com.garnet.fas.manager.data.FrameSourceKind
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.GeneralConfig
import com.garnet.fas.manager.data.JournalSummary
import com.garnet.fas.manager.data.MacroCapabilities
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.data.ThermalTelemetry
import com.garnet.fas.manager.ui.theme.GarnetFasTheme
import com.garnet.fas.manager.viewmodel.EditDraftState
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.GameDraftState
import com.garnet.fas.manager.viewmodel.LiveTelemetryState
import com.garnet.fas.manager.viewmodel.PersistedConfigState
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w411dp-h915dp-xxhdpi")
class GarnetManagerUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun testState(
        connected: Boolean = true,
        paused: Boolean = false,
        thermalStage: ThermalStage = ThermalStage.NOMINAL,
        errorSafeMode: Boolean = false,
        gameDraft: GameDraftState? = null
    ): FasUiState {
        val snap = DaemonSnapshot(
            engine_version = "4.0.0",
            protocol_version = 1,
            device_codename = "garnet",
            operating_mode = OperatingMode.ADAPTIVE,
            profile = FasProfile.GAMING,
            activation_tier = ActivationTier.AUTONOMOUS,
            system_profile_mode = SystemProfileMode.AUTO,
            active_system_profile = SystemProfileMode.GAMING,
            disable_all_tweaks = paused,
            frame = FrameMetrics(
                source = FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION,
                confidence = MetricConfidence.MEASURED,
                avg_fps = 117.2,
                current_fps = 116.4,
                low_1pct_fps = 98.4,
                p95_frame_time_ms = 10.6,
                p99_frame_time_ms = 14.8,
                target_fps = 120,
                recent_frame_times_ms = listOf(8.3, 8.5, 9.0, 8.4)
            ),
            thermal = ThermalTelemetry(
                cpu_max_c = 62.0,
                gpu_max_c = 54.0,
                skin_c = 38.5,
                battery_c = 36.2,
                battery_current_ua = 900_000L,
                battery_voltage_uv = 3_900_000L,
                battery_watts = 3.5f,
                sensor_confidence = MetricConfidence.MEASURED,
                thermal_stage = thermalStage
            ),
            journal_summary = JournalSummary(
                total_entries = 7,
                owned_count = 3,
                external_override_count = 2,
                error_safe_mode = errorSafeMode
            ),
            macro_caps = MacroCapabilities(
                angle_driver_available = true,
                gamemanager_downscale_available = true,
                hwui_override_supported = true,
                walt_available = true
            )
        )
        return FasUiState(
            liveTelemetry = LiveTelemetryState(
                connection = if (connected) ConnectionState.Connected(1) else ConnectionState.Error("Offline"),
                snapshot = if (connected) snap else null,
                lastReceivedMs = System.currentTimeMillis(),
                displayedThermalStage = thermalStage
            ),
            persistedConfig = PersistedConfigState(
                config = FasConfig(
                    general = GeneralConfig(
                        operating_mode = OperatingMode.ADAPTIVE,
                        activation_tier = ActivationTier.AUTONOMOUS,
                        system_profile_mode = SystemProfileMode.AUTO,
                        profile = FasProfile.GAMING,
                        disable_all_tweaks = paused
                    )
                ),
                games = listOf(
                    GameProfileEntry(
                        pkg = "com.mobile.legends",
                        display_name = "Mobile Legends",
                        enabled = true,
                        target_fps = 120,
                        profile = FasProfile.GAMING
                    )
                )
            ),
            editDraft = EditDraftState(gameDraft = gameDraft),
            scorecards = listOf(
                SessionScorecard(pkg = "com.mobile.legends", duration_s = 30, avg_fps = 100.0),
                SessionScorecard(pkg = "com.mobile.legends", duration_s = 60, avg_fps = 115.0)
            )
        )
    }

    @Test
    fun headerShowsSeparateVersionsAndIndependentPausedBadge() {
        composeRule.setContent {
            GarnetFasTheme(darkTheme = true) {
                GarnetManagerShell(state = testState(connected = true, paused = true), darkTheme = true)
            }
        }
        composeRule.onNodeWithText("Manager 4.1.0 · Engine 4.0.0 · garnet").assertIsDisplayed()
        composeRule.onNodeWithTag("header_conn_badge").assertIsDisplayed()
        composeRule.onNodeWithTag("header_paused_badge").assertIsDisplayed()
    }

    @Test
    fun monitorShowsTruthfulLabelsAndHidesRoutineJournalCounts() {
        composeRule.setContent {
            GarnetFasTheme(darkTheme = false) {
                GarnetManagerShell(state = testState(), darkTheme = false, initialTab = 0)
            }
        }
        composeRule.onNodeWithText("Average FPS").assertIsDisplayed()
        composeRule.onNodeWithTag("monitor_screen")
            .performScrollToNode(hasTestTag("battery_power_metric"))
        composeRule.onNodeWithTag("battery_power_metric").assertIsDisplayed()
        composeRule.onNodeWithText("Journal 7 · ExternalOverride 2").assertDoesNotExist()

        composeRule.onNodeWithTag("monitor_screen")
            .performScrollToNode(hasTestTag("show_short_chip"))
        composeRule.onNodeWithTag("show_short_chip").performClick()
        composeRule.onNodeWithText("30s").assertIsDisplayed()
        composeRule.onAllNodesWithText("0.0 W batt", substring = true).onFirst().assertIsDisplayed()
    }

    @Test
    fun criticalBannerRoutesToSystemDiagnostics() {
        composeRule.setContent {
            GarnetFasTheme(darkTheme = true) {
                GarnetManagerShell(
                    state = testState(thermalStage = ThermalStage.HARD_THERMAL_LIMITED, errorSafeMode = true),
                    darkTheme = true,
                    initialTab = 0
                )
            }
        }
        composeRule.onNodeWithTag("critical_safety_banner").assertIsDisplayed()
        composeRule.onNodeWithTag("banner_open_system").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("banner_open_recovery").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("banner_open_diagnostics").performScrollTo().performClick()

        composeRule.waitForIdle()
        composeRule.onNodeWithTag("technical_diagnostics_content").assertIsDisplayed()
        composeRule.onNodeWithText("Journal 7 · ExternalOverride 2").assertIsDisplayed()
    }

    @Test
    fun tuneShowsTwoAxisChoicesAndRemovesUnreleasedToggles() {
        composeRule.setContent {
            GarnetFasTheme(darkTheme = true) {
                GarnetManagerShell(state = testState(), darkTheme = true, initialTab = 1)
            }
        }
        composeRule.onNodeWithText("Boost mode").assertIsDisplayed()
        composeRule.onNodeWithText("Performance profile").assertIsDisplayed()
        composeRule.onNodeWithTag("profile_choice_adaptive").assertIsDisplayed()
        composeRule.onNodeWithTag("profile_choice_battery_saver").assertIsDisplayed()
        composeRule.onNodeWithTag("profile_choice_balanced").assertIsDisplayed()
        composeRule.onNodeWithTag("profile_choice_gaming").assertIsDisplayed()
        composeRule.onNodeWithTag("profile_choice_competitive").assertIsDisplayed()
        composeRule.onNodeWithTag("tune_screen")
            .performScrollToNode(hasTestTag("pause_all_tweaks_switch"))
        composeRule.onNodeWithText("Pause all tweaks").assertIsDisplayed()
        composeRule.onNodeWithText("Screen Color Boost").assertDoesNotExist()
        composeRule.onNodeWithText("Bypass Charging Guard").assertDoesNotExist()

        composeRule.onNodeWithTag("tune_screen")
            .performScrollToNode(hasTestTag("tune_advanced_toggle"))
        composeRule.onNodeWithTag("tune_advanced_toggle").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("tune_screen")
            .performScrollToNode(hasTestTag("tune_advanced_content"))
        composeRule.onNodeWithTag("tune_advanced_content").assertIsDisplayed()
    }

    @Test
    fun gamesShowsTopRightAddGameSheetAndHidesMatchGlobal() {
        val original = GameProfileEntry(pkg = "com.mobile.legends", display_name = "Mobile Legends", target_fps = 120)
        var cleared = false
        composeRule.setContent {
            GarnetFasTheme(darkTheme = true) {
                GarnetManagerShell(
                    state = testState(gameDraft = GameDraftState(original = original, draft = original.copy(target_fps = 90))),
                    darkTheme = true,
                    initialTab = 2,
                    onClearGameDraft = { cleared = true }
                )
            }
        }
        composeRule.onNodeWithTag("add_game_button").assertIsDisplayed()
        composeRule.onNodeWithTag("game_details_sheet").assertIsDisplayed()
        composeRule.onNodeWithText("Match Global").assertDoesNotExist()

        composeRule.onNodeWithTag("display_graphics_toggle").performScrollTo().performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("next_launch_notice_angle").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("next_launch_notice_downscale").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("Restart the game to apply resolution scale changes (including resetting to 100% native).").assertIsDisplayed()

        composeRule.onNodeWithText("Close").performScrollTo().performClick()
        composeRule.onNodeWithText("Discard changes?").assertIsDisplayed()
        composeRule.onNodeWithTag("discard_dialog_discard").performClick()
        assertTrue(cleared)
    }

    @Test
    fun systemShowsReadOnlyLockedCapabilities() {
        composeRule.setContent {
            GarnetFasTheme(darkTheme = false) {
                GarnetManagerShell(state = testState(), darkTheme = false, initialTab = 4)
            }
        }
        composeRule.onNodeWithText("Hardware Capabilities").assertIsDisplayed()
        composeRule.onNodeWithTag("system_screen")
            .performScrollToNode(hasTestTag("cap_screen_color_boost"))
        composeRule.onNodeWithTag("cap_screen_color_boost").assertIsDisplayed()
        composeRule.onNodeWithTag("cap_bypass_charging_guard").assertIsDisplayed()
        composeRule.onNodeWithTag("system_screen")
            .performScrollToNode(hasTestTag("technical_diagnostics_toggle"))
        composeRule.onNodeWithTag("technical_diagnostics_toggle").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("system_screen")
            .performScrollToNode(hasTestTag("technical_diagnostics_content"))
        composeRule.onNodeWithTag("technical_diagnostics_content").assertIsDisplayed()
    }

    @Test
    fun historyTabShowsLegacySessionAndRecordingMode() {
        val legacy = com.garnet.fas.manager.data.SessionSummary(
            session_id = "session_legacy_1",
            pkg = "com.mobile.legends",
            display_name = "Mobile Legends",
            started_ms = 1_700_000_000_000L,
            ended_ms = 1_700_000_060_000L,
            samples = 60,
            avg_fps = 119.0,
            low_1pct_fps = 92.0,
            p95_frame_time_ms = 9.1,
            p99_frame_time_ms = 11.4,
            max_cpu_c = 68.0,
            max_gpu_c = 60.0,
            mode = "monitoring_only",
            profile = "competitive",
            csv_path = "/tmp/legacy.csv",
            status = "legacy",
            qualification_source = "legacy_unverified"
        )
        composeRule.setContent {
            GarnetFasTheme(darkTheme = false) {
                GarnetManagerShell(
                    state = testState().copy(
                        historySessions = listOf(legacy),
                        totalHistorySessions = 1
                    ),
                    darkTheme = false,
                    initialTab = 3
                )
            }
        }
        composeRule.onNodeWithTag("history_screen").assertIsDisplayed()
        composeRule.onNodeWithTag("btn_start_recording").assertIsDisplayed()
        composeRule.onNodeWithText("Legacy — foreground-triggered; gameplay not verified").assertIsDisplayed()
    }
}
