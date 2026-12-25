//! `gridcraft-cli dax`: format, parse, bind, eval, pivot and Data Model measure commands.

use std::io::{Cursor, Read, Write};
use std::path::Path;

use gridcraft_dax::model::DataModel;
use gridcraft_dax::{
    Binder, Evaluator, Expr, ModelMeasure, Query, TableValue, TokenKind, parse_expression, parse_query, pivot_cross, pivot_fields, print_expression,
    print_query, read_measures, tokenize, write_measures,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::args::{DaxAction, DaxArgs, DaxBindArgs, DaxEvalArgs, DaxMeasuresArgs, DaxPivotArgs, DaxTextArgs};
use crate::error::CliError;
use crate::{Io, outln};

/// Runs the `dax` subcommand named by `args`.
pub(crate) fn run(args: &DaxArgs, io: &mut Io) -> Result<(), CliError> {
    match &args.action {
        DaxAction::Format(a) => format(a, io),
        DaxAction::Parse(a) => parse(a, io),
        DaxAction::Bind(a) => bind(a, io),
        DaxAction::Eval(a) => eval(a, io),
        DaxAction::Pivot(a) => pivot(a, io),
        DaxAction::Measures(a) => measures(a, io),
    }
}

fn err(message: impl Into<String>) -> CliError {
    CliError::Engine(message.into())
}

fn read_text_bounded(path: &Path) -> Result<String, CliError> {
    std::fs::read_to_string(path).map_err(|source| CliError::File { path: path.to_path_buf(), source })
}

fn read_stdin() -> Result<String, CliError> {
    let mut text = String::new();
    std::io::stdin().lock().read_to_string(&mut text).map_err(CliError::engine)?;
    Ok(text)
}

/// Reads `TEXT`, `--file PATH`, or stdin (in that order of preference). Multiple positionals
/// are joined with spaces, so an unquoted `dax format 1 + 2` works.
fn read_input(text: &[String], file: Option<&Path>) -> Result<String, CliError> {
    if let Some(path) = file {
        if !text.is_empty() {
            return Err(err("give either TEXT or --file, not both"));
        }
        return read_text_bounded(path);
    }
    if !text.is_empty() {
        return Ok(text.join(" "));
    }
    read_stdin()
}

fn load_model(path: &Path) -> Result<DataModel, CliError> {
    let json = read_text_bounded(path)?;
    let mut model: DataModel = serde_json::from_str(&json).map_err(|e| err(format!("invalid model JSON: {e}")))?;
    model.parse_formulas().map_err(|e| err(e.to_string()))?;
    Ok(model)
}

/// Prints the canonical text of a query or an expression.
fn format(args: &DaxTextArgs, io: &mut Io) -> Result<(), CliError> {
    let text = read_input(&args.text, args.file.as_deref())?;
    match parse_any(&text)? {
        Parsed::Query(query) => outln!(io, "{}", print_query(&query)),
        Parsed::Expression(expr) => outln!(io, "{}", print_expression(&expr)),
    }
    Ok(())
}

/// Prints the syntax tree of a query or an expression.
fn parse(args: &DaxTextArgs, io: &mut Io) -> Result<(), CliError> {
    let text = read_input(&args.text, args.file.as_deref())?;
    match parse_any(&text)? {
        Parsed::Query(query) => outln!(io, "{query:#?}"),
        Parsed::Expression(expr) => outln!(io, "{expr:#?}"),
    }
    Ok(())
}

/// Binds a formula or a model measure against a JSON data model.
fn bind(args: &DaxBindArgs, io: &mut Io) -> Result<(), CliError> {
    let model = load_model(&args.model)?;
    let binder = Binder::new(&model);
    if let Some(name) = &args.measure {
        if !args.formula.is_empty() || args.file.is_some() {
            return Err(err("give --measure or a formula, not both"));
        }
        let bound = binder.bind_measure(name).map_err(|e| err(e.to_string()))?;
        outln!(io, "{bound:#?}");
        let dependencies: Vec<&str> = bound.dependencies.iter().map(String::as_str).collect();
        outln!(io, "dependencies: {}", dependencies.join(", "));
        return Ok(());
    }
    let text = read_input(&args.formula, args.file.as_deref())?;
    let expr = parse_expression(&text).map_err(|e| err(e.to_string()))?;
    let bound = binder.bind_expression(&expr).map_err(|e| err(e.to_string()))?;
    outln!(io, "{bound:#?}");
    Ok(())
}

/// Evaluates a formula or measure against a JSON data model.
fn eval(args: &DaxEvalArgs, io: &mut Io) -> Result<(), CliError> {
    let model = load_model(&args.model)?;
    let evaluator = Evaluator::new(&model).map_err(|e| err(e.to_string()))?;
    if let Some(name) = &args.measure {
        if args.file.is_some() || !args.formula.is_empty() {
            return Err(err("dax eval takes either --measure or a formula, not both"));
        }
        if args.table {
            return Err(err("dax eval --measure returns a scalar; drop --table"));
        }
        let value = evaluator.evaluate_measure(name, Default::default()).map_err(|e| err(e.to_string()))?;
        outln!(io, "{}", scalar_json(&value)?);
        return Ok(());
    }
    let text = read_input(&args.formula, args.file.as_deref())?;
    let expr = parse_expression(&text).map_err(|e| err(e.to_string()))?;
    let bound = Binder::new(&model).bind_expression(&expr).map_err(|e| err(e.to_string()))?;
    if args.table {
        let table = evaluator.evaluate_table(&bound).map_err(|e| err(e.to_string()))?;
        let columns: Vec<&str> = table.columns.iter().map(|column| column.name.as_str()).collect();
        let rows = table_rows_json(&table)?;
        outln!(io, "{}", serde_json::json!({"columns": columns, "rows": rows}));
    } else {
        let value = evaluator.evaluate(&bound).map_err(|e| err(e.to_string()))?;
        outln!(io, "{}", scalar_json(&value)?);
    }
    Ok(())
}

/// Groups a model by row fields and evaluates a measure per group.
fn pivot(args: &DaxPivotArgs, io: &mut Io) -> Result<(), CliError> {
    let model = load_model(&args.model)?;
    let fields = pivot_fields(&model, &split_fields(&args.rows)).map_err(|e| err(e.to_string()))?;
    let column_fields = match &args.columns {
        Some(columns) => pivot_fields(&model, &split_fields(columns)).map_err(|e| err(e.to_string()))?,
        None => Vec::new(),
    };
    let table = pivot_cross(&model, &args.measure, &fields, &column_fields).map_err(|e| err(e.to_string()))?;
    let columns: Vec<&str> = table.columns.iter().map(|column| column.name.as_str()).collect();
    let rows = table_rows_json(&table)?;
    outln!(io, "{}", serde_json::json!({"columns": columns, "rows": rows}));
    Ok(())
}

/// Splits a `--rows`/`--columns` list on commas that separate fields, respecting quoted and
/// bracketed DAX references and comments.
fn split_fields(list: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let Ok(tokens) = tokenize(list) else {
        push_field(&mut fields, list);
        return fields;
    };
    let mut start = 0usize;
    for token in tokens {
        if token.kind == TokenKind::Comma {
            push_field(&mut fields, &list[start..token.span.start]);
            start = token.span.end;
        }
    }
    push_field(&mut fields, &list[start..]);
    fields
}

fn push_field(fields: &mut Vec<String>, field: &str) {
    let field = field.trim();
    if !field.is_empty() {
        fields.push(field.to_string());
    }
}

/// Reads or rewrites Data Model measures in the model part inside an `.xlsx` package.
fn measures(args: &DaxMeasuresArgs, io: &mut Io) -> Result<(), CliError> {
    if args.out.is_some() && args.write.is_none() {
        return Err(err("dax measures --out needs --write"));
    }
    let bytes = std::fs::read(&args.file).map_err(|source| CliError::File { path: args.file.clone(), source })?;
    let entry_name = model_entry_name(&bytes)?;
    let item_data = read_zip_entry(&bytes, &entry_name)?;
    let current = read_measures(&item_data).map_err(|e| err(e.to_string()))?;
    let Some(write_path) = &args.write else {
        outln!(io, "{}", serde_json::to_string_pretty(&current).map_err(|e| err(e.to_string()))?);
        return Ok(());
    };
    let out = args.out.as_ref().ok_or_else(|| err("dax measures --write needs --out PATH"))?;
    let json = read_text_bounded(write_path)?;
    let measures: Vec<ModelMeasure> = serde_json::from_str(&json).map_err(|e| err(format!("invalid measures JSON: {e}")))?;
    let updated = write_measures(&item_data, &measures).map_err(|e| err(e.to_string()))?;
    let package = replace_zip_entry(&bytes, &entry_name, &updated)?;
    write_atomically(out, &package)?;
    outln!(io, "{}", serde_json::to_string_pretty(&measures).map_err(|e| err(e.to_string()))?);
    Ok(())
}

/// Finds the Data Model part in a package. The standard location is `xl/model/item.data`;
/// any other retained model part is accepted as a fallback.
fn model_entry_name(bytes: &[u8]) -> Result<String, CliError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| err(format!("can't read workbook: {e}")))?;
    let mut fallback = None;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| err(format!("can't read workbook: {e}")))?;
        let name = entry.name().map_err(|e| err(format!("can't read workbook: {e}")))?.into_owned();
        if name == "xl/model/item.data" {
            return Ok(name);
        }
        if name.ends_with("/item.data") || (name.ends_with(".data") && name.contains("/model/")) {
            fallback = Some(name);
        }
    }
    fallback.ok_or_else(|| err("the workbook declares no Data Model part"))
}

fn read_zip_entry(bytes: &[u8], name: &str) -> Result<Vec<u8>, CliError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|e| err(format!("can't read workbook: {e}")))?;
    let mut entry = archive.by_name(name).map_err(|e| err(format!("can't read {name}: {e}")))?;
    let mut out = Vec::new();
    entry.read_to_end(&mut out).map_err(|e| err(format!("can't read {name}: {e}")))?;
    Ok(out)
}

/// Rebuilds a package with one entry replaced, keeping every other entry as it was.
fn replace_zip_entry(bytes: &[u8], name: &str, content: &[u8]) -> Result<Vec<u8>, CliError> {
    let mut source = ZipArchive::new(Cursor::new(bytes)).map_err(|e| err(format!("can't read workbook: {e}")))?;
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for i in 0..source.len() {
        let mut entry = source.by_index(i).map_err(|e| err(format!("can't read workbook: {e}")))?;
        let entry_name = entry.name().map_err(|e| err(format!("can't read workbook: {e}")))?.into_owned();
        if entry_name == name {
            writer.start_file(entry_name, options).map_err(|e| err(e.to_string()))?;
            writer.write_all(content).map_err(|e| err(e.to_string()))?;
        } else if entry.is_dir() {
            writer.add_directory(entry_name, options).map_err(|e| err(e.to_string()))?;
        } else {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|e| err(e.to_string()))?;
            writer.start_file(entry_name, options).map_err(|e| err(e.to_string()))?;
            writer.write_all(&data).map_err(|e| err(e.to_string()))?;
        }
    }
    writer.finish().map(|cursor| cursor.into_inner()).map_err(|e| err(e.to_string()))
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    let file_name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| err("output path has no file name"))?;
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&temp, bytes).map_err(|source| CliError::File { path: temp.clone(), source })?;
    if path.exists() {
        std::fs::remove_file(path).map_err(|source| CliError::File { path: path.to_path_buf(), source })?;
    }
    std::fs::rename(&temp, path).map_err(|source| {
        let _ = std::fs::remove_file(&temp);
        CliError::File { path: path.to_path_buf(), source }
    })
}

fn scalar_json(value: &gridcraft_dax::Scalar) -> Result<serde_json::Value, CliError> {
    if let gridcraft_dax::Scalar::Decimal(number) = value
        && !number.is_finite()
    {
        return Err(err(format!("result is not a finite number: {number}")));
    }
    match value {
        gridcraft_dax::Scalar::Blank => Ok(serde_json::Value::Null),
        other => serde_json::to_value(other).map_err(|error| err(format!("can't serialize result: {error}"))),
    }
}

/// Renders a result table's cells as JSON, reporting the first cell [`scalar_json`] rejects.
fn table_rows_json(table: &TableValue) -> Result<Vec<Vec<serde_json::Value>>, CliError> {
    table.rows.iter().map(|row| row.iter().map(scalar_json).collect()).collect()
}

enum Parsed {
    Query(Query),
    Expression(Expr),
}

/// Queries are tried first; a malformed `EVALUATE`/`DEFINE` reports its query error instead of
/// a misleading expression error.
fn parse_any(text: &str) -> Result<Parsed, CliError> {
    match parse_query(text) {
        Ok(query) => Ok(Parsed::Query(query)),
        Err(query_error) => {
            if text.len() > gridcraft_dax::MAX_QUERY_LEN {
                return Err(err(query_error.to_string()));
            }
            if starts_with_query_keyword(text) {
                return Err(err(query_error.to_string()));
            }
            parse_expression(text).map(Parsed::Expression).map_err(|e| err(e.to_string()))
        }
    }
}

fn starts_with_query_keyword(text: &str) -> bool {
    tokenize(text).is_ok_and(|tokens| match tokens.first().map(|token| &token.kind) {
        Some(TokenKind::Evaluate) => true,
        Some(TokenKind::Ident(word)) => word.eq_ignore_ascii_case("DEFINE"),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use crate::run;

    fn cli(args: &[&str]) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(args.iter().copied(), &mut out, &mut err);
        (code, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
    }

    #[test]
    fn format_parse_bind_eval_and_pivot_smoke() {
        let (code, out, err) = cli(&["dax", "format", "EVALUATE ROW(\"x\", 1 + 2 * 3)"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(out.trim(), "EVALUATE ROW(\"x\", 1 + 2 * 3)", "{out}");

        let (code, out, err) = cli(&["dax", "parse", "1 + 2"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Binary"), "{out}");

        let model = serde_json::json!({
            "tables": [{
                "name": "Sales",
                "columns": [
                    {"name": "Region", "data_type": "String"},
                    {"name": "Amount", "data_type": "Double"}
                ],
                "rows": [
                    ["East", 10],
                    ["West", 20],
                    ["East", 30]
                ]
            }],
            "measures": [{
                "name": "Total",
                "formula": "SUM(Sales[Amount])",
                "table": "Sales"
            }]
        });
        let dir = std::env::temp_dir();
        let path = dir.join(format!("gridcraft-dax-cli-{}.json", std::process::id()));
        std::fs::write(&path, serde_json::to_vec(&model).unwrap()).unwrap();
        let model_arg = path.display().to_string();

        let (code, out, err) = cli(&["dax", "bind", "--model", &model_arg, "--measure", "Total"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("Total"), "{out}");
        assert!(out.contains("dependencies:"), "{out}");

        let (code, out, err) = cli(&["dax", "eval", "SUM(Sales[Amount])", "--model", &model_arg]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(out.trim().parse::<f64>().ok(), Some(60.0), "{out}");

        let (code, out, err) = cli(&["dax", "eval", "--measure", "Total", "--model", &model_arg]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(out.trim().parse::<f64>().ok(), Some(60.0), "{out}");

        let (code, out, err) = cli(&["dax", "pivot", "--model", &model_arg, "--measure", "Total", "--rows", "Sales[Region]"]);
        assert_eq!(code, 0, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["rows"].as_array().map(Vec::len), Some(2), "{out}");

        let _ = std::fs::remove_file(&path);
    }
}
