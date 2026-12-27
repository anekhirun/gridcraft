<p align="center">
  <img src="assets/app-icon/hicolor/256x256/apps/ai.storyteller.gridcraft.png" width="120" height="120" alt="GridCraft app icon">
</p>

<h1 align="center">GridCraft — Thai Office &amp; Desktop Edition</h1>

<p align="center">
  <b>สเปรดชีต Rust ล้วนที่พร้อมสำหรับงานเอกสารไทย ราชการ วิศวกรรม และ BOQ — เร็ว ปลอดภัย เปิดไฟล์ XLSX ได้ครบถ้วน</b><br>
  <b>A fast, pure-Rust spreadsheet built for Thai office work, government documents, engineering/BOM and everyday XLSX files.</b>
</p>

<p align="center">
  Custom Fork developed from <a href="https://github.com/storytold/gridcraft"><b>storytold/gridcraft</b></a> (ArtCraft team &amp; GridCraft contributors),<br>
  released under the original dual licence <b>MIT OR Apache-2.0</b>.
</p>

<p align="center">
  <img alt="Pure Rust" src="https://img.shields.io/badge/Pure%20Rust-2024-147a40?style=flat-square&logo=rust&logoColor=white">
  <img alt="Platform: Windows x64 Portable (+ macOS/Linux/Web)" src="https://img.shields.io/badge/Platform-Windows%20x64%20Portable%20(%2B%20macOS%2FLinux%2FWeb)-1f9d55?style=flat-square">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-147a40?style=flat-square">
  <br>
  <img alt="Thai Localization: 1,880 Keys (100%)" src="https://img.shields.io/badge/Thai%20Localization-1%2C880%20Keys%20(100%25)-107C41?style=flat-square">
  <img alt="Thai Calendar: พ.ศ. (+543) & BAHTTEXT" src="https://img.shields.io/badge/Thai%20Calendar-%E0%B8%9E.%E0%B8%A8.%20(%2B543)%20%26%20BAHTTEXT-1f9d55?style=flat-square">
  <img alt="Sandbox: Win32 Job Objects + AppContainer" src="https://img.shields.io/badge/Sandbox-Win32%20Job%20Objects%20%2B%20AppContainer-0b5a33?style=flat-square&logo=windows&logoColor=white">
  <img alt="Release: v0.20.0-thai.1" src="https://img.shields.io/badge/Release-v0.20.0--thai.1-107C41?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/anekhirun/gridcraft/releases/latest">
    <img alt="Download Portable Windows x64 v0.20.0-thai.1" src="https://img.shields.io/badge/%E2%AC%87%20Download-Portable%20Windows%20x64%20v0.20.0--thai.1-107C41?style=for-the-badge&logo=windows&logoColor=white">
  </a>
</p>

<p align="center">
  <b><a href="https://github.com/anekhirun/gridcraft/releases/latest">ดาวน์โหลดโปรแกรมพร้อมใช้ / Download Portable Windows x64 v0.20.0-thai.1</a></b><br>
  <sub>ไม่ต้องติดตั้ง — แตก ZIP แล้วเปิด <code>gridcraft.exe</code> ได้ทันที / No installer — unzip and run <code>gridcraft.exe</code>.</sub>
</p>

<br>

<p align="center">
  <img src="docs/images/hero-sales.png" alt="GridCraft Thai Office &amp; Desktop Edition showing the new emerald title bar, command search, nine-tab ribbon and the Quarterly Sales Dashboard sample" width="100%">
  <br><sub><b>Quarterly Sales Dashboard</b> — the new emerald title bar, centred command search, 3-row Ribbon and the live sales dashboard, rendered offscreen by GridCraft itself.</sub>
</p>

<p align="center">
  <a href="#visual-tour--หน้าตาโปรแกรมจริง">Visual Tour</a> ·
  <a href="#whats-new-in-this-fork--จุดเด่นของ-fork-นี้">Fork Highlights</a> ·
  <a href="#quick-start--portable--build-from-source">Quick Start</a> ·
  <a href="#headless-cli--mcp">CLI &amp; MCP</a> ·
  <a href="#architecture--23-crates">Architecture</a> ·
  <a href="#license--attribution">License &amp; Credits</a>
</p>

---

## Visual Tour / หน้าตาโปรแกรมจริง

ทุกภาพด้านล่างเรนเดอร์จากโปรแกรม GridCraft ของ Fork นี้เองด้วย `crates/ui-egui/examples/snapshot.rs` บนหน้าต่าง `1536×864` ที่มาตราส่วน `125%` (เอาต์พุตคมชัด `1920×1080`) โดยใช้ข้อมูลตัวอย่างที่สร้างขึ้นเองในโค้ด ไม่มีภาพแคปจากโปรแกรมอื่นหรือไฟล์ส่วนตัวใด ๆ

Every screenshot below is rendered offscreen by this fork's own GridCraft build (`crates/ui-egui/examples/snapshot.rs`), using original sample workbooks built in code.

<table>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/thai-office-ui.png" alt="Thai interface with ใบสรุปงบประมาณ table, Buddhist-era date, Thai accounting numbers and BAHTTEXT formula" width="100%">
  <p align="center"><sub><b>เมนูภาษาไทยเต็มรูปแบบ &amp; พ.ศ.</b><br>Thai UI, Buddhist-era date (2569), Thai accounting table, crisp 1 px borders, conditional formatting and <code>=BAHTTEXT()</code> in the formula bar.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/format-cells-dialog.png" alt="The redesigned fixed-size Format Cells dialog with six tabs open on the Border tab over the Household Budget sheet" width="100%">
  <p align="center"><sub><b>Format Cells 6 แท็บโฉมใหม่</b><br>Fixed-size dialog (<code>Ctrl+1</code>) with Number, Alignment, Font, Border, Fill and Protection tabs, live border preview and partial style patch.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/backstage-home.png" alt="File Backstage Home page with left navigation, greeting and miniature workbook template cards including Blank workbook" width="100%">
  <p align="center"><sub><b>File Backstage &amp; เทมเพลต</b><br>Left navigation, greeting, <code>Blank workbook</code> card and built-in sample workbook cards drawn with live miniature grids.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/assistant-python.png" alt="Formulas tab with colourful function categories, Insert Python button and the Assistant pane on the right showing provider settings" width="100%">
  <p align="center"><sub><b>Formulas, Python &amp; AI Assistant</b><br>Colour-coded function library, <code>Insert Python</code>, error checking, and the <code>Assistant</code> pane with OpenAI-compatible / local Ollama providers.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/dark-insert.png" alt="The sales dashboard in dark mode with the Insert ribbon tab open showing clean-room vector icons" width="100%">
  <p align="center"><sub><b>Dark Mode &amp; แท็บ Insert</b><br>Full dark theme with clean-room Fluent-style vector icons, group captions and launchers.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/pivot.png" alt="PivotTable summarising revenue by region and product with Channel filter, grand totals and the PivotTable Fields pane" width="100%">
  <p align="center"><sub><b>PivotTables &amp; Slicers/Timelines</b><br>Field list, filters, calculated fields/items, timelines, 15 Show Values As modes, <code>GETPIVOTDATA</code> and XLSX round-trip.</sub></p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
  <img src="docs/images/format-chart.png" alt="The sales dashboard with the column chart selected, resize handles, outlined source data, Chart Design tab and Format Chart Area pane" width="100%">
  <p align="center"><sub><b>กราฟ 17 รูปแบบ &amp; แผงตั้งค่าเชิงลึก</b><br>Chart Design tab, resize handles, source-data outlines and Format Chart Area pane with secondary axis and error bars.</sub></p>
</td>
<td width="50%" valign="top">
  <img src="docs/images/page-break.png" alt="Household budget in Page Break Preview with blue print area, dashed page break, Page 1 and Page 2 watermarks and greyed outside area" width="100%">
  <p align="center"><sub><b>Page Break Preview &amp; ส่งออก PDF ฟอนต์ไทยคมชัด</b><br>Print area, manual page breaks, page watermarks, print settings and PDF export using the cell's real <code>.ttc</code>/<code>.ttf</code> Thai font.</sub></p>
</td>
</tr>
</table>

**ตัวอย่างเพิ่มเติม / More sample workbooks:**

<table>
<tr>
<td width="50%" valign="top"><img src="docs/images/budget.png" alt="Household Budget sample with accounting number formats, conditional formatting colour scale, frozen header and bar chart" width="100%"><p align="center"><sub><b>Formatting &amp; Budget</b> — accounting formats, conditional rules, colour scales and a bar chart.</sub></p></td>
<td width="50%" valign="top"><img src="docs/images/grades-formulas.png" alt="Gradebook sample with IFS letter grades, green highlights, data bars and the Formulas ribbon tab" width="100%"><p align="center"><sub><b>Formulas &amp; Gradebook</b> — 500+ functions, dynamic arrays, LET/LAMBDA and structured table references.</sub></p></td>
</tr>
</table>

---

## What's New in This Fork / จุดเด่นของ Fork นี้

Fork `anekhirun/gridcraft` พัฒนาต่อยอดจาก `storytold/gridcraft` ครบ **7 Sprints** เพื่อให้ทำงานเอกสารไทยได้จริงในสำนักงาน หน่วยงานราชการ งานวิศวกรรม และงานประมาณราคา (BOQ) พร้อมปรับโฉม Desktop UI และเพิ่มความสามารถด้านความปลอดภัยและระบบอัตโนมัติ

### 1. งานเอกสารไทย ราชการ และวิศวกรรม/BOQ ครบวงจร
**Complete Thai office, government and engineering/BOQ support**

- **เมนูภาษาไทยครบ 1,880 คำ (100%)** — เลือก `View → Interface language → ไทย` หรือสั่ง `app.language.set {"language":"th"}` (หรือเปิดโปรแกรมด้วย `--region th-TH` เพื่อใช้ภูมิภาคไทยตั้งแต่ต้น)
- **ภูมิภาค `th-TH` และปฏิทินพุทธศักราช** — ปี พ.ศ. (`b` / `bb` / `bbbb`, บวก 543 อัตโนมัติ), ชื่อเดือน/วันภาษาไทย, เลขไทย (`D0`/`0D`) และรูปแบบตัวเลขบัญชี
- **ฟังก์ชันภาษาไทย** — `BAHTTEXT`, `THAINUMSTRING`, `ROUNDBAHTUP`, `ROUNDBAHTDOWN` ใช้ได้ทั้งในเซลล์และ Formula Bar
- **ตัดคำภาษาไทยอัตโนมัติ** — เซลล์ผสานข้อความ (wrap) ตัดคำไทยด้วยพจนานุกรมผ่าน `craft-text` ทั้งในกริดและตัวแก้ไขในเซลล์
- **ฟอนต์ไทยพร้อมใช้ทันที** — สแกนฟอนต์ Windows ตอนเปิดโปรแกรม และจับคู่ฟอนต์ไทยคู่แฝด (`Browallia New`, `Cordia New`, `Angsana New`, `TH Sarabun New ↔ PSK`, `* New ↔ *UPC`) ให้เมตริกและหน้าตาตรงกับเอกสารราชการไทย
- **Rich-Text และ PDF ฟอนต์ไทย** — รองรับขีดเส้นใต้รายคำใน `<si><r>` และส่งออก PDF ด้วยฟอนต์ `.ttc`/`.ttf` จริงของเซลล์ จับคู่ฟอนต์และจัดรูปอักษรไทย (HarfRust/Type 3 subset + `/ToUnicode`) ให้ตรงกับหน้าจอ 100%

### 2. โฉมหน้าตา Desktop UI ใหม่คมชัด ใช้งานคุ้นมือ
**Redesigned desktop UI that stays sharp and familiar**

- **แถบหัวสีเขียวมรกต** พร้อมกล่องค้นหาคำสั่ง (`Search…`) ตรงกลาง, ปุ่ม `Share`, `Assistant` และปุ่มควบคุมหน้าต่าง
- **Ribbon ครบ 9 แท็บ** — Home, Insert, Draw, Page Layout, Formulas, Data, Review, View, Automate พร้อมไอคอนเวกเตอร์ Clean-room Fluent, ป้ายชื่อกลุ่ม และปุ่ม `[↘]` เปิดตั้งค่าด่วน
- **จัดเรียง 3 แถวพอดีจอ 1080p (125% DPI)** — ทั้งภาษาอังกฤษและภาษาไทยไม่ล้นขอบจอที่ความกว้าง 1536 pt
- **หน้าต่าง `Format Cells` (`Ctrl+1`) ขนาดคงที่ 6 แท็บ** — Number, Alignment, Font, Border, Fill, Protection พร้อม Partial Style Patch และตัวอย่างเส้นขอบจริง
- **เส้นตารางคมกริบ 1 Physical Pixel** และ **แถบชีตด้านล่างกระชับ** มองเห็นได้ 18–20 ชีตพร้อมกัน
- **File Backstage และเทมเพลตใหม่** — แถบนำทางซ้าย คำทักทาย และการ์ดตัวอย่างตารางจิ๋วรวมถึง `Blank workbook`

### 3. ประสิทธิภาพสูงสำหรับไฟล์ใหญ่ & รักษาโครงสร้าง `.xlsx` 100%
**Fast large-file workflow and lossless XLSX round-trip**

- **เปิดไฟล์ใหญ่ 100 MB+ ทันที** — ใช้ค่า Cached ของสูตรและ Streaming Reader สำหรับ shared strings/worksheet rows (รองรับไฟล์เกิน 512 MiB) พร้อมการ์ดความคืบหน้าและปุ่มยกเลิก
- **คำนวณหลายคอร์และดัชนีเร่งความเร็ว** — คำนวณสูตรแบบ multi-threaded พร้อมดัชนี cached lookup/text-criteria สำหรับ `XLOOKUP`, `VLOOKUP`, `HLOOKUP`, `MATCH`, `XMATCH`, `SUMIFS`
- **Lossless Round-Trip** — เก็บชิ้นส่วน OOXML/VBA/ลายเซ็นดิจิทัล/External Link Cache/Slicer/Grouped Shapes และส่วนขยาย x14 ไว้แบบ byte-for-byte
- **กู้คืนอัตโนมัติเมื่อโปรแกรมปิดฉุกเฉิน** — Recovery Journal พร้อมตัวเลือก Restore/Discard, บันทึกแบบ Atomic และโหมดเปิดซ่อมไฟล์ XML ชำรุด

### 4. วิเคราะห์ข้อมูลขั้นสูง (Charts, PivotTables, DAX Data Model, Get & Transform)
**Advanced analytics without leaving the sheet**

- **Independent Split Panes 2–4 ช่อง** เลื่อนดูคนละส่วนของชีตพร้อมกัน, Fill Handle พร้อมตัวอย่างและกด `Esc` ยกเลิก, Flash Fill ที่ Undo/Redo ได้
- **กราฟเชิงลึก 17 รูปแบบ** — Chart Design, Secondary Axis, Error Bars, Data Tables, Trendlines และ Format Chart Area pane
- **PivotTable ครบเครื่อง** — Calculated Fields/Items, Timelines, Show Values As 15 โหมด, Report Layout, Filters, Grouping, `GETPIVOTDATA` และบันทึก/อ่านกลับใน XLSX
- **เอนจิน DAX Data Model** — format/parse/bind/evaluate/pivot/measures ผ่านทั้ง GUI และ `gridcraft-cli dax`
- **Get & Transform** — นำเข้า/ส่งออก Parquet, ตัวเชื่อม SQLite และ PostgreSQL/MySQL, คำสั่ง Declarative Query แบบ Refresh ได้ และ `FILTERXML` แบบออฟไลน์

### 5. ความปลอดภัยระดับ OS & ระบบอัตโนมัติ
**OS-level confinement and agent-ready automation**

- **Windows Sandbox** — กักกันโปรเซสด้วย **Win32 Job Objects + AppContainer + Restricted Token** จำกัดไฟล์ เครือข่าย หน่วยความจำ เวลา CPU และจำนวนโปรเซส
- **Python ในเซลล์ `=PY("...")`** — รันโค้ด Python ผ่าน Worker ที่ถูกกักกันด้วย Sandbox พร้อม nonce protocol และ memory watchdog
- **VBA Viewer (`MS-OVBA`)** — อ่านรายการโมดูลและซอร์สโค้ด VBA แบบ read-only (ไม่รัน VBA) พร้อมตัวช่วยแปลงเป็น Python/Macro และรักษา `vbaProject.bin` เดิมไว้ครบถ้วน
- **แผงผู้ช่วย AI `Assistant`** — รองรับ OpenAI-compatible, DeepSeek/opencode-go และ Local Ollama เก็บ API key ใน OS credential store ทำงานผ่านคำสั่ง GridCraft ภายใต้โฟลเดอร์ที่อนุญาต และรวมทุกการแก้ไขในคำขอเดียวเป็น **1 Undo Group**
- **Automation ไร้หน้าจอ** — `gridcraft-cli` และ MCP Server เรียกได้ทุกคำสั่งของ GridCraft

---

## Quick Start — Portable & Build from Source

### 1) ดาวน์โหลดเวอร์ชันพร้อมใช้ (Windows x64 Portable)

1. เปิดหน้า [Releases](https://github.com/anekhirun/gridcraft/releases/latest) แล้วดาวน์โหลด `gridcraft-v0.20.0-thai.1-windows-x64.zip`
2. แตกไฟล์ ZIP ไปยังโฟลเดอร์ที่ต้องการ
3. ดับเบิลคลิก `gridcraft.exe` — ไม่ต้องติดตั้งและไม่ต้องใช้สิทธิ์ผู้ดูแลระบบ (มี `gridcraft-cli.exe` มาด้วยใน ZIP เดียวกัน)
4. ตรวจสอบไฟล์ด้วย `SHA256SUMS.txt` ที่แนบมากับ Release

**สลับเป็นภาษาไทย / Switch to Thai:** เปิดเมนู `View → Interface language → ไทย` หรือเรียกคำสั่ง `app.language.set {"language":"th"}`  
หากต้องการเริ่มด้วยภูมิภาคไทยทันที: `gridcraft.exe --region th-TH`

 Requirement: Windows 10/11 x64 และกราฟิกที่รองรับ DirectX 12 หรือ OpenGL/Vulkan (หากมีปัญหาไดรเวอร์ สามารถกำหนด `WGPU_BACKEND=dx12|vulkan|gl` ได้)

### 2) เริ่มต้นเร็วด้วยคีย์บอร์ดและคำสั่ง

```powershell
# เปิดไฟล์ตัวอย่างในตัว
.\gridcraft.exe --sample sales
.\gridcraft.exe --sample budget
.\gridcraft.exe --sample grades

# เปิดไฟล์จริง
.\gridcraft.exe book.xlsx

# เปิดพร้อม Control Channel สำหรับ automation
.\gridcraft.exe --sample sales --control 7979

# เปิดด้วยภูมิภาคไทยและภาษาไทย
.\gridcraft.exe --region th-TH
```

### 3) Build จากซอร์สโค้ด

ต้องใช้ **Rust 1.95+** (edition 2024) และ Git ในการดึง dependency จาก `storytold/*`

```powershell
git clone https://github.com/anekhirun/gridcraft.git
cd gridcraft
git checkout excel-parity

# แนะนำ: ชี้ไปยัง checkout ของ storytold/craft-fonts เพื่อ embed ฟอนต์ OFL
# (รวม Noto Sans Thai สำหรับ UI/PDF และฟอนต์อื่น ๆ ที่ได้รับอนุญาต)
$env:CRAFT_FONTS_DIR = "C:\path\to\craft-fonts"

# เปิดโปรแกรม desktop
cargo run --release -p gridcraft

# เปิดไฟล์ตัวอย่าง
cargo run --release -p gridcraft -- --sample sales

# รันชุดตรวจสอบคุณภาพ
cargo xtask assets
cargo xtask layers
cargo xtask i18n-report
cargo test -p gridcraft-ui-egui
```

> Without `CRAFT_FONTS_DIR`, the app still runs and uses installed system fonts (including Thai fonts scanned from Windows). Setting `CRAFT_FONTS_DIR` embeds the optional OFL craft-fonts faces used for PDF export and consistent Thai typography.

### 4) ตัวอย่างการใช้งานจริง

- เปิด `book.xlsx` แล้วกด `Ctrl+1` เพื่อจัดรูปแบบตัวเลข/เส้นขอบ/การจัดวาง
- เลือกช่วงข้อมูลแล้วInsert PivotTable เพื่อสรุปยอดตามภูมิภาค/สินค้า
- ใช้ `=BAHTTEXT(C11)` แปลงจำนวนเงินเป็นตัวอักษรไทย และจัดรูปแบบวันที่ `[$-th-TH]d mmmm bbbb` เพื่อแสดงปี พ.ศ.
- ส่งออก PDF จาก `File → Export → PDF` โดยใช้ฟอนต์ไทยของเซลล์จริง

---

## Headless CLI & MCP

`gridcraft-cli` ทำงานได้โดยไม่ต้องเปิดหน้าต่าง และแชร์เอนจิน/คำสั่งชุดเดียวกับโปรแกรม Desktop

```powershell
# ประเมินสูตร (รองรับฟังก์ชันไทย)
.\gridcraft-cli.exe eval "=BAHTTEXT(1234)"
.\gridcraft-cli.exe eval "=ROUNDBAHTUP(1234.56)"
.\gridcraft-cli.exe eval --region th-TH "=TEXT(46309,\"[$-th-TH]d mmmm bbbb\")"

# ตรวจสอบสูตรและ round-trip fidelity ของไฟล์/โฟลเดอร์
.\gridcraft-cli.exe check book.xlsx

# ตรวจสอบว่าเครื่องนี้กักกันโปรเซสได้จริงหรือไม่
.\gridcraft-cli.exe sandbox-check

# อ่าน/แปลงโมดูล VBA แบบ read-only (ไม่รัน VBA)
.\gridcraft-cli.exe vba book.xlsm
.\gridcraft-cli.exe vba book.xlsm --module Module1 --convert python

# เอนจิน DAX Data Model
.\gridcraft-cli.exe dax --help

# เปิด MCP Server แบบ headless
.\gridcraft-cli.exe mcp --headless
```

MCP Server มีเครื่องมือเช่น `read_range`, `write_range`, `set_cell`, `evaluate_formula`, `format_range`, `insert_chart`, `create_table`, `sort_range`, `filter` และ `execute_command` ซึ่งเข้าถึงทุกคำสั่งของ GridCraft ดูรายละเอียดเพิ่มเติมที่ [`docs/cli.md`](docs/cli.md), [`docs/mcp.md`](docs/mcp.md) และ [`docs/control-protocol.md`](docs/control-protocol.md)

---

## Architecture — 23 Crates

GridCraft เป็น Cargo workspace แบบ engine-first ที่บังคับชั้น dependency ด้วย `cargo xtask layers` (ห้าม crate ชั้นล่างพึ่ง egui/winit/rfd) แยก frontend `ui-egui` ออกจากเอนจินเพื่อให้เปลี่ยน UI ได้โดยไม่แตะเอนจิน

| Layer | Crates | หน้าที่ |
|---|---|---|
| L0 | `core`, `numfmt`, `pdf`, `sandbox` | ที่อยู่/ค่า/ข้อผิดพลาด/วันที่, รูปแบบตัวเลข (รวม พ.ศ. และเลขไทย), PDF/ฟอนต์ไทย, ตัวกักกันโปรเซส |
| L1 | `formula`, `dax`, `functions`, `math` | Lexer/Parser/Printer, DAX, ฟังก์ชันワークชีต 500+ (รวม `BAHTTEXT`), สมการ/OMML |
| L2 | `model`, `calc`, `xlsx`, `vba`, `parquet`, `python` | Workbook/Sheet/Style/Chart/Pivot, dependency graph และ multi-threaded calc, XLSX/CSV/XLSB/ODS + Lossless OOXML, MS-OVBA decoder, Parquet, Python worker |
| L3 | `chart` | Chart layout และ rendering แบบไม่พึ่ง toolkit |
| L5 | `engine` | Session, คำสั่ง Ribbon, history/undo, clipboard, sort/filter, file I/O, recovery |
| L6 | `ui-egui`, `mcp`, `datasource` | UI egui, control channel, MCP server, ตัวเชื่อมข้อมูล |
| L7 | `apps/gridcraft`, `apps/gridcraft-cli`, `apps/gridcraft-web` | Desktop app, Headless CLI, Web (WASM) |
| Tooling | `xtask` | `layers`, `assets`, `i18n-report`, `parity` และงานคุณภาพ |

**23 workspace crates = 19 library crates + 3 apps + 1 xtask**

- Contributor rules และ quality gates: [`AGENTS.md`](AGENTS.md)
- Asset provenance: [`ATTRIBUTION.md`](ATTRIBUTION.md)
- Architecture เพิ่มเติม: [`docs/architecture.md`](docs/architecture.md)

### Development checks

```powershell
cargo xtask assets          # ทุก asset ต้องมีรายการใน ATTRIBUTION.md
cargo xtask layers          # ตรวจชั้น dependency ของทั้ง 23 crates
cargo xtask i18n-report     # ตรวจความครบของคำแปล (th: 1,880 keys, 0 missing)
cargo clippy -p gridcraft-ui-egui --examples -- -D warnings
cargo fmt --all -- --check
```

---

## License & Attribution

This fork is distributed under the same dual licence as the upstream project: **MIT OR Apache-2.0**, at your option.

- **Upstream project:** [storytold/gridcraft](https://github.com/storytold/gridcraft) — created by the **ArtCraft Team** and **GridCraft contributors**.
- **Upstream copyright:** Copyright (c) 2026 ArtCraft Team and the GridCraft contributors. Required notices are in [`NOTICE`](NOTICE).
- **Licence texts:** [`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).
- **Modifications in this fork:** Thai localization and typography, Buddhist-era calendar and Thai functions, desktop UI overhaul, large-file/lossless-XLSX improvements, Windows Sandbox, Python-in-cells, VBA viewer and Assistant integration.
- **Assets:** All bundled assets keep their own open licences and are listed with author, source and licence in [`ATTRIBUTION.md`](ATTRIBUTION.md). All UI icons are original clean-room vector drawings in code. Every screenshot in this README was rendered from this repository's own GridCraft build with original sample workbooks created in code. GridCraft does not bundle fonts; it uses fonts installed on the system and, optionally, the OFL faces from [`storytold/craft-fonts`](https://github.com/storytold/craft-fonts) via `CRAFT_FONTS_DIR`.
- **Trademarks:** The upstream ArtCraft/GridCraft names and brand marks belong to their respective owners. This fork identifies itself as **GridCraft — Thai Office & Desktop Edition** and does not use upstream ArtCraft banner logos in this README.

<p align="center">
  <sub>Built with Rust · Made for Thai office work and everyone who loves fast, open spreadsheets.</sub>
</p>
