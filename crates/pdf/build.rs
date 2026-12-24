use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() -> Result<(), String> {
    println!("cargo::rerun-if-env-changed=CRAFT_FONTS_DIR");
    println!("cargo::rerun-if-env-changed=CRAFT_FONTS_REQUIRED");
    let required = std::env::var_os("CRAFT_FONTS_REQUIRED").is_some();
    let dir = std::env::var_os("CRAFT_FONTS_DIR").map(PathBuf::from).or_else(fallback_fonts_dir);
    let entries = match dir {
        Some(dir) => font_entries(&dir),
        None if required => {
            Err("CRAFT_FONTS_REQUIRED=1 needs CRAFT_FONTS_DIR, or a craft-fonts checkout with fonts/noto-sans-thai/NotoSansThai.ttf".into())
        }
        None => Ok(FontSets::default()),
    };
    let sets = match entries {
        Ok(sets) => sets,
        Err(e) if required => return Err(e),
        Err(e) => {
            println!("cargo::warning=building without bundled Arabic and Thai PDF fonts: {e}");
            FontSets::default()
        }
    };
    if required && sets.arabic.is_empty() {
        return Err("CRAFT_FONTS_REQUIRED=1 but no Arabic face was found in craft-fonts".into());
    }
    if required && sets.thai.is_empty() {
        return Err("CRAFT_FONTS_REQUIRED=1 but no Thai face was found in craft-fonts (expected craft:Noto Sans Thai at fonts/noto-sans-thai/NotoSansThai.ttf)".into());
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    write_set(&out_dir.join("arabic_fonts.rs"), "ARABIC_FONTS", &sets.arabic)?;
    write_set(&out_dir.join("thai_fonts.rs"), "THAI_FONTS", &sets.thai)
}

/// A craft-fonts checkout is optional. Look for one copied into the workspace, or a sibling
/// checkout next to it (`gridcraft` and `craft-fonts` under the same parent), when
/// `CRAFT_FONTS_DIR` is unset.
fn fallback_fonts_dir() -> Option<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest.join("../..");
    let candidates = [workspace.join("craft-fonts"), workspace.join("../craft-fonts"), workspace.join("../../craft-fonts")];
    candidates
        .into_iter()
        .map(|p| p.join("fonts/manifest.txt"))
        .find(|m| m.is_file())
        .and_then(|m| m.parent().and_then(Path::parent).map(Path::to_path_buf))
}

#[derive(Default)]
struct FontSets {
    arabic: String,
    thai: String,
}

fn write_set(path: &Path, name: &str, entries: &str) -> Result<(), String> {
    std::fs::write(path, format!("pub(crate) static {name}: &[(&str, &[u8])] = &[\n{entries}];\n"))
        .map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Embed only Arabic and Thai fallback faces from the optional, separately licensed craft-fonts
/// bundle. Thai shaping follows PdfCraft's font bundle writer (storytold/pdfcraft #767, #6632).
fn font_entries(dir: &Path) -> Result<FontSets, String> {
    let root = dir.canonicalize().map_err(|e| format!("craft-fonts directory: {e}"))?;
    // Accept either the craft-fonts checkout itself or a workspace containing `craft-fonts/`.
    let root = if root.join("fonts/manifest.txt").is_file() {
        root
    } else if root.join("craft-fonts/fonts/manifest.txt").is_file() {
        root.join("craft-fonts")
    } else {
        root
    };
    let manifest = root.join("fonts/manifest.txt");
    let mut sets = FontSets::default();
    if manifest.is_file() {
        parse_manifest(&root, &manifest, &mut sets)?;
    }
    // A craft-fonts manifest without Thai still allows the documented direct fallback path
    // `craft-fonts/fonts/noto-sans-thai/NotoSansThai.ttf`.
    if sets.thai.is_empty() {
        add_direct_thai(&root, &mut sets)?;
    }
    if sets.thai.is_empty() && !manifest.is_file() {
        return Err(format!("craft-fonts manifest {} not found (expected fonts/noto-sans-thai/NotoSansThai.ttf)", manifest.display()));
    }
    Ok(sets)
}

fn parse_manifest(root: &Path, manifest: &Path, sets: &mut FontSets) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use skrifa::MetadataProvider;
    println!("cargo::rerun-if-changed={}", manifest.display());
    let text = String::from_utf8(read_font_input(manifest, 1 << 20)?).map_err(|e| e.to_string())?;
    for (line_number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<_> = line.split(" | ").map(str::trim).collect();
        let [family, style, file, scripts, _licence, licence_file, checksum, _source] = fields.as_slice() else {
            return Err(format!("malformed craft-fonts manifest line {}", line_number + 1));
        };
        let arabic = scripts.split(',').any(|script| script.trim() == "Arab");
        let thai = scripts.split(',').any(|script| script.trim() == "Thai");
        if !arabic && !thai {
            continue;
        }
        let path = root.join(file).canonicalize().map_err(|e| format!("{file}: {e}"))?;
        let licence = root.join(licence_file).canonicalize().map_err(|e| format!("{licence_file}: {e}"))?;
        if !path.starts_with(root) || !licence.starts_with(root) {
            return Err("craft-fonts paths must stay inside the checkout".into());
        }
        println!("cargo::rerun-if-changed={}", path.display());
        println!("cargo::rerun-if-changed={}", licence.display());
        let bytes = read_font_input(&path, 64 << 20)?;
        if Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect::<String>() != *checksum {
            return Err(format!("checksum mismatch for {file}"));
        }
        let font = skrifa::FontRef::from_index(&bytes, 0).map_err(|e| format!("invalid font {file}: {e}"))?;
        let name = format!("craft:{family}:{style}");
        if arabic {
            if !"العربية١٢٣".chars().all(|ch| font.charmap().map(ch).is_some()) {
                return Err(format!("{file} lacks Arabic glyphs"));
            }
            let _ = writeln!(sets.arabic, "    ({name:?}, include_bytes!({:?})),", path);
        }
        if thai {
            if !"กขค๑๒๓".chars().all(|ch| font.charmap().map(ch).is_some()) {
                return Err(format!("{file} lacks Thai glyphs"));
            }
            let _ = writeln!(sets.thai, "    ({name:?}, include_bytes!({:?})),", path);
        }
    }
    Ok(())
}

fn add_direct_thai(root: &Path, sets: &mut FontSets) -> Result<(), String> {
    use skrifa::MetadataProvider;
    let path = root.join("fonts/noto-sans-thai/NotoSansThai.ttf");
    if !path.is_file() {
        return Ok(());
    }
    let path = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if !path.starts_with(root) {
        return Err("craft-fonts paths must stay inside the checkout".into());
    }
    println!("cargo::rerun-if-changed={}", path.display());
    let bytes = read_font_input(&path, 64 << 20)?;
    let font = skrifa::FontRef::from_index(&bytes, 0).map_err(|e| format!("invalid Thai font {}: {e}", path.display()))?;
    if !"กขค๑๒๓".chars().all(|ch| font.charmap().map(ch).is_some()) {
        return Err(format!("{} lacks Thai glyphs", path.display()));
    }
    let _ = writeln!(sets.thai, "    (\"craft:Noto Sans Thai:Regular\", include_bytes!({path:?})),");
    Ok(())
}

fn read_font_input(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds the font input size limit", path.display()));
    }
    Ok(bytes)
}
