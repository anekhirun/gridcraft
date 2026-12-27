<p align="center">
  <img src="assets/app-icon/hicolor/256x256/apps/ai.storyteller.gridcraft.png" width="120" height="120" alt="GridCraft app icon">
</p>

<h1 align="center">GridCraft — Thai Office &amp; Desktop Edition</h1>

<p align="center">
  <b>A fast, pure-Rust spreadsheet built for Thai office work, government documents, engineering and bills of quantities — with comprehensive XLSX support.</b>
</p>

<p align="center">
  A custom fork of <a href="https://github.com/storytold/gridcraft"><b>storytold/gridcraft</b></a> by the ArtCraft team and GridCraft contributors,<br>
  distributed under the original dual licence <b>MIT OR Apache-2.0</b>.
</p>

<p align="center">
  <img alt="Pure Rust" src="https://img.shields.io/badge/Pure%20Rust-2024-147a40?style=flat-square&logo=rust&logoColor=white">
  <img alt="Platform: Windows x64 Portable (+ macOS/Linux/Web)" src="https://img.shields.io/badge/Platform-Windows%20x64%20Portable%20(%2B%20macOS%2FLinux%2FWeb)-1f9d55?style=flat-square">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-147a40?style=flat-square">
  <br>
  <img alt="Thai Localization: 1,880 Keys (100%)" src="https://img.shields.io/badge/Thai%20Localization-1%2C880%20Keys%20(100%25)-107C41?style=flat-square">
  <img alt="Thai Calendar: Buddhist Era (+543) &amp; BAHTTEXT" src="https://img.shields.io/badge/Thai%20Calendar-Buddhist%20Era%20(%2B543)%20%26%20BAHTTEXT-1f9d55?style=flat-square">
  <img alt="Sandbox: Win32 Job Objects + AppContainer" src="https://img.shields.io/badge/Sandbox-Win32%20Job%20Objects%20%2B%20AppContainer-0b5a33?style=flat-square&logo=windows&logoColor=white">
  <img alt="Release: v0.20.0-thai.1" src="https://img.shields.io/badge/Release-v0.20.0--thai.1-107C41?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/anekhirun/gridcraft/releases/latest">
    <img alt="Download Portable Windows x64 v0.20.0-thai.1" src="https://img.shields.io/badge/%E2%AC%87%20Download-Portable%20Windows%20x64%20v0.20.0--thai.1-107C41?style=for-the-badge&logo=windows&logoColor=white">
  </a>
</p>

<p align="center">
  <b><a href="https://github.com/anekhirun/gridcraft/releases/latest">Download Portable Windows x64 v0.20.0-thai.1</a></b><br>
  <sub>No installer required — unzip the archive and launch <code>gridcraft.exe</code> immediately.</sub>
</p>

<br>

<p align="center">
  <img src="docs/images/hero-sales.png" alt="GridCraft Thai Office &amp; Desktop Edition showing the emerald title bar, command search, nine-tab ribbon and the Quarterly Sales Dashboard sample" width="100%">
  <br><sub><b>Quarterly Sales Dashboard</b> — the emerald title bar, centred command search, three-row ribbon and live sales dashboard, rendered offscreen by GridCraft itself.</sub>
</p>

<p align="center">
  <a href="#visual-tour">Visual Tour</a> ·
  <a href="#whats-new-in-this-fork">Fork Highlights</a> ·
  <a href="#quick-start--portable--build-from-source">Quick Start</a> ·
  <a href="#headless-cli--mcp">CLI &amp; MCP</a> ·
  <a href="#architecture--23-crates">Architecture</a> ·
  <a href="#license--attribution">License &amp; Credits</a>
</p>

---

## Visual Tour

Every screenshot below is rendered offscreen by this fork's own GridCraft build (`crates/ui-egui/examples/snapshot.rs`) in a `1536×864` window at `125%` scaling (crisp `1920×1080` output), using original sample workbooks created in code. No screenshots were captured from other applications, and no personal files are shown.

<table>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/thai-office-ui.png" alt="Thai interface showing the Budget Summary table, a Buddhist-era date, Thai accounting numbers and a BAHTTEXT formula" width="100%">
  <p align="center"><sub><b>Full Thai UI &amp; Buddhist Era Dates</b><br>Thai ribbon and menus, a Buddhist-era date (2569), a Thai accounting table, crisp 1 px borders, conditional formatting and <code>=BAHTTEXT()</code> in the formula bar.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/format-cells-dialog.png" alt="The redesigned fixed-size Format Cells dialog with six tabs, open on the Border tab over the Household Budget sheet" width="100%">
  <p align="center"><sub><b>Redesigned Format Cells Dialog with Six Tabs</b><br>Fixed-size dialog (<code>Ctrl+1</code>) with Number, Alignment, Font, Border, Fill and Protection tabs, a live border preview and partial style patching.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/backstage-home.png" alt="File Backstage Home page with left navigation, greeting and miniature workbook template cards including Blank workbook" width="100%">
  <p align="center"><sub><b>File Backstage &amp; Templates</b><br>Left navigation, a greeting, the <code>Blank workbook</code> card and built-in sample workbook cards drawn with live miniature grids.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/assistant-python.png" alt="Formulas tab with colourful function categories, Insert Python button and the Assistant pane on the right showing provider settings" width="100%">
  <p align="center"><sub><b>Formulas, Python &amp; AI Assistant</b><br>Colour-coded function library, <code>Insert Python</code>, error checking and the <code>Assistant</code> pane with OpenAI-compatible and local Ollama providers.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/dark-insert.png" alt="The sales dashboard in dark mode with the Insert ribbon tab open showing clean-room vector icons" width="100%">
  <p align="center"><sub><b>Dark Mode &amp; Insert Tab</b><br>Full dark theme with clean-room vector icons, group captions and quick-launch buttons.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/pivot.png" alt="PivotTable summarising revenue by region and product with a Channel filter, grand totals and the PivotTable Fields pane" width="100%">
  <p align="center"><sub><b>PivotTables, Slicers &amp; Timelines</b><br>Field list, filters, calculated fields and items, timelines, 15 Show Values As modes, <code>GETPIVOTDATA</code> and XLSX round-tripping.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/format-chart.png" alt="The sales dashboard with the column chart selected, resize handles, outlined source data, Chart Design tab and Format Chart Area pane" width="100%">
  <p align="center"><sub><b>17 Chart Types &amp; Detailed Formatting</b><br>Chart Design tab, resize handles, source-data outlines and the Format Chart Area pane with secondary axis and error bars.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/page-break.png" alt="Household budget in Page Break Preview with a blue print area, dashed page break, Page 1 and Page 2 watermarks and greyed-out surrounding area" width="100%">
  <p align="center"><sub><b>Page Break Preview &amp; Sharp Thai-Font PDF Export</b><br>Print area, manual page breaks, page watermarks, print settings and PDF export using the cell's actual <code>.ttc</code>/<code>.ttf</code> Thai font.</sub></p>
</td>
</tr>
</table>

**More sample workbooks:**

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/budget.png" alt="Household Budget sample with accounting number formats, conditional formatting colour scale, frozen header and bar chart" width="100%"><p align="center"><sub><b>Formatting &amp; Budget</b> — accounting formats, conditional rules, colour scales and a bar chart.</sub></p></td>
<td width="50%" valign="top"><img src="docs/images/grades-formulas.png" alt="Gradebook sample with IFS letter grades, green highlights, data bars and the Formulas ribbon tab" width="100%"><p align="center"><sub><b>Formulas &amp; Gradebook</b> — 500+ functions, dynamic arrays, LET/LAMBDA and structured table references.</sub></p></td>
</tr>
</table>

---

## What's New in This Fork

Fork `anekhirun/gridcraft` builds on `storytold/gridcraft` across **seven sprints** to deliver practical Thai office documents, government forms, engineering calculations and bills of quantities (BOQ), alongside a redesigned desktop UI, stronger security and first-class automation.

### 1. Complete Thai Office, Government and Engineering/BOQ Support

- **Full Thai interface with 1,880 strings (100%)** — choose `View → Interface language → Thai (ไทย)` or run `app.language.set {"language":"th"}` (or start with `--region th-TH` to use the Thai region from launch).
- **`th-TH` region and Buddhist-era calendar** — Buddhist Era years (`b` / `bb` / `bbbb`, automatically adding 543), Thai month and weekday names, Thai digits (`D0`/`0D`) and accounting number formats.
- **Thai functions** — `BAHTTEXT`, `THAINUMSTRING`, `ROUNDBAHTUP` and `ROUNDBAHTDOWN`, available both in cells and in the formula bar.
- **Automatic Thai word wrapping** — wrapped merged cells break Thai text using a dictionary via `craft-text`, both in the grid and in the in-cell editor.
- **Thai fonts ready out of the box** — scans Windows fonts on startup and maps paired Thai typefaces (`Browallia New`, `Cordia New`, `Angsana New`, `TH Sarabun New ↔ PSK`, `* New ↔ *UPC`) so metrics and appearance match official Thai documents.
- **Rich text and Thai-font PDF** — per-run underline support in `<si><r>` and PDF export using the cell's real `.ttc`/`.ttf` font, font fallback and Thai shaping (HarfRust/Type 3 subset + `/ToUnicode`) to match the screen 100%.

### 2. Redesigned Desktop UI That Stays Sharp and Familiar

- **Emerald title bar** with centred command search (`Search…`), `Share`, `Assistant` and window controls.
- **Full nine-tab ribbon** — Home, Insert, Draw, Page Layout, Formulas, Data, Review, View and Automate, with clean-room vector icons, group captions and `[↘]` quick-settings launchers.
- **Three-row layout that fits a 1080p screen at 125% DPI** — both English and Thai stay within the viewport at 1536 pt width.
- **Fixed-size `Format Cells` dialog (`Ctrl+1`) with six tabs** — Number, Alignment, Font, Border, Fill and Protection, partial style patching and real border previews.
- **Crisp 1-physical-pixel gridlines and a compact sheet bar** — 18–20 sheets visible at once.
- **Refreshed File Backstage and templates** — left navigation, greeting and miniature-grid template cards, including `Blank workbook`.

### 3. Fast Large-File Workflow and Lossless XLSX Round-Trip

- **Open 100 MB+ files immediately** — uses cached formula values and streaming readers for shared strings and worksheet rows (supporting files larger than 512 MiB), with a progress card and Cancel button.
- **Multi-core calculation and accelerated indexes** — multi-threaded formula calculation plus cached lookup and text-criteria indexes for `XLOOKUP`, `VLOOKUP`, `HLOOKUP`, `MATCH`, `XMATCH` and `SUMIFS`.
- **Lossless round-trip** — preserves OOXML parts, VBA, digital signatures, external link caches, slicers, grouped shapes and x14 extensions byte-for-byte.
- **Automatic crash recovery** — Recovery Journal with Restore/Discard, atomic saves and a repair mode for corrupt XML.

### 4. Advanced Analytics Without Leaving the Sheet

- **Independent split panes (2–4)** — scroll different parts of the sheet simultaneously, use Fill Handle with preview and `Esc` to cancel, and use Undo/Redo-capable example-based fill.
- **17 in-depth chart types** — Chart Design, secondary axis, error bars, data tables, trendlines and the Format Chart Area pane.
- **Complete PivotTables** — calculated fields and items, timelines, 15 Show Values As modes, report layouts, filters, grouping, `GETPIVOTDATA` and XLSX save/load round-trip.
- **DAX Data Model engine** — format, parse, bind, evaluate, pivot and measures through both the GUI and `gridcraft-cli dax`.
- **Data import and transform** — Parquet import/export, SQLite, PostgreSQL and MySQL connectors, refreshable declarative queries and offline `FILTERXML`.

### 5. OS-Level Confinement and Agent-Ready Automation

- **Windows Sandbox** — process confinement using **Win32 Job Objects + AppContainer + Restricted Token**, limiting file access, network, memory, CPU time and process count.
- **Python in cells via `=PY("...")`** — runs Python code in a sandboxed worker with a nonce protocol and a memory watchdog.
- **VBA Viewer (`MS-OVBA`)** — reads module listings and VBA source in read-only mode (never executes VBA), with a conversion helper for Python and macros, while preserving the original `vbaProject.bin` intact.
- **`Assistant` AI pane** — supports OpenAI-compatible providers, DeepSeek/opencode-go and local Ollama, stores API keys in the OS credential store, works through GridCraft commands under allowed folders and groups all edits from one request into a **single Undo Group**.
- **Headless automation** — `gridcraft-cli` and the MCP server expose every GridCraft command.

---

## Quick Start — Portable & Build from Source

### 1) Download the Ready-to-Use Build (Windows x64 Portable)

1. Open the [Releases](https://github.com/anekhirun/gridcraft/releases/latest) page and download `gridcraft-v0.20.0-thai.1-windows-x64.zip`.
2. Extract the ZIP to a folder of your choice.
3. Double-click `gridcraft.exe` — no installation or administrator rights required (`gridcraft-cli.exe` is included in the same ZIP).
4. Verify the download with `SHA256SUMS.txt` attached to the release.

**Switch to Thai:** open `View → Interface language → Thai (ไทย)` or run `app.language.set {"language":"th"}`.

To start in the Thai region immediately: `gridcraft.exe --region th-TH`.

Requirement: Windows 10/11 x64 and graphics supporting DirectX 12 or OpenGL/Vulkan. If you encounter driver issues, select a backend with `WGPU_BACKEND=dx12|vulkan|gl`.

### 2) Quick Start with the Keyboard and Commands

```powershell
# Open a built-in sample workbook
.\gridcraft.exe --sample sales
.\gridcraft.exe --sample budget
.\gridcraft.exe --sample grades

# Open a workbook file
.\gridcraft.exe book.xlsx

# Launch with a control channel for automation
.\gridcraft.exe --sample sales --control 7979

# Start with the Thai region and Thai language
.\gridcraft.exe --region th-TH
```

### 3) Build from Source

Requires **Rust 1.95+** (edition 2024) and Git to fetch dependencies from `storytold/*`.

```powershell
git clone https://github.com/anekhirun/gridcraft.git
cd gridcraft
git checkout excel-parity

# Recommended: point to a checkout of storytold/craft-fonts to embed OFL fonts
# (includes Noto Sans Thai for UI/PDF and other licensed typefaces)
$env:CRAFT_FONTS_DIR = "<path-to-craft-fonts>"

# Launch the desktop application
cargo run --release -p gridcraft

# Open a sample workbook
cargo run --release -p gridcraft -- --sample sales

# Run the quality checks
cargo xtask assets
cargo xtask layers
cargo xtask i18n-report
cargo test -p gridcraft-ui-egui
```

> Without `CRAFT_FONTS_DIR`, the app still runs and uses installed system fonts (including Thai fonts scanned from Windows). Setting `CRAFT_FONTS_DIR` embeds the optional OFL craft-fonts faces used for PDF export and consistent Thai typography.

### 4) Common Workflows

- Open `book.xlsx` and press `Ctrl+1` to format numbers, borders and alignment.
- Select a data range and insert a PivotTable to summarise totals by region or product.
- Use `=BAHTTEXT(C11)` to convert an amount into Thai words, and format dates with `[$-th-TH]d mmmm bbbb` to display Buddhist-era years.
- Export to PDF via `File → Export → PDF`, using each cell's actual Thai font.

---

## Headless CLI & MCP

`gridcraft-cli` runs without a window and shares the same engine and commands as the desktop application.

```powershell
# Evaluate formulas (including Thai functions)
.\gridcraft-cli.exe eval "=BAHTTEXT(1234)"
.\gridcraft-cli.exe eval "=ROUNDBAHTUP(1234.56)"
.\gridcraft-cli.exe eval --region th-TH "=TEXT(46309,\"[$-th-TH]d mmmm bbbb\")"

# Check formulas and round-trip fidelity for files or folders
.\gridcraft-cli.exe check book.xlsx

# Verify whether this machine can confine processes
.\gridcraft-cli.exe sandbox-check

# Read or convert VBA modules in read-only mode (never executes VBA)
.\gridcraft-cli.exe vba book.xlsm
.\gridcraft-cli.exe vba book.xlsm --module Module1 --convert python

# DAX Data Model engine
.\gridcraft-cli.exe dax --help

# Start the headless MCP server
.\gridcraft-cli.exe mcp --headless
```

The MCP server provides tools such as `read_range`, `write_range`, `set_cell`, `evaluate_formula`, `format_range`, `insert_chart`, `create_table`, `sort_range`, `filter` and `execute_command`, exposing every GridCraft command. See [`docs/cli.md`](docs/cli.md), [`docs/mcp.md`](docs/mcp.md) and [`docs/control-protocol.md`](docs/control-protocol.md) for details.

---

## Architecture — 23 Crates

GridCraft is an engine-first Cargo workspace that enforces dependency layers with `cargo xtask layers` (lower-layer crates may not depend on egui, winit or rfd). The `ui-egui` frontend is separated from the engine so the UI can be replaced without touching engine code.

| Layer | Crates | Responsibility |
|---|---|---|
| L0 | `core`, `numfmt`, `pdf`, `sandbox` | Addresses, values, errors and dates; number formats (including Buddhist Era and Thai digits); PDF and Thai fonts; process confinement |
| L1 | `formula`, `dax`, `functions`, `math` | Lexer, parser and printer; DAX; 500+ worksheet functions (including `BAHTTEXT`); equations and OMML |
| L2 | `model`, `calc`, `xlsx`, `vba`, `parquet`, `python` | Workbook, sheet, style, chart and pivot models; dependency graph and multi-threaded calculation; XLSX/CSV/XLSB/ODS with lossless OOXML; MS-OVBA decoder; Parquet; Python worker |
| L3 | `chart` | Toolkit-independent chart layout and rendering |
| L5 | `engine` | Session, ribbon commands, history/undo, clipboard, sort/filter, file I/O and recovery |
| L6 | `ui-egui`, `mcp`, `datasource` | egui UI, control channel, MCP server and data connectors |
| L7 | `apps/gridcraft`, `apps/gridcraft-cli`, `apps/gridcraft-web` | Desktop app, headless CLI and web (WASM) |
| Tooling | `xtask` | `layers`, `assets`, `i18n-report`, `parity` and quality tasks |

**23 workspace crates = 19 library crates + 3 apps + 1 xtask**

- Contributor rules and quality gates: [`AGENTS.md`](AGENTS.md)
- Asset provenance: [`ATTRIBUTION.md`](ATTRIBUTION.md)
- Architecture details: [`docs/architecture.md`](docs/architecture.md)

### Development Checks

```powershell
cargo xtask assets          # Every asset must be listed in ATTRIBUTION.md
cargo xtask layers          # Verify dependency layers across all 23 crates
cargo xtask i18n-report     # Check translation coverage (th: 1,880 keys, 0 missing)
cargo clippy -p gridcraft-ui-egui --examples -- -D warnings
cargo fmt --all -- --check
```

---

## License & Attribution

This fork is distributed under the same dual licence as the upstream project: **MIT OR Apache-2.0**, at your option.

- **Upstream project:** [storytold/gridcraft](https://github.com/storytold/gridcraft) — created by the **ArtCraft Team** and **GridCraft contributors**.
- **Upstream copyright:** Copyright (c) 2026 ArtCraft Team and the GridCraft contributors. Required notices are in [`NOTICE`](NOTICE).
- **Licence texts:** [`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).
- **Modifications in this fork:** Thai localization and typography, Buddhist-era calendar and Thai functions, desktop UI overhaul, large-file and lossless-XLSX improvements, Windows Sandbox, Python-in-cells, VBA viewer and Assistant integration.
- **Assets:** All bundled assets keep their own open licences and are listed with author, source and licence in [`ATTRIBUTION.md`](ATTRIBUTION.md). All UI icons are original clean-room vector drawings in code. Every screenshot in this README was rendered from this repository's own GridCraft build with original sample workbooks created in code. GridCraft does not bundle fonts; it uses fonts installed on the system and, optionally, the OFL faces from [`storytold/craft-fonts`](https://github.com/storytold/craft-fonts) via `CRAFT_FONTS_DIR`.
- **Trademarks:** The upstream ArtCraft/GridCraft names and brand marks belong to their respective owners. This fork identifies itself as **GridCraft — Thai Office & Desktop Edition** and does not use upstream ArtCraft banner logos in this README.

<p align="center">
  <sub>Built with Rust · Made for Thai office work and everyone who loves fast, open spreadsheets.</sub>
</p>
