# Garnet FAS Manager — Design System Specification

## 1. Visual Philosophy
A precision Android system telemetry instrument engineered for POCO X6 5G (`garnet`). Rejects card-heavy "gaming booster" tropes (no neon glow, no decorative gradients, no emoji icons, no repeated container cards). Uses flat hairline-divided architectural bands, restrained garnet accents, tabular numerals (`tnum`), and distinct purpose-driven screen layouts.

## 2. Color Tokens (Dark-First & Light Mode)

| Token | Dark (`#0B0D11` Canvas) | Light (`#F6F7FA` Canvas) | Semantic Role |
|---|---|---|---|
| `Canvas` | `#0B0D11` | `#F6F7FA` | Primary screen backdrop |
| `SurfaceBand` | `#13161D` | `#FFFFFF` | Subtle structural band / bottom bar |
| `SurfaceControl` | `#1A1E28` | `#EAECEF` | Segmented tracks, inputs, log wells |
| `Hairline` | `#242936` | `#DDE2EA` | `1.dp` horizontal/vertical dividers |
| `AccentPrimary` | `#E03E4E` | `#B82334` | Garnet crimson active indicator & primary CTA |
| `AccentMuted` | `#32161B` | `#FBE8EA` | Selected segmented/nav fill |
| `StatusStable` | `#2FB57D` | `#1B7D54` | Target FPS met / verified / IPC live |
| `StatusStableBg` | `#122B21` | `#E3F5ED` | Muted emerald badge fill |
| `StatusWarn` | `#E59A2E` | `#9E5B08` | Thermal limit / observer warning |
| `StatusWarnBg` | `#2E2212` | `#FDF2E2` | Muted amber badge fill |
| `TextPrimary` | `#ECEFF4` | `#131720` | Primary values & headings (contrast >= 12:1) |
| `TextSecondary` | `#9BA5B5` | `#4E586B` | Labels & metadata (contrast >= 5.2:1) |
| `TextMuted` | `#697386` | `#6E788A` | Units & secondary timestamps |

## 3. Typography Scale
- `DisplayHero`: `34.sp`, SemiBold, `-0.8.sp` tracking, `tnum` — Hero Observed FPS
- `MetricPrimary`: `19.sp`, SemiBold, `tnum` — Secondary telemetry figures (1% low, P99, MHz, °C)
- `SectionHeader`: `13.sp`, SemiBold, `TextSecondary` — Sentence-case section dividers
- `RowTitle`: `14.sp`, Medium, `TextPrimary` — List row labels & settings titles
- `BodyMeta`: `12.sp`, Normal, `TextSecondary` — Descriptions, subtitles, table cells
- `MonoConsole`: `11.sp`, `FontFamily.Monospace`, `16.sp` line height — Engine logs & package IDs

## 4. Spacing, Radii & Touch Targets
- **Spacing scale:** `4.dp` (micro), `8.dp` (tight), `12.dp` (compact), `16.dp` (screen horizontal margin), `20.dp` (section rhythm).
- **Corner radii:** `0.dp` (hairline-divided rows), `6.dp` (status pills & chart bars), `10.dp` (segmented tracks & console wells), `12.dp` (primary hero/action buttons).
- **Minimum touch target:** `48.dp` height on all buttons, segmented tabs, switches, and clickable rows.
- **Elevation:** `0.dp` flat with `1.dp` `Hairline` borders/dividers.

## 5. Motion & Accessibility
- Subtle `150ms` state transitions (`animateColorAsState`, `AnimatedContent` crossfade only where state changes meaningfully).
- All controls include `contentDescription` / semantic state, >= 4.5:1 text contrast, confirmation dialog for destructive **Safe Disable**, and clear disabled-state reasoning when daemon is offline.
