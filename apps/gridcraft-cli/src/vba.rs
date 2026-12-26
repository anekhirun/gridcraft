//! `gridcraft-cli vba`: read-only VBA module listing, source decode and best-effort conversion.
//!
//! Everything is decoded from `xl/vbaProject.bin` through `gridcraft_engine::macros::vba`; the
//! workbook is never modified and VBA is never executed. The project bytes stay intact for the
//! next save.

use gridcraft_engine::macros::vba::{self, ConvertTarget};

use crate::args::VbaArgs;
use crate::error::CliError;
use crate::{Io, errln, outln};

pub(crate) fn run(a: &VbaArgs, io: &mut Io) -> Result<(), CliError> {
    let session = crate::commands::open(io, &a.file, None)?;
    let wb = session.doc().map_err(CliError::engine)?.wb.clone();
    let target = a.convert.as_deref();
    if let Some(target) = target {
        let Some(module_name) = a.module.as_deref() else {
            return Err(CliError::Engine("`--convert` needs `--module NAME`".into()));
        };
        let target = ConvertTarget::parse(target).ok_or_else(|| CliError::Engine(format!("unknown conversion target `{target}`")))?;
        let module = vba::module(&wb, module_name)
            .map_err(CliError::Engine)?
            .ok_or_else(|| CliError::Engine(format!("There is no VBA module called '{module_name}'.")))?;
        let conversion = vba::convert_named(&module.source, target, &module.name);
        if a.json {
            let v = serde_json::json!({
                "module": {
                    "name": module.name,
                    "stream": module.stream_name,
                    "kind": module.kind.as_str(),
                    "sourceBytes": module.source_bytes(),
                    "sourceLines": module.source_lines(),
                },
                "target": target.as_str(),
                "warning": vba::BEST_EFFORT_WARNING,
                "warnings": conversion.warnings,
                "code": conversion.code,
            });
            outln!(io, "{}", crate::commands::pretty(&v));
        } else {
            errln!(io, "Warning: {}", vba::BEST_EFFORT_WARNING);
            for warning in &conversion.warnings {
                errln!(io, "Warning: {warning}");
            }
            outln!(io, "{}", conversion.code.trim_end());
        }
        return Ok(());
    }

    if let Some(module_name) = a.module.as_deref() {
        let module = vba::module(&wb, module_name)
            .map_err(CliError::Engine)?
            .ok_or_else(|| CliError::Engine(format!("There is no VBA module called '{module_name}'.")))?;
        if a.json {
            let v = serde_json::json!({
                "module": {
                    "name": module.name,
                    "stream": module.stream_name,
                    "kind": module.kind.as_str(),
                    "offset": module.offset,
                    "sourceBytes": module.source_bytes(),
                    "sourceLines": module.source_lines(),
                },
                "sha256": vba::project_sha256(&wb),
                "source": module.source,
            });
            outln!(io, "{}", crate::commands::pretty(&v));
        } else {
            outln!(io, "{}", module.source.trim_end());
        }
        return Ok(());
    }

    if a.json {
        outln!(io, "{}", crate::commands::pretty(&vba::modules_json(&wb).map_err(CliError::Engine)?));
    } else {
        let project = vba::project(&wb).map_err(CliError::Engine)?;
        outln!(
            io,
            "{}: VBA project {} (code page {}, sha256 {})",
            a.file.display(),
            project.name,
            project.code_page,
            vba::project_sha256(&wb).unwrap_or_default()
        );
        for m in &project.modules {
            outln!(io, "  {:<14} {} ({} bytes, {} lines, {} offset)", m.kind.as_str(), m.name, m.source_bytes(), m.source_lines(), m.offset);
        }
    }
    Ok(())
}
