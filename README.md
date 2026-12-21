# DanLens

> **Warning:** As opposed to ManiaScope, I am only using and testing this on Windows and osu!stable. If you happen to use it on Lazer and/or Linux and happen to find anything wrong, tell me or open an issue.

A native Rust osu!mania difficulty viewer and practice playlist client that ports [Dan-Overlay](https://github.com/acarranzao1a-png/Dan-Overlay)'s 4K dan estimation suite into [ManiaScope](https://github.com/robby250/maniascope).

Supports both **osu!stable** and **osu!lazer**.

---

## Features

### All 4K Dan Estimates Calculated & Displayed Together

For every selected 4K beatmap, DanLens runs the new pure-Rust `ms-dan` crate on a background thread and displays **every** estimate simultaneously in the **4K Dan Estimates** card:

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
- Includes **custom progressive vector placeholder emblems** for `1st–10th` Reform, Shoegazer (`1st–10th`, `Luminal`, `Tachyon`), and LN Course (`1st–10th`, `夜明け Yoake`–`夜風 Yokaze`).

### Title Card & Backgrounds

- Shows the **official `osu!` star rating** (via `rosu-pp`, `lazer(true)`, rate-aware) right after `4K` and before ManiaScope's dan calculation.
- Displays the **Reform (ISOR)** and **LN Course** badges directly in the title card alongside ManiaScope's own readout.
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
DanLens/
├── calib/
│   ├── dan4k/          # 4K dan calibration JSONs ported from Dan-Overlay
│   └── ...            # ManiaScope calibration files
├── crates/
│   ├── ms-app/        # Desktop UI (eframe / egui 0.37) + dan_icons.rs + CardBgs
│   ├── ms-calc/       # ManiaScope difficulty engine + rosu-pp osu_stars() helper
│   ├── ms-convert/    # Keymode converter (Torosu port)
│   ├── ms-dan/        # Ported Dan-Overlay 4K Sunny SR, features, strain, classifier & all estimators
│   ├── ms-data/       # SQLite store, osu!stable osu!.db & osu!lazer realm readers
│   ├── ms-model/      # Prediction model & skill tree
│   ├── ms-net/        # Neural rating helpers
│   ├── ms-osumem/     # Live game memory reader (tosu port, LGPL-3.0)
│   └── ms-rec/        # Recommender & playlist builder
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

The compiled binary is written to `target/release/danlens.exe` (Windows) or `target/release/danlens` (Linux).

### MinaCalc (`msd.exe`)

`tools/bin/msd.exe` is used for **Reform (MSD)** role breakdowns and the ISOR Ridge corrector. If `msd.exe` is not present (e.g. on Linux or if removed), all SR-based estimators still run cleanly in SR-only mode.

---

## Known Notes & Limitations

- `calib/dan4k/rice_model.json` (`e4_v1` MoE bundle) is included in the repository for future work, but `ms-dan`'s ISOR path currently runs the full triangulation + `lin_base` + top-scale gate + dual-band RBF Ridge + transition entropy + P2 head + Gaussian anchors stack.
- `DanLens` calculates Dan-Overlay estimates for **4K** charts. Non-4K charts continue to use ManiaScope's built-in rating and dan displays.
- On osu!stable, newly added maps enter playlists after osu! closes and rewrites `osu!.db`; selecting them live works immediately.

---

## Credits & License

DanLens builds on two open-source projects — please see [LICENSE](LICENSE) and [NOTICE](NOTICE) for full details:

- **[ManiaScope](https://github.com/robby250/maniascope)** by `robby250` — base Rust client, UI, recommender, and calculator (MIT; `crates/ms-osumem` is LGPL-3.0, ported from [tosu](https://github.com/tosuapp/tosu)).
- **[Dan-Overlay](https://github.com/acarranzao1a-png/Dan-Overlay)** by `acarranzao1a-png` — 4K dan estimation algorithms, calibration JSONs (`calib/dan4k/`), badge images (`crates/ms-app/assets/dans/`), and optional `msd.exe`.
- **[rosu-pp](https://github.com/MaxOhn/rosu-pp)** — official osu!mania star rating calculation.
- **[Torosu](https://github.com/Manolo-dl/Torosu)** — keymode conversion (`crates/ms-convert`, MIT).
- `osu!` and `osu!lazer` are trademarks of ppy Pty Ltd. DanLens is an unaffiliated third-party tool.
