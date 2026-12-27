//! Resolves CSS custom properties, `@media`, `currentColor`, `light-dark()`,
//! and `<style>` rules in an SVG document into plain XML attributes.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use usvg::roxmltree::{Document, Node, ParsingOptions};

use crate::style::{self, Declaration, RawRule};
use crate::{PageColors, hsla_to_hex};

const MAX_NODES: usize = 100_000;
const MAX_SELECTOR_STEPS: usize = 4_000_000;
// Even a flat SVG can recurse through a long chain of sibling combinators.
const MAX_SELECTOR_HOPS: usize = 256;
const MAX_VAR_DEPTH: usize = 16;
/// Names that lead to each other several times grow without end: a value that
/// needs more replacements than this counts as unreadable.
const MAX_VAR_REPLACEMENTS: usize = 256;
const MAX_VALUE_LEN: usize = 8 * 1024;
/// Elements are walked through by recursion, which a deeper file would overflow.
const MAX_ELEMENT_DEPTH: usize = 256;

/// Resolves CSS variables, `@media`, `currentColor`, `light-dark()`, and `:root`
/// rules in `svg` for `page`, writing plain attributes and removing `<style>` and
/// `class`. Returns a message as SVG if the cascade exceeds its limits. Returns
/// `None` when nothing in `svg` needs resolving or `svg` is unreadable.
pub fn resolve(svg: &str, page: &PageColors) -> Option<String> {
    if !might_need_resolve(svg) {
        return None;
    }
    match cascade_for_fit(svg, page) {
        Ok((expanded, true)) => Some(expanded),
        Err(CascadeError::TooComplex) => Some(too_complex_svg(page)),
        _ => None,
    }
}

/// Whether elements stand deeper in each other than they can be walked through.
fn is_too_deep(doc: &Document<'_>) -> bool {
    let mut depth = 0usize;
    let mut open = vec![doc.root_element().children()];
    while let Some(children) = open.last_mut() {
        match children.next() {
            Some(child) if child.is_element() => {
                depth = depth.max(open.len());
                if depth > MAX_ELEMENT_DEPTH {
                    return true;
                }
                open.push(child.children());
            }
            Some(_) => {}
            None => {
                open.pop();
            }
        }
    }
    false
}

#[derive(Debug)]
pub(crate) enum CascadeError {
    InvalidSvg,
    TooComplex,
}

// The renderer also matches selectors in any stylesheet it receives, so passing
// through the source would start the same work again.
pub(crate) fn too_complex_svg(page: &PageColors) -> String {
    let ink = hsla_to_hex(page.ink);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="280" height="32"><text x="8" y="21" font-family="sans-serif" font-size="13" fill="{ink}">SVG drawing is too deep or complex</text></svg>"#
    )
}

/// Runs the full CSS cascade whenever `<style>`, `style=`, or any dynamic CSS
/// syntax is present. Returns the expanded SVG and whether it had dynamic rules.
pub(crate) fn cascade_for_fit(
    svg: &str,
    page: &PageColors,
) -> Result<(String, bool), CascadeError> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(svg, options).map_err(|_| CascadeError::InvalidSvg)?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err(CascadeError::InvalidSvg);
    }
    if is_too_deep(&doc) {
        return Err(CascadeError::TooComplex);
    }
    let dynamic = needs_resolve(svg, &doc);
    if dynamic || might_need_resolve(svg) {
        let expanded = resolve_document(svg, &doc, page)?;
        Ok((expanded, dynamic))
    } else {
        if doc.descendants().count() > MAX_NODES {
            return Err(CascadeError::TooComplex);
        }
        Ok((svg.to_string(), false))
    }
}

fn might_need_resolve(svg: &str) -> bool {
    contains_ascii_ignore_case(svg, "var(")
        || contains_ascii_ignore_case(svg, "@media")
        || contains_ascii_ignore_case(svg, "currentcolor")
        || contains_ascii_ignore_case(svg, "light-dark(")
        || contains_ascii_ignore_case(svg, ":root")
        || contains_ascii_ignore_case(svg, "<style")
        || contains_ascii_ignore_case(svg, ":style")
        || contains_ascii_ignore_case(svg, "style=")
}

// The renderer reads SVG numbers, not CSS units. Keep the converted
// drawing even when none of its colours has to change.
fn needs_transform_units(style: &str) -> bool {
    style.contains("transform")
        && [
            "deg",
            "rad",
            "turn",
            "px",
            "transform-box",
            "transform-origin",
            "%",
        ]
        .iter()
        .any(|unit| style.contains(unit))
}

fn needs_resolve(svg: &str, doc: &Document<'_>) -> bool {
    if contains_ascii_ignore_case(svg, "var(")
        || contains_ascii_ignore_case(svg, "@media")
        || contains_ascii_ignore_case(svg, "currentcolor")
        || contains_ascii_ignore_case(svg, "light-dark(")
        || contains_ascii_ignore_case(svg, ":root")
    {
        return true;
    }

    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        if is_css_style_element(node) {
            if let Some(text) = node.text() {
                if text.contains("--") || needs_transform_units(text) {
                    return true;
                }
            }
        }
        if let Some(style_attr) = node.attribute("style") {
            if style_attr.contains("--") || needs_transform_units(style_attr) {
                return true;
            }
        }
    }

    false
}

fn resolve_document(
    svg: &str,
    doc: &Document<'_>,
    page: &PageColors,
) -> Result<String, CascadeError> {
    let mut node_count = 0usize;
    let mut element_count = 0usize;
    let mut raw_rules: Vec<RawRule> = Vec::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();

    for node in doc.descendants() {
        node_count += 1;
        if node_count > MAX_NODES {
            return Err(CascadeError::TooComplex);
        }
        if node.is_element() {
            if is_css_style_element(node) {
                if let Some(text) = node.text() {
                    raw_rules.extend(style::parse_stylesheet(text, page));
                }
                edits.push((node.range(), String::new()));
            } else {
                element_count += 1;
            }
        }
    }

    let mut compiled_rules = Vec::new();
    let mut order = 0usize;
    for rule in &raw_rules {
        for sel_text in &rule.selectors {
            if let Some(selector) = simplecss::Selector::parse(sel_text) {
                let specificity = selector.specificity();
                compiled_rules.push(CompiledRule {
                    selector,
                    specificity,
                    order,
                    declarations: &rule.declarations,
                });
                order += 1;
            }
        }
    }

    if compiled_rules.len().saturating_mul(element_count) > MAX_SELECTOR_STEPS {
        return Err(CascadeError::TooComplex);
    }

    let ctx = ResolveContext {
        svg,
        page,
        page_ground_hex: hsla_to_hex(page.ground),
        page_ink_hex: hsla_to_hex(page.ink),
        rules: &compiled_rules,
        remaining_selector_steps: Cell::new(MAX_SELECTOR_STEPS),
    };

    let empty_vars = HashMap::new();
    walk_element(doc.root_element(), &empty_vars, None, &ctx, &mut edits)?;

    Ok(apply_edits(svg, edits))
}

struct CompiledRule<'a> {
    selector: simplecss::Selector<'a>,
    specificity: [u8; 3],
    order: usize,
    declarations: &'a [Declaration],
}

struct ResolveContext<'a> {
    svg: &'a str,
    page: &'a PageColors,
    page_ground_hex: String,
    page_ink_hex: String,
    rules: &'a [CompiledRule<'a>],
    remaining_selector_steps: Cell<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Priority {
    tier: u8,
    specificity: [u8; 3],
    order: usize,
}

#[derive(Clone)]
struct Candidate {
    priority: Priority,
    value: String,
    from_existing_attr: bool,
}

fn walk_element(
    node: Node<'_, '_>,
    inherited_vars: &HashMap<String, String>,
    inherited_color: Option<&str>,
    ctx: &ResolveContext<'_>,
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<(), CascadeError> {
    if is_css_style_element(node) {
        return Ok(());
    }

    let mut custom_candidates: HashMap<String, Vec<Candidate>> = HashMap::new();
    let mut prop_candidates: HashMap<String, Vec<Candidate>> = HashMap::new();
    let mut existing_attrs: HashMap<&str, (Range<usize>, &str)> = HashMap::new();
    let mut class_range: Option<Range<usize>> = None;
    let mut style_range: Option<Range<usize>> = None;
    let mut inline_decls: Vec<Declaration> = Vec::new();

    for (attr_idx, attr) in node.attributes().enumerate() {
        if attr.namespace().is_some() {
            continue;
        }
        let name = attr.name();
        if name == "class" {
            class_range = Some(attr.range());
            continue;
        }
        if name == "style" {
            style_range = Some(attr.range());
            inline_decls = style::parse_declarations(attr.value());
            continue;
        }
        existing_attrs.insert(name, (attr.range(), attr.value()));
        if is_presentation_attr(name) {
            prop_candidates
                .entry(name.to_string())
                .or_default()
                .push(Candidate {
                    priority: Priority {
                        tier: 0,
                        specificity: [0, 0, 0],
                        order: attr_idx,
                    },
                    value: attr.value().to_string(),
                    from_existing_attr: true,
                });
        }
    }

    let xml_el = XmlElement {
        node,
        remaining_steps: &ctx.remaining_selector_steps,
        hops: 0,
    };
    let mut decl_seq = 0usize;
    for rule in ctx.rules {
        // Descendant selectors backtrack through the element tree. Budget the
        // work inside `matches` as well as the number of rules tried.
        let matched = xml_el.take_step() && rule.selector.matches(&xml_el);
        if ctx.remaining_selector_steps.get() == 0 {
            return Err(CascadeError::TooComplex);
        }
        if matched {
            for decl in rule.declarations {
                let tier = if decl.important { 3 } else { 1 };
                let candidate = Candidate {
                    priority: Priority {
                        tier,
                        specificity: rule.specificity,
                        order: rule.order * 10_000 + decl_seq,
                    },
                    value: decl.value.clone(),
                    from_existing_attr: false,
                };
                decl_seq += 1;
                if decl.name.starts_with("--") {
                    custom_candidates
                        .entry(decl.name.clone())
                        .or_default()
                        .push(candidate);
                } else if is_presentation_attr(&decl.name) {
                    prop_candidates
                        .entry(decl.name.clone())
                        .or_default()
                        .push(candidate);
                }
            }
        }
    }

    for (idx, decl) in inline_decls.into_iter().enumerate() {
        let tier = if decl.important { 4 } else { 2 };
        let candidate = Candidate {
            priority: Priority {
                tier,
                specificity: [0, 0, 0],
                order: idx,
            },
            value: decl.value,
            from_existing_attr: false,
        };
        if decl.name.starts_with("--") {
            custom_candidates
                .entry(decl.name)
                .or_default()
                .push(candidate);
        } else if is_presentation_attr(&decl.name) {
            prop_candidates
                .entry(decl.name)
                .or_default()
                .push(candidate);
        }
    }

    // Build custom property environment for this element.
    let mut raw_vars = inherited_vars.clone();
    let mut newly_defined = Vec::new();
    for (name, mut cands) in custom_candidates {
        cands.sort_by_key(|candidate| std::cmp::Reverse(candidate.priority));
        if let Some(winner) = cands.into_iter().next() {
            raw_vars.insert(name.clone(), winner.value);
            newly_defined.push(name);
        }
    }
    let mut elem_vars = raw_vars.clone();
    for name in newly_defined {
        if let Some(raw_val) = raw_vars.get(&name) {
            let mut visiting = vec![name.clone()];
            let mut budget = MAX_VAR_REPLACEMENTS;
            match resolve_value(raw_val, &raw_vars, ctx, 0, &mut visiting, &mut budget) {
                Some(resolved) => {
                    elem_vars.insert(name, resolved);
                }
                None => {
                    elem_vars.remove(&name);
                }
            }
        }
    }

    // Resolve each property by descending cascade priority.
    let mut resolved_props: BTreeMap<String, (String, Priority, bool)> = BTreeMap::new();
    let mut dropped_existing: HashSet<&str> = HashSet::new();

    for (name, mut cands) in prop_candidates {
        cands.sort_by_key(|candidate| std::cmp::Reverse(candidate.priority));
        let mut chosen = None;
        for cand in cands {
            let mut visiting = Vec::new();
            let mut budget = MAX_VAR_REPLACEMENTS;
            if let Some(val) =
                resolve_value(&cand.value, &elem_vars, ctx, 0, &mut visiting, &mut budget)
            {
                chosen = Some((val, cand.priority, cand.from_existing_attr));
                break;
            }
        }
        match chosen {
            Some(winner) => {
                resolved_props.insert(name, winner);
            }
            None => {
                if let Some((orig_name, _)) = existing_attrs.get_key_value(name.as_str()) {
                    dropped_existing.insert(orig_name);
                }
            }
        }
    }

    // The renderer measures an origin in the view box. If the style asks for a
    // different box or an unreadable origin, keep both original attributes.
    let supported_box = resolved_props
        .remove("transform-box")
        .is_none_or(|(value, _, _)| value == "view-box");
    let supported_origin = resolved_props
        .get("transform-origin")
        .is_none_or(|(value, _, _)| value.parse::<svgtypes::TransformOrigin>().is_ok());
    let supported_transform = match resolved_props.get_mut("transform") {
        Some((value, _, false)) => svg_transform(value).is_some_and(|converted| {
            *value = converted;
            true
        }),
        _ => true,
    };
    if !supported_box || !supported_origin || !supported_transform {
        resolved_props.remove("transform");
        resolved_props.remove("transform-origin");
    }

    // Determine effective `color` on this element for `currentColor`.
    let elem_color_owned: Option<String> = match resolved_props.get("color") {
        Some((val, _, _))
            if !val.eq_ignore_ascii_case("inherit")
                && !val.eq_ignore_ascii_case("currentcolor") =>
        {
            Some(val.clone())
        }
        _ => inherited_color.map(str::to_string),
    };
    let effective_color = elem_color_owned.as_deref().unwrap_or(&ctx.page_ink_hex);

    // Replace `currentColor` in all resolved properties.
    for (name, (val, _, from_existing)) in &mut resolved_props {
        if name == "color" && val.eq_ignore_ascii_case("currentcolor") {
            let replacement = inherited_color.unwrap_or(&ctx.page_ink_hex).to_string();
            if *val != replacement {
                *val = replacement;
                *from_existing = false;
            }
            continue;
        }
        if contains_ascii_ignore_case(val, "currentcolor") {
            let replaced = replace_current_color(val, effective_color);
            if replaced != *val {
                *val = replaced;
                *from_existing = false;
            }
        }
    }

    // Partition into style-only properties vs plain XML attributes.
    let font_shorthand_prio = resolved_props.get("font").map(|(_, p, _)| *p);
    let marker_shorthand_prio = resolved_props.get("marker").map(|(_, p, _)| *p);

    let mut style_entries: Vec<(Priority, String, String)> = Vec::new();
    let mut plain_attrs: Vec<(String, String)> = Vec::new();
    let mut remove_ranges: Vec<Range<usize>> = Vec::new();

    if let Some(range) = class_range {
        remove_ranges.push(range);
    }
    if let Some(range) = style_range {
        remove_ranges.push(range);
    }
    for name in &dropped_existing {
        if let Some((range, _)) = existing_attrs.get(name) {
            remove_ranges.push(range.clone());
        }
    }

    for (name, (val, prio, from_existing)) in resolved_props {
        let is_style_only = is_style_only_prop(&name)
            || font_shorthand_prio.is_some_and(|fp| is_font_longhand(&name) && prio > fp)
            || marker_shorthand_prio.is_some_and(|mp| is_marker_longhand(&name) && prio > mp);

        if font_shorthand_prio.is_some_and(|fp| is_font_longhand(&name) && prio < fp)
            || marker_shorthand_prio.is_some_and(|mp| is_marker_longhand(&name) && prio < mp)
        {
            if let Some((range, _)) = existing_attrs.get(name.as_str()) {
                remove_ranges.push(range.clone());
            }
            continue;
        }

        if is_style_only {
            if let Some((range, _)) = existing_attrs.get(name.as_str()) {
                remove_ranges.push(range.clone());
            }
            style_entries.push((prio, name, val));
            continue;
        }

        if let Some((range, orig_val)) = existing_attrs.get(name.as_str()) {
            if from_existing && *orig_val == val {
                continue;
            }
            remove_ranges.push(range.clone());
        }
        plain_attrs.push((name, val));
    }

    for range in remove_ranges {
        let expanded = expand_leading_space(ctx.svg, range);
        edits.push((expanded, String::new()));
    }

    if !plain_attrs.is_empty() || !style_entries.is_empty() {
        if let Some(insert_pos) = opening_tag_insert_pos(ctx.svg, node.range().start) {
            let mut inserted = String::new();
            for (name, val) in plain_attrs {
                inserted.push(' ');
                inserted.push_str(&name);
                inserted.push_str("=\"");
                push_xml_attr_escaped(&mut inserted, &val);
                inserted.push('"');
            }
            if !style_entries.is_empty() {
                style_entries.sort_by_key(|(prio, _, _)| *prio);
                inserted.push_str(" style=\"");
                for (idx, (_, name, val)) in style_entries.into_iter().enumerate() {
                    if idx > 0 {
                        inserted.push(';');
                    }
                    inserted.push_str(&name);
                    inserted.push(':');
                    push_xml_attr_escaped(&mut inserted, &val);
                }
                inserted.push('"');
            }
            edits.push((insert_pos..insert_pos, inserted));
        }
    }

    for child in node.children() {
        if child.is_element() {
            walk_element(child, &elem_vars, elem_color_owned.as_deref(), ctx, edits)?;
        }
    }
    Ok(())
}

fn resolve_value(
    raw: &str,
    vars: &HashMap<String, String>,
    ctx: &ResolveContext<'_>,
    depth: usize,
    visiting: &mut Vec<String>,
    budget: &mut usize,
) -> Option<String> {
    let step1 = resolve_light_dark(raw, ctx.page)?;
    let step2 = resolve_vars(&step1, vars, ctx, depth, visiting, budget)?;
    let step3 = resolve_light_dark(&step2, ctx.page)?;
    Some(step3)
}

fn resolve_vars(
    input: &str,
    vars: &HashMap<String, String>,
    ctx: &ResolveContext<'_>,
    depth: usize,
    visiting: &mut Vec<String>,
    budget: &mut usize,
) -> Option<String> {
    if depth > MAX_VAR_DEPTH {
        return None;
    }
    if !contains_ascii_ignore_case(input, "var(") {
        return Some(input.to_string());
    }

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&input[start..i]);
            continue;
        }

        if i + 4 <= bytes.len()
            && bytes[i..i + 4].eq_ignore_ascii_case(b"var(")
            && (i == 0 || !is_ident_char(bytes[i - 1]))
        {
            *budget = budget.checked_sub(1)?;
            let close = find_matching_paren(input, i + 3)?;
            let inner = &input[i + 4..close];
            let (var_name, fallback) = match find_top_level_comma(inner) {
                Some(comma) => (inner[..comma].trim(), Some(inner[comma + 1..].trim())),
                None => (inner.trim(), None),
            };
            if !var_name.starts_with("--") || var_name.len() <= 2 {
                return None;
            }

            let resolved = if var_name == "--page" || var_name == "--paper" {
                ctx.page_ground_hex.clone()
            } else if visiting.iter().any(|v| v == var_name) {
                return None;
            } else if let Some(val) = vars.get(var_name) {
                visiting.push(var_name.to_string());
                let res = resolve_value(val, vars, ctx, depth + 1, visiting, budget);
                visiting.pop();
                match res {
                    Some(v) => v,
                    None => match fallback {
                        Some(fb) => resolve_value(fb, vars, ctx, depth + 1, visiting, budget)?,
                        None => return None,
                    },
                }
            } else if let Some(fb) = fallback {
                resolve_value(fb, vars, ctx, depth + 1, visiting, budget)?
            } else if var_name == "--ink" || var_name == "--text-normal" {
                ctx.page_ink_hex.clone()
            } else {
                return None;
            };

            out.push_str(&resolved);
            if out.len() > MAX_VALUE_LEN {
                return None;
            }
            i = close + 1;
            continue;
        }

        let ch = input[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }

    Some(out)
}

fn resolve_light_dark(input: &str, page: &PageColors) -> Option<String> {
    if !contains_ascii_ignore_case(input, "light-dark(") {
        return Some(input.to_string());
    }

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push_str(&input[start..i]);
            continue;
        }

        if i + 11 <= bytes.len()
            && bytes[i..i + 11].eq_ignore_ascii_case(b"light-dark(")
            && (i == 0 || !is_ident_char(bytes[i - 1]))
        {
            let close = find_matching_paren(input, i + 10)?;
            let inner = &input[i + 11..close];
            let comma = find_top_level_comma(inner)?;
            let light_arg = inner[..comma].trim();
            let dark_arg = inner[comma + 1..].trim();
            if find_top_level_comma(dark_arg).is_some() {
                return None;
            }
            let picked = if page.is_dark() { dark_arg } else { light_arg };
            let resolved = resolve_light_dark(picked, page)?;
            out.push_str(&resolved);
            i = close + 1;
            continue;
        }

        let ch = input[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }

    Some(out)
}

fn replace_current_color(input: &str, replacement: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 12 <= bytes.len() && bytes[i..i + 12].eq_ignore_ascii_case(b"currentcolor") {
            let before_ok = i == 0 || !is_ident_char(bytes[i - 1]);
            let after_ok = i + 12 == bytes.len() || !is_ident_char(bytes[i + 12]);
            if before_ok && after_ok {
                out.push_str(replacement);
                i += 12;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_matching_paren(input: &str, open_paren: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut i = open_paren;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                        continue;
                    }
                    if bytes[i] == quote {
                        break;
                    }
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_top_level_comma(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                        continue;
                    }
                    if bytes[i] == quote {
                        break;
                    }
                    i += 1;
                }
            }
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn opening_tag_insert_pos(svg: &str, tag_start: usize) -> Option<usize> {
    let bytes = svg.as_bytes();
    let mut i = tag_start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
            }
            b'>' => {
                return if i > tag_start && bytes[i - 1] == b'/' {
                    Some(i - 1)
                } else {
                    Some(i)
                };
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn expand_leading_space(svg: &str, range: Range<usize>) -> Range<usize> {
    let bytes = svg.as_bytes();
    if range.start > 0 && bytes[range.start - 1].is_ascii_whitespace() {
        (range.start - 1)..range.end
    } else {
        range
    }
}

pub(crate) fn apply_edits(svg: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(svg.len());
    let mut cursor = 0usize;
    for (range, replacement) in edits {
        if range.start < cursor {
            continue;
        }
        out.push_str(&svg[cursor..range.start]);
        out.push_str(&replacement);
        cursor = range.end;
    }
    out.push_str(&svg[cursor..]);
    out
}

fn push_xml_attr_escaped(out: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

fn is_css_style_element(node: Node<'_, '_>) -> bool {
    if node.tag_name().name() != "style" {
        return false;
    }
    matches!(node.attribute("type"), None | Some("text/css"))
}

fn is_style_only_prop(name: &str) -> bool {
    matches!(
        name,
        "font" | "marker" | "mix-blend-mode" | "isolation" | "font-kerning"
    )
}

fn is_font_longhand(name: &str) -> bool {
    matches!(
        name,
        "font-style"
            | "font-variant"
            | "font-weight"
            | "font-stretch"
            | "font-size"
            | "font-family"
            | "line-height"
            | "font-size-adjust"
    )
}

fn is_marker_longhand(name: &str) -> bool {
    matches!(name, "marker-start" | "marker-mid" | "marker-end")
}

/// Convert the whole list or leave the original placement alone. A partial
/// list can turn a rotation about a point into one about the page corner.
fn svg_transform(value: &str) -> Option<String> {
    if value == "none" {
        return Some("matrix(1 0 0 1 0 0)".to_string());
    }
    if value.parse::<svgtypes::Transform>().is_ok() {
        return Some(value.to_string());
    }
    let mut list = Vec::new();
    let mut rest = value.trim();
    while !rest.is_empty() {
        let (function, after) = rest.split_once(')')?;
        let (name, args) = function.split_once('(')?;
        let converted = match name {
            "rotate" | "skewX" | "skewY" => {
                let angle = args.trim().parse::<svgtypes::Angle>().ok()?;
                format!("{name}({})", angle.to_degrees())
            }
            "translate" => {
                let mut values = Vec::new();
                for arg in args.split(',') {
                    let length = arg.trim().parse::<svgtypes::Length>().ok()?;
                    if !matches!(
                        length.unit,
                        svgtypes::LengthUnit::Px | svgtypes::LengthUnit::None
                    ) {
                        return None;
                    }
                    values.push(length.number.to_string());
                }
                format!("translate({})", values.join(","))
            }
            _ => format!("{function})"),
        };
        list.push(converted);
        rest = after.trim_start();
    }
    let result = list.join(" ");
    result.parse::<svgtypes::Transform>().ok()?;
    Some(result)
}

fn is_presentation_attr(name: &str) -> bool {
    matches!(
        name,
        "alignment-baseline"
            | "baseline-shift"
            | "clip-path"
            | "clip-rule"
            | "color"
            | "color-interpolation"
            | "color-interpolation-filters"
            | "direction"
            | "display"
            | "dominant-baseline"
            | "fill"
            | "fill-opacity"
            | "fill-rule"
            | "filter"
            | "flood-color"
            | "flood-opacity"
            | "font"
            | "font-family"
            | "font-kerning"
            | "font-optical-sizing"
            | "font-size"
            | "font-size-adjust"
            | "font-stretch"
            | "font-style"
            | "font-variant"
            | "font-weight"
            | "image-rendering"
            | "isolation"
            | "kerning"
            | "letter-spacing"
            | "lighting-color"
            | "marker"
            | "marker-end"
            | "marker-mid"
            | "marker-start"
            | "mask"
            | "mask-type"
            | "mix-blend-mode"
            | "opacity"
            | "overflow"
            | "paint-order"
            | "shape-rendering"
            | "stop-color"
            | "stop-opacity"
            | "stroke"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "stroke-linecap"
            | "stroke-linejoin"
            | "stroke-miterlimit"
            | "stroke-opacity"
            | "stroke-width"
            | "text-anchor"
            | "text-decoration"
            | "text-rendering"
            | "transform"
            | "transform-origin"
            | "transform-box"
            | "unicode-bidi"
            | "vector-effect"
            | "visibility"
            | "white-space"
            | "word-spacing"
            | "writing-mode"
    )
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

struct XmlElement<'a, 'input: 'a, 'budget> {
    node: Node<'a, 'input>,
    remaining_steps: &'budget Cell<usize>,
    hops: usize,
}

impl<'a, 'input: 'a> XmlElement<'a, 'input, '_> {
    fn take_step(&self) -> bool {
        let remaining = self.remaining_steps.get().saturating_sub(1);
        self.remaining_steps.set(remaining);
        remaining != 0
    }

    fn move_to(&self, node: Option<Node<'a, 'input>>) -> Option<Self> {
        let node = node?;
        if self.hops == MAX_SELECTOR_HOPS {
            self.remaining_steps.set(0);
            return None;
        }
        Some(Self {
            node,
            remaining_steps: self.remaining_steps,
            hops: self.hops + 1,
        })
    }
}

impl simplecss::Element for XmlElement<'_, '_, '_> {
    fn parent_element(&self) -> Option<Self> {
        if !self.take_step() {
            return None;
        }
        self.move_to(self.node.parent().filter(Node::is_element))
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        if !self.take_step() {
            return None;
        }
        self.move_to(
            self.node
                .prev_siblings()
                .skip(1)
                .take_while(|_| self.take_step())
                .find(Node::is_element),
        )
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.take_step() && self.node.tag_name().name() == name
    }

    fn attribute_matches(
        &self,
        local_name: &str,
        operator: simplecss::AttributeOperator<'_>,
    ) -> bool {
        self.take_step()
            && self
                .node
                .attribute(local_name)
                .is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        self.take_step()
            && matches!(class, simplecss::PseudoClass::FirstChild)
            && self.prev_sibling_element().is_none()
    }
}

#[cfg(test)]
mod tests {
    use gpui::rgb;
    use usvg::roxmltree::Document;

    use super::*;

    fn dark_page() -> PageColors {
        PageColors {
            ground: rgb(0x121314).into(),
            ink: rgb(0xe4e3ec).into(),
            strength: 1.0,
            is_print: false,
        }
    }

    fn light_page() -> PageColors {
        PageColors {
            ground: rgb(0xffffff).into(),
            ink: rgb(0x1b1b2b).into(),
            strength: 1.0,
            is_print: false,
        }
    }

    #[test]
    fn a_name_in_the_root_rule_does_not_lose_the_rest_of_it() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>svg{--ink:#e4e3ec;fill:none;stroke:var(--ink)}</style>
<path d="M0 0L10 10"/>
</svg>"#;
        let out = resolve(svg, &dark_page()).expect("should resolve");
        assert!(!out.contains("<style"));
        let doc = Document::parse(&out).expect("valid XML");
        let root = doc.root_element();
        assert_eq!(root.attribute("fill"), Some("none"));
        assert_eq!(root.attribute("stroke"), Some("#e4e3ec"));
    }

    #[test]
    fn the_rules_for_a_light_page_count_only_there() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
svg{--ink:#e4e3ec;stroke:var(--ink)}
@media (prefers-color-scheme:light){svg{--ink:#1b1b2b}}
</style>
<path d="M0 0L10 10"/>
</svg>"#;
        let on_dark = resolve(svg, &dark_page()).expect("dark resolves");
        let on_light = resolve(svg, &light_page()).expect("light resolves");

        let dark_doc = Document::parse(&on_dark).expect("valid XML");
        let light_doc = Document::parse(&on_light).expect("valid XML");
        assert_eq!(dark_doc.root_element().attribute("stroke"), Some("#e4e3ec"));
        assert_eq!(
            light_doc.root_element().attribute("stroke"),
            Some("#1b1b2b")
        );
    }

    #[test]
    fn paper_has_the_colour_of_the_page() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
svg{--page:#1c1d28;--paper:#eeeff8}
.a{fill:var(--page)}
.b{fill:var(--paper)}
</style>
<rect id="a" class="a" width="10" height="10"/>
<rect id="b" class="b" width="10" height="10"/>
</svg>"#;
        let on_dark = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&on_dark).expect("valid XML");
        let a = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("a"))
            .unwrap();
        let b = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("b"))
            .unwrap();
        assert_eq!(a.attribute("fill"), Some("#121314"));
        assert_eq!(b.attribute("fill"), Some("#121314"));
    }

    #[test]
    fn an_unknown_name_is_inherited_and_not_black() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
g{fill:#336699;stroke:#996633}
.bad{fill:var(--unknown);stroke:var(--nope)}
</style>
<g><path id="p" class="bad" d="M0 0L10 10"/></g>
</svg>"#;
        let out = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&out).expect("valid XML");
        let p = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("p"))
            .unwrap();
        assert_eq!(p.attribute("fill"), None);
        assert_eq!(p.attribute("stroke"), None);
        assert!(!out.contains("#000000"));
        assert!(!out.contains("black"));
    }

    #[test]
    fn a_fallback_is_taken() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
.a{stroke:var(--missing, #123456)}
.b{stroke:var(--missing, var(--also-missing, #abcdef))}
.c{stroke:var(--ink)}
</style>
<path id="a" class="a" d="M0 0L10 10"/>
<path id="b" class="b" d="M0 0L10 10"/>
<path id="c" class="c" d="M0 0L10 10"/>
</svg>"#;
        let out = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&out).expect("valid XML");
        let attr = |id: &str| {
            doc.descendants()
                .find(|n| n.attribute("id") == Some(id))
                .and_then(|n| n.attribute("stroke"))
                .map(str::to_string)
        };
        assert_eq!(attr("a").as_deref(), Some("#123456"));
        assert_eq!(attr("b").as_deref(), Some("#abcdef"));
        assert_eq!(attr("c").as_deref(), Some("#e4e3ec"));
    }

    #[test]
    fn names_in_a_circle_end() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
svg{--a:var(--b);--b:var(--a)}
path{stroke:var(--a)}
</style>
<path id="p" d="M0 0L10 10"/>
</svg>"#;
        let out = resolve(svg, &dark_page()).expect("resolves without hanging");
        let doc = Document::parse(&out).expect("valid XML");
        let p = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("p"))
            .unwrap();
        assert_eq!(p.attribute("stroke"), None);
    }

    #[test]
    fn current_color_is_the_ink_of_the_page() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<path id="plain" stroke="currentColor" d="M0 0L10 10"/>
<g color="#336699"><path id="grouped" stroke="currentColor" d="M0 0L10 10"/></g>
</svg>"##;
        let out = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&out).expect("valid XML");
        let plain = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("plain"))
            .unwrap();
        let grouped = doc
            .descendants()
            .find(|n| n.attribute("id") == Some("grouped"))
            .unwrap();
        assert_eq!(plain.attribute("stroke"), Some("#e4e3ec"));
        assert_eq!(grouped.attribute("stroke"), Some("#336699"));
    }

    #[test]
    fn heavier_rules_win() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
:root{--a:#111111}
path{stroke:#111111;fill:#111111}
.cls{stroke:#222222;fill:#222222}
.cls{stroke:#333333}
.imp{fill:#555555 !important}
</style>
<path id="p1" class="cls" d="M0 0L10 10"/>
<path id="p2" class="cls" style="stroke:#444444" d="M0 0L10 10"/>
<path id="p3" class="cls imp" style="fill:#666666" d="M0 0L10 10"/>
<path id="p4" class="cls imp" style="fill:#777777 !important" d="M0 0L10 10"/>
</svg>"##;
        let out = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&out).expect("valid XML");
        let get = |id: &str, attr: &str| {
            doc.descendants()
                .find(|n| n.attribute("id") == Some(id))
                .and_then(|n| n.attribute(attr))
                .map(str::to_string)
        };
        assert_eq!(get("p1", "stroke").as_deref(), Some("#333333"));
        assert_eq!(get("p2", "stroke").as_deref(), Some("#444444"));
        assert_eq!(get("p3", "fill").as_deref(), Some("#555555"));
        assert_eq!(get("p4", "fill").as_deref(), Some("#777777"));
    }

    #[test]
    fn ids_and_sizes_stay() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 -6 620 230" width="620" height="230">
<title>Diagram title</title>
<style>svg{--ink:#e4e3ec;stroke:var(--ink)}</style>
<g id="jet"><path id="cut" d="M1 2L3 4"/></g>
</svg>"#;
        let out = resolve(svg, &dark_page()).expect("resolves");
        let doc = Document::parse(&out).expect("valid XML");
        let root = doc.root_element();
        assert_eq!(root.attribute("viewBox"), Some("0 -6 620 230"));
        assert_eq!(root.attribute("width"), Some("620"));
        assert_eq!(root.attribute("height"), Some("230"));
        let title = doc
            .descendants()
            .find(|n| n.has_tag_name("title"))
            .and_then(|n| n.text());
        assert_eq!(title, Some("Diagram title"));
        assert!(doc.descendants().any(|n| n.attribute("id") == Some("jet")));
        assert!(doc.descendants().any(|n| n.attribute("id") == Some("cut")));
    }

    #[test]
    fn a_file_without_such_rules_is_left_alone() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<!-- comment with -- inside -->
<style>path{fill:none;stroke:#1b1b2b}</style>
<path d="M0 0L10 10"/>
</svg>"#;
        assert_eq!(resolve(svg, &dark_page()), None);
    }

    #[test]
    fn media_queries_and_light_dark() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>
path{stroke:light-dark(#111111, #eeeeee)}
@media print{path{fill:#000000}}
@media screen and (prefers-color-scheme: dark){path{fill:#ffffff}}
@media not (min-width: 100px){path{fill:#ff0000}}
</style>
<path id="p" d="M0 0L10 10"/>
</svg>"#;
        let on_dark = resolve(svg, &dark_page()).expect("dark");
        let dark_doc = Document::parse(&on_dark).expect("valid XML");
        let p = dark_doc
            .descendants()
            .find(|n| n.attribute("id") == Some("p"))
            .unwrap();
        assert_eq!(p.attribute("stroke"), Some("#eeeeee"));
        assert_eq!(p.attribute("fill"), Some("#ffffff"));

        let on_print = resolve(svg, &PageColors::white_paper()).expect("print");
        let print_doc = Document::parse(&on_print).expect("valid XML");
        let p = print_doc
            .descendants()
            .find(|n| n.attribute("id") == Some("p"))
            .unwrap();
        assert_eq!(p.attribute("stroke"), Some("#111111"));
        assert_eq!(p.attribute("fill"), Some("#000000"));
    }

    #[test]
    fn letters_of_every_alphabet_are_no_trouble() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
<style>
:abcé{fill:red}
:root{--a:#123456;--é:1}
text{font-family:abé, 漢字, vaé, light-darké, currentcoloé;fill:var(--a)}
</style>
<text id="p">x</text>
</svg>"##;
        let resolved = resolve(svg, &dark_page()).expect("resolved");
        let doc = Document::parse(&resolved).expect("valid XML");
        let text = doc
            .descendants()
            .find(|node| node.attribute("id") == Some("p"))
            .expect("the text");
        assert_eq!(text.attribute("fill"), Some("#123456"));
        assert_eq!(
            text.attribute("font-family"),
            Some("abé, 漢字, vaé, light-darké, currentcoloé")
        );
    }

    #[test]
    fn names_that_multiply_come_to_an_end() {
        let mut names = String::from("--n0: ;");
        for level in 1..=15 {
            let previous = format!("var(--n{})", level - 1);
            names.push_str(&format!("--n{level}:{};", previous.repeat(10)));
        }
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><style>:root{{{names}}}
path{{fill:var(--n15);stroke:#123456}}</style><path id="p" d="M0 0L1 1"/></svg>"##
        );
        let started = std::time::Instant::now();
        let resolved = resolve(&svg, &dark_page()).expect("resolved");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(resolved.contains("#123456"));
    }

    #[test]
    fn a_drawing_with_too_many_nested_groups_shows_why() {
        let deep = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" style="fill:currentColor">{}{}</svg>"#,
            "<g>".repeat(900),
            "</g>".repeat(900)
        );
        let shown = resolve(&deep, &dark_page()).expect("the drawing says why it is left out");
        assert!(shown.contains("SVG drawing is too deep or complex"));
        assert!(matches!(
            cascade_for_fit(&deep, &dark_page()),
            Err(CascadeError::TooComplex)
        ));
    }

    #[test]
    fn deep_style_rules_finish_drawing_or_show_why() {
        use std::{
            sync::mpsc,
            time::{Duration, Instant},
        };

        let groups = "<g>".repeat(35);
        let ends = "</g>".repeat(35);
        let many_ancestors = "g ".repeat(36);
        let selectors = [
            ("g > rect", "style", "currentColor", false),
            (many_ancestors.trim_end(), "style", "currentColor", true),
            (many_ancestors.trim_end(), "s:style", "#123456", true),
        ];
        for (selector, tag, ink, too_complex) in selectors {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:s="http://www.w3.org/2000/svg" width="10" height="10">
<{tag}>{selector}{{fill:{ink}}}</{tag}>{groups}<rect width="10" height="10"/>{ends}</svg>"#
            );
            let (send, receive) = mpsc::channel();
            std::thread::spawn(move || {
                let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(assets::Assets));
                let started = Instant::now();
                let fitted = crate::fit(svg.as_bytes(), &dark_page(), &renderer);
                let image = renderer
                    .render_single_frame(&fitted.svg, 1.0)
                    .expect("the drawing can be shown");
                assert!(
                    image
                        .as_bytes(0)
                        .expect("pixels")
                        .chunks_exact(4)
                        .any(|pixel| pixel[3] != 0)
                );
                let elapsed = started.elapsed();
                if too_complex {
                    let shown =
                        resolve(&svg, &dark_page()).expect("the drawing says why it is left out");
                    assert!(shown.contains("SVG drawing is too deep or complex"));
                }
                send.send((fitted.svg, elapsed))
                    .expect("the drawing finished");
            });
            let (svg, elapsed) = receive
                .recv_timeout(Duration::from_secs(5))
                .expect("the drawing can be shown in five seconds");
            let svg = String::from_utf8(svg).expect("SVG text");
            if too_complex {
                assert!(svg.contains("SVG drawing is too deep or complex"), "{svg}");
                eprintln!("Deep drawing with {ink} finished in {elapsed:?}");
            } else {
                assert!(svg.contains(r##"fill="#e4e3ec""##), "{svg}");
            }
        }
    }

    #[test]
    fn a_transform_in_a_style_stays() {
        for svg in [
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<g style="transform:scale(1,-1);transform-origin:50% 50%;stroke:var(--ink,#123456)"><path d="M0 0L10 10"/></g>
</svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>.curve{transform:scale(1,-1);stroke:var(--ink,#123456)}</style>
<g class="curve"><path d="M0 0L10 10"/></g>
</svg>"##,
        ] {
            let out = resolve(svg, &light_page()).expect("should resolve");
            let doc = Document::parse(&out).expect("valid XML");
            let group = doc
                .descendants()
                .find(|node| node.has_tag_name("g"))
                .expect("group");
            assert_eq!(group.attribute("transform"), Some("scale(1,-1)"), "{out}");
        }

        // Plain `<style>` without dynamic rules is left alone by `resolve`, and keeps its
        // transform when `cascade_for_fit` expands it for colour fitting.
        let plain_class = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<style>.curve{transform:scale(1,-1);stroke:#123456}</style>
<g class="curve"><path d="M0 0L10 10"/></g>
</svg>"##;
        assert_eq!(resolve(plain_class, &light_page()), None);
        let (expanded, had_dynamic) =
            cascade_for_fit(plain_class, &light_page()).expect("should expand");
        assert!(!had_dynamic);
        let doc = Document::parse(&expanded).expect("valid XML");
        let group = doc
            .descendants()
            .find(|node| node.has_tag_name("g"))
            .expect("group");
        assert_eq!(
            group.attribute("transform"),
            Some("scale(1,-1)"),
            "{expanded}"
        );

        // When both the XML attribute and the style set `transform`, the style wins without
        // leaving duplicate attributes.
        let both = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<g transform="translate(10,0)" style="transform:scale(1,-1);stroke:var(--ink,#123456)"><path d="M0 0L10 10"/></g>
</svg>"##;
        let out = resolve(both, &light_page()).expect("should resolve");
        let doc = Document::parse(&out).expect("valid XML");
        let group = doc
            .descendants()
            .find(|node| node.has_tag_name("g"))
            .expect("group");
        assert_eq!(group.attribute("transform"), Some("scale(1,-1)"), "{out}");
        assert!(!out.contains("translate(10,0)"), "{out}");

        // A drawing with no `<style>`, `style=` or `var(` is untouched.
        let without_style = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
<g transform="scale(1,-1)" stroke="#123456"><path d="M0 0L10 10"/></g>
</svg>"##;
        assert_eq!(resolve(without_style, &light_page()), None);
        assert_eq!(
            cascade_for_fit(without_style, &light_page()).expect("plain SVG"),
            (without_style.to_string(), false)
        );
    }

    fn position(attribute: &str) -> usvg::Rect {
        let input = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 80"><rect id="p" x="10" y="20" width="6" height="4" {attribute}/></svg>"#
        );
        let svg = resolve(&input, &light_page()).unwrap_or(input);
        let tree = usvg::Tree::from_str(&svg, &gpui::usvg_options_without_files()).expect("svg");
        tree.node_by_id("p").expect("visible").abs_bounding_box()
    }

    #[test]
    fn css_angles_and_lengths_move_the_drawing_as_svg_numbers_do() {
        for (style, expected) in [
            ("rotate(30deg)", "rotate(30)"),
            ("translate(10px, 5px)", "translate(10,5)"),
            (
                "translate(10px, 5px) rotate(30deg)",
                "translate(10,5) rotate(30)",
            ),
            ("rotate(30deg);transform-origin:50% 50%", "rotate(30 50 40)"),
            (
                "scale(1,-1);transform-origin:50% 50%",
                "translate(0 80) scale(1,-1)",
            ),
            (
                "rotate(30deg);transform-origin:20px 10px",
                "rotate(30 20 10)",
            ),
        ] {
            let desired = position(&format!(r#"transform="{expected}""#));
            for fill in ["red", "var(--ink,red)"] {
                let got = position(&format!(r#"style="transform:{style};fill:{fill}""#));
                assert!(
                    (got.x() - desired.x()).abs() < 0.001
                        && (got.y() - desired.y()).abs() < 0.001
                        && (got.width() - desired.width()).abs() < 0.001
                        && (got.height() - desired.height()).abs() < 0.001,
                    "{style}: {got:?} {desired:?}"
                );
            }
        }
    }

    #[test]
    fn an_unknown_origin_keeps_the_original_position() {
        let original = r#"transform="translate(2 3)""#;
        for style in [
            "transform:scale(2);transform-origin:center;transform-box:fill-box",
            "transform:rotate(30deg);transform-origin:calc(10px + 5%) 0",
            "transform:translate(50%, 0) scale(2)",
        ] {
            let attr = format!(r#"{original} style="{style};fill:var(--ink,red)""#);
            assert_eq!(position(&attr), position(original), "{style}");
        }
    }
}
