# OsuLens

> **Warning:** As opposed to ManiaScope, I am only using and testing this on Windows and osu!stable. If you happen to use it on Lazer and/or Linux and happen to find anything wrong, tell me or open an issue.

A native Rust **osu!standard & osu!mania** difficulty viewer and practice playlist client that combines [Dan-Overlay](https://github.com/acarranzao1a-png/Dan-Overlay)'s 4K dan estimation suite, [ManiaScope](https://github.com/robby250/maniascope)'s osu!mania recommender, and a dedicated `rosu-pp` v4 osu!standard analyzer & practice playlist.

Supports both **osu!stable** and **osu!lazer**.

---

## Features

### Mode Switching & Data Isolation

- **Shared `Auto` / `std` / `mania` toggle** in both the main window and the Playlist window. In `Auto` mode, both windows switch automatically to match the selected map.
- **Complete data isolation:** osu!standard uses its own crate (`ms-std`) and its own SQLite database (`<cache>/std.db` with `std_maps`, `std_scores`, and `std_top_plays`), so standard maps and scores never pollute mania's recommender DB or `feedback.json`.

### osu!standard Support (`ms-std`)

- **Real-time map analysis** via `rosu-pp` v4 (`lazer(true)` rules): effective mod/rate-adjusted `AR / CS / OD / HP / BPM`, star rating, Aim / Speed / Flashlight attributes, slider factor, speed notes, max combo, and object counts.
- **Skillset classification & summary tags:** `Aim / Jump`, `Stream`, `Speed`, `Burst / FC`, `Tech / Slider`, `Flow Aim`, `Precision`, and `Reading` — clickable chips jump straight to the standard playlist filtered to that skill.
- **FC PP milestones & mod comparison:** `95%–100%` FC PP with aim/speed/acc breakdown on hover, plus an `SS by mod:` comparison strip (`NM / HD / HR / DT`).
- **Dual Aim & Speed strain timeline:** hardest 10-second crux window highlight, peak marker, hover crosshair tooltip, live playback playhead with remaining time, and right-click curve layer toggles (`Aim`, `Speed`, `Combined`).
- **Quick rate preview pills:** `HT`, `NM`, `1.25x`, `DT`, and `Live` with a clickable amber `PREVIEW` pill on the title card.
- **Last Play card:** off-thread `compute_play_pp` calculation (with `"Calculating PP…"` / `"PP unavailable"` states), rank, mods, accuracy, combo/max combo, UR, judgements, and a `±60 ms` hit-error distribution bar with `±1 SD` spread band and mean offset tick.
- **Isolated standard Playlist & Stats (`std.db`):**
  - Cancellable **Scan Library** background scanner supporting both **osu!lazer** (`client.realm`) and **osu!stable** (`Songs`) with a live progress bar.
  - **Online top 100 plays sync** (`Sync Top`) via `osu.ppy.sh` (no API key needed) — powers the default **`PP`** tab (with `NM / HD / HR / DT` scouting pills), skipping maps already beaten online and ranking toward your `#20` sweet spot and `#100` floor.
  - **`Library`** tab, **`Skillsets`** dropdown, wrapped skill chips, dynamic `min–max★` drag inputs capped at your highest recorded star rating, `All / Unplayed / Played` filter, 12h snooze, and **`Random`** skill-diverse shuffle toggle (right-click to reshuffle).
  - Smooth capped display (top 25 matching cards) with a pinned current-pick card, beatmap background art, PB badges, whole-card click, `Ctrl+click` / middle-click copy-only, full right-click context menu, and `playlist_next` / `playlist_skip` keybindings.
  - Dedicated **osu!standard Stats** view (`Stats` button) showing online `#1/#20/#100`, local session/all-time averages, indexed library skill distribution bars, and your synced Top Plays.
  - Persisted display, curve-layer, and playlist filter preferences in `ui.json` (`display.std`).

### osu!mania — All 4K Dan Estimates Calculated & Displayed Together

For every selected 4K beatmap, OsuLens runs the pure-Rust `ms-dan` crate on a background thread and displays **every** estimate simultaneously in the **4K Dan Estimates** card:

| Estimator            | Source / Ruler                 | Details                                                                                                                                                          |
| -------------------- | ------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Reform (ISOR)**    | `vsrg_ridge_model.json`        | Triangulation (`dp_sr`, `dp_choke`, `dp_msd`) + `lin_base` blend + top-scale cosine gate + dual-band RBF Ridge + transition entropy + P2 head + Gaussian anchors |
| **Reform (SR v3)**   | `sr_means.json`                | Legacy Sunny SR ruler with speedjack rescue, jack peak bonus, stamina high-BPM rescue, and marathon penalty                                                      |
| **Reform (MSD)**     | `role_scales.json` + `msd.exe` | MinaCalc Roles v2 (`jack`, `speed`, `tech`, `stamina`), structural bias, microshift, composite dan, and bottleneck role                                          |
| **Celestial (ISOR)** | `celestial_ruler.json`         | 35-slot Dan Celestial derived from ISOR DP                                                                                                                       |
| **Celestial (SR)**   | `celestial_profiles.json`      | 35-slot Dan Celestial derived from Sunny SR / MSD profiles                                                                                                       |
| **Signicial**        | `signicial_profiles.json`      | 18-stage Dan Signicial (`Stage I–X` with subtitles + `Alpha–Theta`)                                                                                              |
| **Shoegazer**        | `shoegazer_profiles.json`      | 12-stage Dan Shoegazer (`1st–10th`, `Luminal`, `Tachyon`)                                                                                                        |
| **LN Course**        | `ln_course_profiles.json`      | 16-stage LN Course OLS regression (`1st–10th`, `Yoake–Yokaze`) + LN subfamily detection                                                                          |

### Dan Badges & Sublevel Marks

- Displays **all 35 bundled PNG badges** from Dan-Overlay (Reform `Alpha–Kappa`, all 7 Celestial tiers, all 18 Signicial stages).
- Adds `mania-tracker.com`-style superscript sublevel marks (`--`, `-`, _(none for Mid)_, `+`, `++`) beside the badge alongside the full sublevel text (`Low`, `Mid-Low`, `Mid`, `Mid-High`, `High`).
- Supports **per-estimator visibility toggles**, a **compact badge-strip mode** (for OBS / minimal overlays), a **Reform estimator spread indicator** (`Δ`), a **next-tier progress bar**, **accuracy milestone previews** (`96% / 98% / 99%`), and local **rating feedback** (`Under` / `Fair` / `Over`).
- Includes a **7K Dan Estimate** card calibrated via `calib/dan4k/sr_means_7k.json` (`0th–10th`, `Gamma`, `Azimuth`, `Zenith`, `Stellium`).
- Includes **custom progressive vector placeholder emblems** for `1st–10th` Reform, Shoegazer (`1st–10th`, `Luminal`, `Tachyon`), and LN Course (`1st–10th`, `夜明け Yoake`–`夜風 Yokaze`).

### Title Card & Backgrounds

- Shows the **official `osu!` star rating** (via `rosu-pp`, `lazer(true)`, rate-aware) right after `4K` and before ManiaScope's dan calculation.
- Includes a **quick rate preview selector** (`Live` or `0.75x–1.50x`), **hardest 10s crux window** highlighting on the difficulty timeline, and **post-play MA ratio (`300g/300`) & judgement breakdown** on the result line.
- Displays the **Reform (ISOR)** and **LN Course** badges directly in the title card alongside ManiaScope's own readout, and syncs both **osu!standard** (`"mode": "osu"`, aim/speed curves, PP milestones, `std_result`) and **osu!mania** (`"mode": "mania"`, official SR + 4K dan pills) to the **tosu/OBS browser overlay** (`assets/overlay/OsuLens/index.html`).
- Persists 4K `ms-dan` analyses to `<cache>/dan4k_cache.json` and supports **Dan Filter** tier filtering and inline Reform labels on cached 4K cards in the **Playlist** window (with scrollable `Dan Skillsets` / `Dan Filter` menus and scrollable **Settings** tabs).
- Resolves beatmap background images for both **osu!lazer** (`client.realm`) and **osu!stable** (`osu!.db` → `Songs/<folder>/<file>`, even when reading ManiaScope's content-addressed blob store), rendered on the window backdrop, the main window's title card, and **every card in the Playlist window** with rounded horizontal gradient scrims.

### Dan Skillsets Playlist Integration

- Click any recognized skillset chip in the **4K Dan Estimates** card, or open the **Dan Skillsets** dropdown in the Playlist tab strip, to create/open a focused 4K playlist for that specific skillset:
  - **Core Family:** `Stream`, `Speed`, `Stamina`, `Jack / Jackspeed`, `Tech`, `Hybrid / All-Round`
  - **MSD Skillset:** `Jumpstream`, `Handstream`, `Chordjack`
  - **Tech Subtype:** `Chaos Tech`, `Control Tech`
  - **Pattern:** `Vibro`, `Trills`
  - **LN Subfamily:** `LN All-Round`, `LN Inverse`, `LN Jack / Tech`, `LN Speed / Release`
- Selecting a Dan skillset preset resets inherited mix settings (`skills_focus = off`, `skill_other = 0`, `skills_mix = off`, `skill_by_count = false`, `skill_on_top = false`) so the playlist focuses purely on the chosen skillset.

---

## Project Layout

```text
OsuLens/
├── calib/
│   ├── dan4k/          # 4K dan calibration JSONs ported from Dan-Overlay
│   └── ...            # ManiaScope calibration files
├── crates/
│   ├── ms-app/        # Desktop UI (eframe / egui 0.37), stdview, std_playlist, dan_icons & CardBgs
│   ├── ms-calc/       # ManiaScope difficulty engine + rosu-pp osu_stars() helper
│   ├── ms-convert/    # Keymode converter (Torosu port)
│   ├── ms-dan/        # Ported Dan-Overlay 4K Sunny SR, features, strain, classifier & all estimators
│   ├── ms-data/       # SQLite store, osu!stable osu!.db & osu!lazer realm readers
│   ├── ms-model/      # Prediction model & skill tree
│   ├── ms-net/        # Neural rating helpers
│   ├── ms-osumem/     # Live game memory reader (tosu port, LGPL-3.0)
│   ├── ms-rec/        # Mania recommender & playlist builder
│   └── ms-std/        # osu!standard rosu-pp v4 analyzer, PP milestones, strain curves & skill classifier
└── tools/
    └── bin/
        └── msd.exe    # Optional MinaCalc MSD binary (Windows)
```

---

## Building from Source

### Prerequisites

- **Rust** (stable, edition 2021)
- **Windows:** Visual Studio Build Tools with the **Desktop development with C++** workload (`link.exe`).
  - `build.rs` uses `x86_64-w64-mingw32-windres` if present to embed the Windows `.ico` resource, and skips it gracefully with a warning on native MSVC.
- **Linux:** standard C linker and X11/Wayland development headers required by `eframe`/`winit`.

### Run (Dev)

```powershell
cargo run -p ms-app --manifest-path Cargo.toml
```

### Build (Release)

```powershell
cargo build --release -p ms-app --manifest-path Cargo.toml
```

The compiled binary is written to `target/release/osulens.exe` (Windows) or `target/release/osulens` (Linux).

### MinaCalc (`msd.exe` / `msd`)

`tools/bin/msd.exe` (or `msd` / `msd-linux-x86_64` on Linux, or `OSULENS_MSD` env override; `.exe` can run via `wine` on non-Windows) is used for **Reform (MSD)** role breakdowns and the ISOR Ridge corrector. If unavailable, all SR-based estimators still run cleanly in SR-only mode.

---

## Known Notes & Limitations

- `calib/dan4k/rice_model.json` (`e4_v1` 2.4 MB Smooth C1 Band-Adaptive MoE bundle — 2-seed GBDT + Matérn-3/2 SVR + L1-RKHS + ISOR-Phys96 v2a, 450+ engineered features) is included in the repository for a dedicated future port; `ms-dan`'s ISOR path currently runs the full triangulation + `lin_base` + top-scale gate + dual-band RBF Ridge + transition entropy + P2 head + Gaussian anchors stack.
- `OsuLens` calculates Dan-Overlay estimates for **4K** charts and a Sunny SR tier estimate (`sr_means_7k.json`) for **7K** charts. Other keymodes use ManiaScope's built-in rating and dan displays.
- On osu!stable, newly added maps enter playlists after osu! closes and rewrites `osu!.db`; selecting them live works immediately.

---

## Credits & License

OsuLens builds on two open-source projects — please see [LICENSE](LICENSE) and [NOTICE](NOTICE) for full details:

- **[ManiaScope](https://github.com/robby250/maniascope)** by `robby250` — base Rust client, UI, recommender, and calculator (MIT; `crates/ms-osumem` is LGPL-3.0, ported from [tosu](https://github.com/tosuapp/tosu)).
- **[Dan-Overlay](https://github.com/acarranzao1a-png/Dan-Overlay)** by `acarranzao1a-png` — 4K dan estimation algorithms, calibration JSONs (`calib/dan4k/`), badge images (`crates/ms-app/assets/dans/`), and optional `msd.exe`.
- **[rosu-pp](https://github.com/MaxOhn/rosu-pp)** — official osu!standard and osu!mania star rating & PP calculation.
- **[Torosu](https://github.com/Manolo-dl/Torosu)** — keymode conversion (`crates/ms-convert`, MIT).
- `osu!` and `osu!lazer` are trademarks of ppy Pty Ltd. OsuLens is an unaffiliated third-party tool.
