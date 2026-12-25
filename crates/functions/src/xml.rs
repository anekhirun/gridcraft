//! `FILTERXML`: read XML text and a bounded XPath subset without any network access.
//!
//! The reader is deliberately small and self-contained: it accepts elements, attributes, text,
//! CDATA, comments and processing instructions, decodes the five predefined entities and numeric
//! character references, and rejects `<!DOCTYPE`/`<!ENTITY` declarations so no external entity
//! can ever be resolved. The XPath subset supports child and descendant steps (`/`, `//`),
//! wildcards, element and attribute names, positional predicates `[n]`, attribute existence and
//! equality predicates `[@a='x']`, and `@attr` results. Anything outside that subset returns
//! `#VALUE!`, matching Excel's nonsensical/unsupported XPath behaviour.

use gridcraft_core::{Array, CellError, DateSystem, Region, Value, parse::parse_input_in};

use crate::util::{MAX_CELLS, R, text};
use crate::{Arg, Ctx};

const MAX_XML_BYTES: usize = 1_048_576;
const MAX_XPATH_BYTES: usize = 4_096;
const MAX_DEPTH: usize = 128;
const MAX_NODES: usize = 50_000;
const MAX_ATTRS: usize = 1_024;

#[derive(Clone, Debug)]
struct Node {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
    /// Direct text content (CDATA included), entity-decoded.
    text: String,
}

impl Node {
    fn new(name: String) -> Self {
        Self { name, attrs: Vec::new(), children: Vec::new(), text: String::new() }
    }

    fn local_name(&self) -> &str {
        local_name(&self.name)
    }

    fn attr(&self, name: &str) -> Option<&str> {
        let want = local_name(name);
        self.attrs
            .iter()
            .find(|(key, _)| local_name(key) == want && !key.eq_ignore_ascii_case("xmlns") && !key.starts_with("xmlns:"))
            .map(|(_, value)| value.as_str())
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

// ---------------------------------------------------------------- XML reader

struct Xml<'a> {
    text: &'a str,
    pos: usize,
    nodes: usize,
}

impl<'a> Xml<'a> {
    fn new(text: &'a str) -> Result<Self, CellError> {
        if text.len() > MAX_XML_BYTES || text.trim().is_empty() {
            return Err(CellError::Value);
        }
        let upper = text.to_ascii_uppercase();
        if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
            return Err(CellError::Value);
        }
        Ok(Self { text, pos: 0, nodes: 0 })
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += self.peek().map_or(1, char::len_utf8);
        }
    }

    fn expect(&mut self, ch: char) -> Result<(), CellError> {
        if self.bump() == Some(ch) { Ok(()) } else { Err(CellError::Value) }
    }

    /// Skips whitespace, comments and processing instructions in the prolog/epilog.
    fn skip_misc(&mut self) -> Result<(), CellError> {
        loop {
            self.skip_ws();
            if self.starts_with("<!--") {
                self.skip_comment()?;
            } else if self.starts_with("<?") {
                self.skip_pi()?;
            } else if self.starts_with("<!") {
                return Err(CellError::Value);
            } else {
                return Ok(());
            }
        }
    }

    fn skip_comment(&mut self) -> Result<(), CellError> {
        self.pos += "<!--".len();
        match self.rest().find("-->") {
            Some(offset) => {
                self.pos += offset + "-->".len();
                Ok(())
            }
            None => Err(CellError::Value),
        }
    }

    fn skip_pi(&mut self) -> Result<(), CellError> {
        self.pos += "<?".len();
        match self.rest().find("?>") {
            Some(offset) => {
                self.pos += offset + "?>".len();
                Ok(())
            }
            None => Err(CellError::Value),
        }
    }

    fn parse_document(&mut self) -> Result<Node, CellError> {
        if self.starts_with("\u{FEFF}") {
            self.pos += '\u{FEFF}'.len_utf8();
        }
        self.skip_misc()?;
        if !self.starts_with("<") || self.starts_with("</") {
            return Err(CellError::Value);
        }
        let root = self.parse_element(0)?;
        self.skip_misc()?;
        if self.pos != self.text.len() {
            return Err(CellError::Value);
        }
        Ok(root)
    }

    fn parse_name(&mut self) -> Result<String, CellError> {
        let start = self.pos;
        let Some(first) = self.peek() else { return Err(CellError::Value) };
        if !(first.is_alphabetic() || matches!(first, '_' | ':') || !first.is_ascii()) {
            return Err(CellError::Value);
        }
        self.bump();
        while let Some(ch) = self.peek() {
            if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') || !ch.is_ascii() {
                self.bump();
            } else {
                break;
            }
        }
        Ok(self.text[start..self.pos].to_owned())
    }

    fn parse_element(&mut self, depth: usize) -> Result<Node, CellError> {
        if depth > MAX_DEPTH {
            return Err(CellError::Value);
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(CellError::Value);
        }
        self.expect('<')?;
        let name = self.parse_name()?;
        let mut node = Node::new(name.clone());
        loop {
            let before_ws = self.pos;
            self.skip_ws();
            if self.starts_with("/>") {
                self.pos += 2;
                return Ok(node);
            }
            if self.starts_with(">") {
                self.pos += 1;
                break;
            }
            if self.pos == before_ws {
                return Err(CellError::Value);
            }
            if node.attrs.len() >= MAX_ATTRS {
                return Err(CellError::Value);
            }
            let attr_name = self.parse_name()?;
            self.skip_ws();
            self.expect('=')?;
            self.skip_ws();
            let quote = self.bump().ok_or(CellError::Value)?;
            if quote != '"' && quote != '\'' {
                return Err(CellError::Value);
            }
            let start = self.pos;
            loop {
                match self.peek() {
                    Some(ch) if ch == quote => break,
                    Some('<') | None => return Err(CellError::Value),
                    Some(_) => {
                        self.bump();
                    }
                }
            }
            let raw = &self.text[start..self.pos];
            self.pos += quote.len_utf8();
            let value = decode_entities(raw)?;
            if node.attrs.iter().any(|(key, _)| key == &attr_name) {
                return Err(CellError::Value);
            }
            node.attrs.push((attr_name, value));
        }
        // Content until the matching close tag.
        loop {
            if self.pos >= self.text.len() {
                return Err(CellError::Value);
            }
            if self.starts_with("</") {
                self.pos += 2;
                let close = self.parse_name()?;
                self.skip_ws();
                self.expect('>')?;
                if close != name {
                    return Err(CellError::Value);
                }
                return Ok(node);
            }
            if self.starts_with("<!--") {
                self.skip_comment()?;
            } else if self.starts_with("<![CDATA[") {
                self.pos += "<![CDATA[".len();
                let Some(offset) = self.rest().find("]]>") else { return Err(CellError::Value) };
                let cdata = &self.text[self.pos..self.pos + offset];
                node.text.push_str(cdata);
                self.pos += offset + "]]>".len();
            } else if self.starts_with("<?") {
                self.skip_pi()?;
            } else if self.starts_with("<!") {
                return Err(CellError::Value);
            } else if self.starts_with("<") {
                let child = self.parse_element(depth + 1)?;
                node.children.push(child);
            } else {
                let start = self.pos;
                while let Some(ch) = self.peek() {
                    if ch == '<' {
                        break;
                    }
                    self.bump();
                }
                let decoded = decode_entities(&self.text[start..self.pos])?;
                node.text.push_str(&decoded);
            }
        }
    }
}

fn decode_entities(raw: &str) -> Result<String, CellError> {
    if !raw.contains('&') {
        return Ok(raw.to_owned());
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').ok_or(CellError::Value)?;
        if end == 0 || end > 16 {
            return Err(CellError::Value);
        }
        let entity = &after[..end];
        if entity.chars().any(|c| c.is_whitespace() || c == '&' || c == '<') {
            return Err(CellError::Value);
        }
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            other => decode_char_ref(other)?,
        };
        out.push(decoded);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn decode_char_ref(entity: &str) -> Result<char, CellError> {
    let digits = entity.strip_prefix('#').ok_or(CellError::Value)?;
    let code = if let Some(hex) = digits.strip_prefix(['x', 'X']) {
        if hex.is_empty() || hex.len() > 6 {
            return Err(CellError::Value);
        }
        u32::from_str_radix(hex, 16).map_err(|_| CellError::Value)?
    } else {
        if digits.is_empty() || digits.len() > 8 {
            return Err(CellError::Value);
        }
        digits.parse::<u32>().map_err(|_| CellError::Value)?
    };
    // Reject NUL and most C0 controls; keep tab, LF and CR as XML does.
    if code == 0 || (code < 0x20 && !matches!(code, 0x09 | 0x0A | 0x0D)) || matches!(code, 0xFFFE | 0xFFFF) {
        return Err(CellError::Value);
    }
    char::from_u32(code).ok_or(CellError::Value)
}

// ---------------------------------------------------------------- XPath subset

#[derive(Clone, Debug, PartialEq, Eq)]
enum Test {
    Name(String),
    Wildcard,
    Attribute(String),
    SelfNode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Predicate {
    Position(usize),
    AttrExists(String),
    AttrEquals(String, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    descendant: bool,
    test: Test,
    predicates: Vec<Predicate>,
}

fn parse_xpath(xpath: &str) -> Result<Vec<Step>, CellError> {
    let xpath = xpath.trim();
    if xpath.is_empty() || xpath.len() > MAX_XPATH_BYTES {
        return Err(CellError::Value);
    }
    let bytes = xpath.as_bytes();
    let mut i = 0usize;
    let mut descendant = false;
    if xpath.starts_with("//") {
        descendant = true;
        i = 2;
    } else if xpath.starts_with('/') {
        i = 1;
    }
    if i >= bytes.len() {
        return Err(CellError::Value);
    }
    let mut steps = Vec::new();
    loop {
        skip_xpath_ws(xpath, &mut i);
        if i >= bytes.len() {
            return Err(CellError::Value);
        }
        let step = parse_step(xpath, &mut i, descendant)?;
        let is_attr = matches!(step.test, Test::Attribute(_));
        steps.push(step);
        skip_xpath_ws(xpath, &mut i);
        if i >= bytes.len() {
            break;
        }
        if xpath[i..].starts_with("//") {
            descendant = true;
            i += 2;
        } else if xpath[i..].starts_with('/') {
            descendant = false;
            i += 1;
        } else {
            return Err(CellError::Value);
        }
        if is_attr {
            return Err(CellError::Value);
        }
    }
    Ok(steps)
}

fn skip_xpath_ws(xpath: &str, i: &mut usize) {
    while let Some(ch) = xpath[*i..].chars().next() {
        if ch.is_whitespace() {
            *i += ch.len_utf8();
        } else {
            break;
        }
    }
}

fn parse_step(xpath: &str, i: &mut usize, descendant: bool) -> Result<Step, CellError> {
    let rest = &xpath[*i..];
    let test = if let Some(after) = rest.strip_prefix('@') {
        let name = read_xpath_name(after)?;
        *i += 1 + name.len();
        Test::Attribute(strip_prefix(&name)?)
    } else if let Some(after) = rest.strip_prefix('*') {
        // A wildcard must be a complete node test (followed by a delimiter).
        let next = after.chars().next();
        if next.is_some_and(|c| !matches!(c, '/' | '[' | ']' | ' ' | '\t' | '\r' | '\n')) {
            return Err(CellError::Value);
        }
        *i += 1;
        Test::Wildcard
    } else if let Some(after) = rest.strip_prefix('.') {
        let next = after.chars().next();
        if next.is_some_and(|c| !matches!(c, '/' | '[' | ']' | ' ' | '\t' | '\r' | '\n')) {
            return Err(CellError::Value);
        }
        *i += 1;
        Test::SelfNode
    } else {
        let name = read_xpath_name(rest)?;
        if name.is_empty() {
            return Err(CellError::Value);
        }
        *i += name.len();
        Test::Name(strip_prefix(&name)?)
    };
    let mut predicates = Vec::new();
    loop {
        skip_xpath_ws(xpath, i);
        if !xpath[*i..].starts_with('[') {
            break;
        }
        *i += 1;
        let start = *i;
        let mut quote: Option<char> = None;
        let mut end = None;
        while *i < xpath.len() {
            let ch = xpath[*i..].chars().next().ok_or(CellError::Value)?;
            *i += ch.len_utf8();
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) => {}
                None if ch == '\'' || ch == '"' => quote = Some(ch),
                None if ch == ']' => {
                    end = Some(*i - 1);
                    break;
                }
                None => {}
            }
        }
        let end = end.ok_or(CellError::Value)?;
        if quote.is_some() {
            return Err(CellError::Value);
        }
        predicates.push(parse_predicate(&xpath[start..end])?);
        if predicates.len() > 16 {
            return Err(CellError::Value);
        }
    }
    Ok(Step { descendant, test, predicates })
}

/// Rejects namespace prefixes in the XPath; default namespaces are ignored on the XML side.
fn strip_prefix(name: &str) -> Result<String, CellError> {
    if name.contains(':') { Err(CellError::Value) } else { Ok(name.to_owned()) }
}

fn read_xpath_name(s: &str) -> Result<String, CellError> {
    let mut end = 0;
    for (idx, ch) in s.char_indices() {
        if ch.is_whitespace() || matches!(ch, '/' | '[' | ']' | '@' | '=' | '\'' | '"' | '|' | '(' | ')' | '*') {
            break;
        }
        end = idx + ch.len_utf8();
    }
    Ok(s[..end].to_owned())
}

fn parse_predicate(text: &str) -> Result<Predicate, CellError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CellError::Value);
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let position = text.parse::<usize>().map_err(|_| CellError::Value)?;
        if position == 0 {
            return Err(CellError::Value);
        }
        return Ok(Predicate::Position(position));
    }
    let Some(after_at) = text.strip_prefix('@') else { return Err(CellError::Value) };
    let after_at = after_at.trim_start();
    let name = read_xpath_name(after_at)?;
    if name.is_empty() {
        return Err(CellError::Value);
    }
    let rest = after_at[name.len()..].trim();
    if rest.is_empty() {
        return Ok(Predicate::AttrExists(name.to_owned()));
    }
    let Some(rhs) = rest.strip_prefix('=') else { return Err(CellError::Value) };
    let rhs = rhs.trim();
    let mut chars = rhs.chars();
    let quote = chars.next().filter(|c| *c == '\'' || *c == '"').ok_or(CellError::Value)?;
    if !rhs.ends_with(quote) || rhs.len() < 2 {
        return Err(CellError::Value);
    }
    let value = &rhs[1..rhs.len() - 1];
    if value.contains(quote) {
        return Err(CellError::Value);
    }
    Ok(Predicate::AttrEquals(name.to_owned(), value.to_owned()))
}

#[derive(Clone, Copy)]
enum Selected<'a> {
    Element(&'a Node),
    Attribute(&'a str),
}

fn matches_test(node: &Node, test: &Test) -> bool {
    match test {
        Test::Name(name) => node.local_name() == name,
        Test::Wildcard => true,
        Test::SelfNode | Test::Attribute(_) => false,
    }
}

fn passes(node: &Node, predicates: &[Predicate], position: usize) -> bool {
    predicates.iter().all(|predicate| match predicate {
        Predicate::Position(n) => *n == position,
        Predicate::AttrExists(name) => node.attr(name).is_some(),
        Predicate::AttrEquals(name, expected) => node.attr(name) == Some(expected.as_str()),
    })
}

fn collect_subtree<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for child in &node.children {
        collect_subtree(child, out);
    }
}

fn apply_children<'a>(context: &[&'a Node], step: &Step, out: &mut Vec<Selected<'a>>) {
    for parent in context {
        let candidates: Vec<&'a Node> = parent.children.iter().filter(|child| matches_test(child, &step.test)).collect();
        for (idx, child) in candidates.into_iter().enumerate() {
            if passes(child, &step.predicates, idx + 1) {
                out.push(Selected::Element(child));
            }
        }
    }
}

fn apply_descendant<'a>(context: &[&'a Node], step: &Step, out: &mut Vec<Selected<'a>>) {
    for start in context {
        let mut nodes = Vec::new();
        collect_subtree(start, &mut nodes);
        for parent in nodes {
            let candidates: Vec<&'a Node> = parent.children.iter().filter(|child| matches_test(child, &step.test)).collect();
            for (idx, child) in candidates.into_iter().enumerate() {
                if passes(child, &step.predicates, idx + 1) {
                    out.push(Selected::Element(child));
                }
            }
        }
    }
}

fn select<'a>(root: &'a Node, steps: &[Step]) -> Result<Vec<Selected<'a>>, CellError> {
    let mut context: Vec<&Node> = vec![root];
    let mut first = true;
    for step in steps {
        let mut next = Vec::new();
        if let Test::SelfNode = step.test {
            for node in context {
                if step.predicates.is_empty() || passes(node, &step.predicates, 1) {
                    next.push(Selected::Element(node));
                }
            }
        } else if let Test::Attribute(name) = &step.test {
            for node in context {
                if let Some(value) = node.attr(name) {
                    next.push(Selected::Attribute(value));
                }
            }
        } else if first && step.descendant {
            // `//v` also matches the root element itself, as the sole child of the document node.
            let candidates: Vec<&'a Node> = if matches_test(root, &step.test) { vec![root] } else { Vec::new() };
            for (idx, child) in candidates.into_iter().enumerate() {
                if passes(child, &step.predicates, idx + 1) {
                    next.push(Selected::Element(child));
                }
            }
            apply_descendant(&[root], step, &mut next);
        } else if step.descendant {
            apply_descendant(&context, step, &mut next);
        } else if first {
            // Child step from the document node: the root element is the only child.
            let candidates: Vec<&'a Node> = if matches_test(root, &step.test) { vec![root] } else { Vec::new() };
            for (idx, child) in candidates.into_iter().enumerate() {
                if passes(child, &step.predicates, idx + 1) {
                    next.push(Selected::Element(child));
                }
            }
        } else {
            apply_children(&context, step, &mut next);
        }
        // Attribute selections are final; return them directly.
        if next.iter().any(|selected| matches!(selected, Selected::Attribute(_))) {
            return Ok(next);
        }
        context = next
            .iter()
            .filter_map(|selected| match selected {
                Selected::Element(node) => Some(*node),
                Selected::Attribute(_) => None,
            })
            .collect();
        first = false;
        if context.is_empty() {
            return Ok(Vec::new());
        }
    }
    Ok(context.into_iter().map(Selected::Element).collect())
}

fn convert(text: &str, sys: DateSystem, region: &Region) -> Result<Value, CellError> {
    if text.trim().is_empty() {
        return Err(CellError::Value);
    }
    Ok(parse_input_in(text, sys, region).value)
}

/// `FILTERXML(xml, xpath)`.
pub(crate) fn filterxml(args: &[Arg], ctx: &mut dyn Ctx) -> R<Value> {
    let xml = text(args, 0)?;
    let xpath = text(args, 1)?;
    let steps = parse_xpath(&xpath)?;
    let mut reader = Xml::new(&xml)?;
    let root = reader.parse_document()?;
    let selected = select(&root, &steps)?;
    let mut values = Vec::with_capacity(selected.len());
    for item in selected {
        let raw = match item {
            Selected::Element(node) => {
                if !node.children.is_empty() {
                    return Err(CellError::Value);
                }
                node.text.clone()
            }
            Selected::Attribute(value) => value.to_owned(),
        };
        values.push(convert(&raw, ctx.date_system(), ctx.region())?);
    }
    if values.is_empty() {
        return Err(CellError::Value);
    }
    if values.len() > MAX_CELLS {
        return Err(CellError::Value);
    }
    if values.len() == 1 {
        return values.pop().ok_or(CellError::Value);
    }
    let rows = values.len();
    Array::new(rows, 1, values).map(Value::from).ok_or(CellError::Value)
}

#[cfg(test)]
mod tests {
    use gridcraft_core::Value;

    use crate::util::testutil::*;

    #[test]
    fn paths_attributes_and_predicates() {
        is_text(ev("FILTERXML", vec![t("<r><v>abc</v></r>"), t("//v")]), "abc");
        let two = ev("FILTERXML", vec![t("<r><v>7</v><v>9</v></r>"), t("//v")]);
        assert_eq!(rows_of(&two), vec![vec![nv(7.0)], vec![nv(9.0)]]);
        close(ev("FILTERXML", vec![t("<r><v>7</v><v>9</v></r>"), t("//v[2]")]), 9.0);
        close(ev("FILTERXML", vec![t("<r><v a='5'/></r>"), t("//v/@a")]), 5.0);
        is_text(ev("FILTERXML", vec![t("<r><v a='5'>x</v><v a='6'>y</v></r>"), t("//v[@a='6']")]), "y");
        close(ev("FILTERXML", vec![t("<r><a><b>4</b></a></r>"), t("/r/a/b")]), 4.0);
        is_text(ev("FILTERXML", vec![t("<r xmlns='urn:x'><v>one</v></r>"), t("//v")]), "one");
        is_text(ev("FILTERXML", vec![t("<r>&amp;lt;</r>"), t("/r")]), "&lt;");
        is_text(ev("FILTERXML", vec![t("<r>&#65;&#x42;</r>"), t("/r")]), "AB");
        is_text(ev("FILTERXML", vec![t("<r><v><![CDATA[a<b]]></v></r>"), t("//v")]), "a<b");
        close(ev("FILTERXML", vec![t("<r><v> 3 </v></r>"), t("//v")]), 3.0);
    }

    #[test]
    fn invalid_inputs_return_value_error() {
        let err = |xml: &str, xpath: &str| {
            let v = ev("FILTERXML", vec![t(xml), t(xpath)]);
            assert_eq!(v, Value::Error(gridcraft_core::CellError::Value), "{xml} {xpath}");
        };
        // (the helper checks the whole result value)
        err("", "//v");
        err("<r><v>1</v></r>", "");
        err("<r><v>1</v></r>", "//w");
        err("<r><v/></r>", "//v");
        err("<r><v>1</v>", "//v");
        err("<r><v>1</v></r><x/>", "//v");
        err("<r><v>1</v></r>", "count(//v)");
        err("<r><v>1</v></r>", "//v/text()");
        err("<r><v><w>1</w><w>2</w></v></r>", "//v");
        err("<!DOCTYPE r [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><r>&x;</r>", "/r");
        err("<r>&unknown;</r>", "/r");
        err("<r><v>1</v></r>", "//v[0]");
        err("<r><v>1</v></r>", "//v[");
    }

    #[test]
    fn typed_conversion_follows_region() {
        close(ev("FILTERXML", vec![t("<r><v>2026-01-02</v></r>"), t("//v")]), 46024.0);
        let german = gridcraft_core::region::find("de-DE").expect("German region");
        let sys = gridcraft_core::DateSystem::D1900;
        let parsed = gridcraft_core::parse::parse_input_in("1,5", sys, german);
        assert_eq!(parsed.value, Value::Number(1.5));
    }
}
