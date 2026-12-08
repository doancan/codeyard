use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::Deserialize;

use crate::driver::{self, Cell, CellKind, Engine, Grid, Object, Request, Source};

#[path = "schema_migration.rs"]
pub(crate) mod migration;

const PREVIEW_ROWS: usize = 250;
const MAX_DIAGRAM_NODES: usize = 200;
const MAX_DIAGRAM_EDGES: usize = 400;
const MAX_DIAGRAM_BYTES: usize = 64 * 1024;

type TableKey<'a> = (&'a str, &'a str);

#[derive(Debug, Deserialize)]
pub(crate) struct CatalogSnapshot {
    engine: Engine,
    tables: Vec<CatalogTable>,
    #[serde(default)]
    pub(crate) relationships_limited: bool,
}

#[derive(Debug, Deserialize)]
struct CatalogTable {
    object: Object,
    columns: Vec<CatalogColumn>,
    facets: BTreeMap<String, String>,
    foreign_keys: Vec<ForeignKey>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct CatalogColumn {
    name: String,
    #[serde(rename = "type")]
    data_type: String,
    nullable: bool,
    default: Option<String>,
    primary_key: usize,
    options: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct ForeignKey {
    #[serde(default)]
    name: String,
    target_schema: String,
    target_name: String,
    columns: Vec<ColumnPair>,
    on_update: String,
    on_delete: String,
    #[serde(rename = "match")]
    match_type: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
struct ColumnPair {
    from: String,
    to: Option<String>,
}

impl ForeignKey {
    fn target(&self) -> TableKey<'_> {
        (&self.target_schema, &self.target_name)
    }

    fn columns_from(&self) -> String {
        self.columns.iter().map(|pair| pair.from.as_str()).collect::<Vec<_>>().join(", ")
    }

    fn columns_to(&self) -> String {
        self.columns.iter().map(|pair| pair.to.as_deref().unwrap_or("(primary key)")).collect::<Vec<_>>().join(", ")
    }
}

/// Reads a bounded catalog snapshot through the native driver.
pub(crate) async fn load(ctx: &Context, source: &Source) -> Result<CatalogSnapshot> {
    driver::run(ctx, source, Request::new("schema-snapshot")).await?.snapshot.ok_or_else(|| Error::Other("The driver did not return a schema snapshot.".into()))
}

pub(crate) async fn load_relationships(ctx: &Context, source: &Source, selected: &Object) -> Result<CatalogSnapshot> {
    let response = driver::run(ctx, source, Request::new("object-relationships").object(selected)).await?;
    let snapshot = response.snapshot.ok_or_else(|| Error::Other("The driver did not return relationships for this object.".into()))?;
    if snapshot.engine != source.engine() || !snapshot.tables.iter().any(|table| table.object == *selected) {
        return Err(Error::Other("The relationship result does not match the selected database object.".into()));
    }
    Ok(snapshot)
}

async fn load_columns(ctx: &Context, source: &Source, object: &Object) -> Result<CatalogTable> {
    let response = driver::run(ctx, source, Request::new("compare-columns").object(object)).await?;
    let invalid = || Error::Other("The driver did not return complete column metadata for the chosen object.".into());
    let snapshot = response.snapshot.ok_or_else(invalid)?;
    if snapshot.engine != source.engine() || snapshot.tables.len() != 1 {
        return Err(invalid());
    }
    let table = snapshot.tables.into_iter().next().ok_or_else(invalid)?;
    if table.object != *object || (table.columns.is_empty() && source.engine() != Engine::Postgres) {
        return Err(invalid());
    }
    Ok(table)
}

pub(crate) async fn compare_columns(ctx: &Context, current: (&Source, &Object), comparison: (&Source, &Object)) -> Result<Grid> {
    let left = load_columns(ctx, current.0, current.1).await?;
    let right = load_columns(ctx, comparison.0, comparison.1).await?;
    let label = |(source, object): (&Source, &Object)| format!("{} · {} ({})", source.name(), object.label(), object.kind);
    exact_column_diff(&left, &right, label(current), label(comparison))
}

fn exact_column_diff(left: &CatalogTable, right: &CatalogTable, left_label: String, right_label: String) -> Result<Grid> {
    let (current, comparison) = (index_columns(left)?, index_columns(right)?);
    let mut rows = Vec::new();
    let mut row = |values: [String; 4]| {
        rows.push(values.into_iter().map(|text| Cell { text, kind: CellKind::Text }).collect());
    };
    for (name, before, after) in pairs(&current, &comparison) {
        let (change, current, comparison) = match (before, after) {
            (Some(before), Some(after)) if before != after => changed_column_fields(before, after),
            (Some(before), None) => ("Current only".into(), column_summary(before), "—".into()),
            (None, Some(after)) => ("Comparison only".into(), "—".into(), column_summary(after)),
            _ => continue,
        };
        row([if name.is_empty() { "(empty column name)".into() } else { name.into() }, change, current, comparison]);
    }
    let left_order: Vec<_> = left.columns.iter().map(|column| column.name.as_str()).filter(|name| comparison.contains_key(name)).collect();
    let right_order: Vec<_> = right.columns.iter().map(|column| column.name.as_str()).filter(|name| current.contains_key(name)).collect();
    if left_order != right_order {
        let quoted = |names: Vec<&str>| names.into_iter().map(|name| format!("{name:?}")).collect::<Vec<_>>().join(", ");
        row(["Shared column order".into(), "Order".into(), quoted(left_order), quoted(right_order)]);
    }
    Ok(Grid { columns: vec!["Column".into(), "Difference".into(), left_label, right_label], rows, more_rows: false, hidden_columns: 0 })
}

fn index_columns(table: &CatalogTable) -> Result<BTreeMap<&str, &CatalogColumn>> {
    let columns: BTreeMap<_, _> = table.columns.iter().map(|column| (column.name.as_str(), column)).collect();
    if columns.len() != table.columns.len() {
        return Err(Error::Other("The driver returned ambiguous column identities.".into()));
    }
    Ok(columns)
}

fn changed_column_fields(before: &CatalogColumn, after: &CatalogColumn) -> (String, String, String) {
    let fields = |column: &CatalogColumn| {
        [
            column.data_type.clone(),
            if column.nullable { "Allows NULL".into() } else { "NOT NULL".into() },
            column.default.clone().unwrap_or_else(|| "(no default)".into()),
            if column.primary_key == 0 { "—".into() } else { column.primary_key.to_string() },
            if column.options.is_empty() { "—".into() } else { column.options.clone() },
        ]
    };
    let changed = [
        before.data_type != after.data_type,
        before.nullable != after.nullable,
        before.default != after.default,
        before.primary_key != after.primary_key,
        before.options != after.options,
    ];
    let names = ["Type", "Nullability", "Default", "Primary key order", "Options"];
    let mut labels = Vec::new();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for ((index, old), new) in fields(before).into_iter().enumerate().zip(fields(after)) {
        if changed[index] {
            let label = names[index];
            labels.push(label);
            left.push(format!("{label} · {old}"));
            right.push(format!("{label} · {new}"));
        }
    }
    (labels.join(", "), left.join("\n"), right.join("\n"))
}

fn object_key(object: &Object) -> TableKey<'_> {
    (&object.schema, &object.name)
}

fn object_name((schema, table): TableKey<'_>) -> String {
    if schema.is_empty() { table.to_owned() } else { format!("{schema}.{table}") }
}

fn catalog_tables(snapshot: &CatalogSnapshot) -> BTreeMap<TableKey<'_>, &CatalogTable> {
    snapshot
        .tables
        .iter()
        .map(|table| {
            let (schema, name) = object_key(&table.object);
            let schema = if snapshot.engine == Engine::Mysql { "" } else { schema };
            ((schema, name), table)
        })
        .collect()
}

fn pairs<'a, K: Copy + Ord, V>(left: &'a BTreeMap<K, V>, right: &'a BTreeMap<K, V>) -> impl Iterator<Item = (K, Option<&'a V>, Option<&'a V>)> {
    let keys: BTreeSet<_> = left.keys().chain(right.keys()).copied().collect();
    keys.into_iter().map(|key| (key, left.get(&key), right.get(&key)))
}

#[derive(Debug)]
struct Preview {
    columns: Vec<String>,
    rows: Vec<Vec<Cell>>,
    more_rows: bool,
}

impl Preview {
    fn new(columns: &[&str]) -> Self {
        Self { columns: columns.iter().map(|column| (*column).to_owned()).collect(), rows: Vec::new(), more_rows: false }
    }

    fn row(&mut self, values: &[&str]) {
        if self.rows.len() == PREVIEW_ROWS {
            self.more_rows = true;
            return;
        }
        self.rows.push(values.iter().map(|value| Cell { kind: CellKind::Text, text: (*value).to_owned() }).collect());
    }

    fn finish(self) -> Grid {
        Grid { columns: self.columns, rows: self.rows, more_rows: self.more_rows, hidden_columns: 0 }
    }
}

/// Compares the visible catalog by schema, object name, fields, and definitions.
pub(crate) fn compare(current: &CatalogSnapshot, comparison: &CatalogSnapshot) -> Result<Grid> {
    if current.engine != comparison.engine {
        return Err(Error::Invalid("Whole-schema comparison requires the same database engine.".into()));
    }
    let engine = current.engine;
    let current = catalog_tables(current);
    let comparison = catalog_tables(comparison);
    let mut output = Preview::new(&["Object", "Part", "Difference", "Current", "Comparison"]);
    for (key, left, right) in pairs(&current, &comparison) {
        let name = object_name(key);
        match (left, right) {
            (Some(left), Some(right)) => compare_table(&mut output, &name, engine, left, right),
            (Some(table), None) => output.row(&[&name, "Object", "Current only", &table.object.kind, ""]),
            (None, Some(table)) => output.row(&[&name, "Object", "Comparison only", "", &table.object.kind]),
            (None, None) => {}
        }
    }
    Ok(output.finish())
}

fn compare_table(output: &mut Preview, object: &str, engine: Engine, left: &CatalogTable, right: &CatalogTable) {
    if left.object.kind != right.object.kind {
        output.row(&[object, "Kind", "Changed", &left.object.kind, &right.object.kind]);
    }
    let current: BTreeMap<_, _> = left.columns.iter().map(|column| (column.name.as_str(), column)).collect();
    let comparison: BTreeMap<_, _> = right.columns.iter().map(|column| (column.name.as_str(), column)).collect();
    for (name, before, after) in pairs(&current, &comparison) {
        let label = format!("Column {name}");
        match (before, after) {
            (Some(before), Some(after)) if before != after => output.row(&[object, &label, "Changed", &column_summary(before), &column_summary(after)]),
            (Some(column), None) => output.row(&[object, &label, "Current only", &column_summary(column), ""]),
            (None, Some(column)) => output.row(&[object, &label, "Comparison only", "", &column_summary(column)]),
            _ => {}
        }
    }
    let current_order: Vec<_> = left.columns.iter().map(|column| column.name.as_str()).filter(|name| comparison.contains_key(name)).collect();
    let comparison_order: Vec<_> = right.columns.iter().map(|column| column.name.as_str()).filter(|name| current.contains_key(name)).collect();
    if current_order != comparison_order {
        output.row(&[object, "Shared column order", "Changed", &current_order.join(", "), &comparison_order.join(", ")]);
    }
    let current_keys = comparable_foreign_keys(engine, left);
    let comparison_keys = comparable_foreign_keys(engine, right);
    if current_keys != comparison_keys {
        output.row(&[object, "Foreign keys", "Changed", &describe_foreign_keys(&current_keys), &describe_foreign_keys(&comparison_keys)]);
    }

    let facet_names: BTreeSet<_> = left.facets.keys().chain(right.facets.keys()).collect();
    for name in facet_names {
        let before = left.facets.get(name).map(String::as_str);
        let after = right.facets.get(name).map(String::as_str);
        match (before, after) {
            (Some(""), _) | (_, Some("")) => output.row(&[object, name, "Definition unavailable", facet_state(before), facet_state(after)]),
            (Some(before), Some(after)) if before != after => output.row(&[object, name, "Changed", "Present", "Present"]),
            (Some(_), None) => output.row(&[object, name, "Current only", "Present", ""]),
            (None, Some(_)) => output.row(&[object, name, "Comparison only", "", "Present"]),
            _ => {}
        }
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ComparableForeignKey<'a> {
    name: &'a str,
    target: TableKey<'a>,
    columns: &'a [ColumnPair],
    on_update: &'a str,
    on_delete: &'a str,
    match_type: &'a str,
}

fn comparable_foreign_keys(engine: Engine, table: &CatalogTable) -> Vec<ComparableForeignKey<'_>> {
    let mut keys: Vec<_> = table
        .foreign_keys
        .iter()
        .map(|key| {
            let (schema, name) = key.target();
            let schema = if engine == Engine::Mysql && schema == table.object.schema { "" } else { schema };
            ComparableForeignKey {
                name: &key.name,
                target: (schema, name),
                columns: &key.columns,
                on_update: &key.on_update,
                on_delete: &key.on_delete,
                match_type: &key.match_type,
            }
        })
        .collect();
    keys.sort_unstable();
    keys
}

fn describe_foreign_keys(keys: &[ComparableForeignKey<'_>]) -> String {
    keys.iter()
        .map(|key| {
            let columns =
                key.columns.iter().map(|pair| format!("{} → {}", pair.from, pair.to.as_deref().unwrap_or("(primary key)"))).collect::<Vec<_>>().join(", ");
            format!("{} {} ({columns}) [{}, {}, {}]", key.name, object_name(key.target), key.on_update, key.on_delete, key.match_type).trim_start().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn facet_state(definition: Option<&str>) -> &str {
    match definition {
        Some("") => "Unavailable",
        Some(_) => "Present",
        None => "",
    }
}

fn column_summary(column: &CatalogColumn) -> String {
    let mut parts = vec![column.data_type.clone(), if column.nullable { "NULL".into() } else { "NOT NULL".into() }];
    if let Some(default) = &column.default {
        parts.push(format!("Default {default}"));
    }
    if column.primary_key > 0 {
        parts.push(format!("Primary key #{}", column.primary_key));
    }
    if !column.options.is_empty() {
        parts.push(format!("Options {}", column.options));
    }
    parts.join(" · ")
}

fn edges<'a>(snapshot: &'a CatalogSnapshot, selected: Option<&'a Object>) -> impl Iterator<Item = (TableKey<'a>, &'a ForeignKey)> {
    let selected = selected.map(object_key);
    snapshot.tables.iter().flat_map(move |table| {
        let from = object_key(&table.object);
        table.foreign_keys.iter().filter_map(move |key| selected.is_none_or(|focus| from == focus || key.target() == focus).then_some((from, key)))
    })
}

#[derive(Clone, Debug)]
pub(crate) struct RelatedObject {
    pub object: Object,
    inbound: bool,
    outbound: bool,
}

impl RelatedObject {
    pub fn detail(&self) -> &'static str {
        match (self.inbound, self.outbound) {
            (true, true) => "References each other",
            (true, false) => "References the current object",
            (false, true) => "Referenced by the current object",
            (false, false) => "",
        }
    }
}

pub(crate) fn related_objects(snapshot: &CatalogSnapshot, selected: &Object) -> Vec<RelatedObject> {
    let focus = object_key(selected);
    let mut peers = BTreeMap::<TableKey<'_>, (bool, bool)>::new();
    for (source, foreign_key) in edges(snapshot, Some(selected)) {
        let target = foreign_key.target();
        if source != focus {
            peers.entry(source).or_default().0 = true;
        }
        if target != focus {
            peers.entry(target).or_default().1 = true;
        }
    }
    let mut available = snapshot
        .tables
        .iter()
        .filter_map(|table| {
            let (inbound, outbound) = peers.remove(&object_key(&table.object))?;
            Some(RelatedObject { object: table.object.clone(), inbound, outbound })
        })
        .collect::<Vec<_>>();
    available.sort_by(|a, b| a.object.cmp(&b.object));
    available
}

/// Builds an accessible grid of foreign-key constraints and ordered column mappings.
pub(crate) fn relationships(snapshot: &CatalogSnapshot, selected: Option<&Object>) -> Grid {
    let mut output = Preview::new(&["Constraint", "Source", "Source columns", "Target", "Target columns", "On update", "On delete", "Match"]);
    for (from, key) in edges(snapshot, selected) {
        output.row(&[
            &key.name,
            &object_name(from),
            &key.columns_from(),
            &object_name(key.target()),
            &key.columns_to(),
            &key.on_update,
            &key.on_delete,
            &key.match_type,
        ]);
    }
    output.finish()
}

/// Renders foreign-key direction as Mermaid without inferring relationship cardinality.
pub(crate) fn mermaid(snapshot: &CatalogSnapshot, selected: Option<&Object>) -> Result<String> {
    let too_large = || Error::Invalid("The relationship diagram is too large. Select one table to narrow it.".into());
    let all_edges: Vec<_> = edges(snapshot, selected).take(MAX_DIAGRAM_EDGES + 1).collect();
    if all_edges.len() > MAX_DIAGRAM_EDGES {
        return Err(too_large());
    }
    let mut entities: BTreeSet<_> = all_edges.iter().flat_map(|(source, key)| [*source, key.target()]).collect();
    match selected {
        Some(table) => {
            entities.insert(object_key(table));
        }
        None => {
            entities.extend(snapshot.tables.iter().map(|table| object_key(&table.object)));
        }
    }
    if entities.len() > MAX_DIAGRAM_NODES {
        return Err(too_large());
    }
    let ids: BTreeMap<_, _> = entities.into_iter().enumerate().map(|(index, name)| (name, index)).collect();
    let mut output = String::from("flowchart LR\n");
    if snapshot.relationships_limited {
        output.push_str("    %% Some foreign-key details are hidden from the current account.\n");
    }
    for (name, index) in &ids {
        let label = escape_mermaid(&object_name(*name));
        let _ = writeln!(output, "    t{index}[\"{label}\"]");
    }
    for (source, key) in all_edges {
        let from = ids[&source];
        let to = ids[&key.target()];
        let label = escape_mermaid(&key.columns_from());
        let _ = writeln!(output, "    t{from} -->|\"{label}\"| t{to}");
    }
    if output.len() > MAX_DIAGRAM_BYTES {
        return Err(too_large());
    }
    Ok(output)
}

fn escape_mermaid(label: &str) -> String {
    let mut escaped = String::new();
    for character in label.chars() {
        if character.is_alphanumeric() || matches!(character, ' ' | '_' | '.' | ',' | '-') {
            escaped.push(character);
        } else if character.is_control() {
            escaped.push(' ');
        } else {
            let _ = write!(escaped, "#{};", u32::from(character));
        }
    }
    escaped
}

const DIAGRAM_NEIGHBORS_PER_SIDE: usize = 4;

#[derive(Debug)]
pub(crate) struct SchemaDiagram {
    pub svg: String,
    pub alt: String,
}

#[derive(Clone, Copy)]
enum DiagramSide {
    Inbound,
    Outbound,
}

impl DiagramSide {
    fn heading(self) -> &'static str {
        match self {
            Self::Inbound => "Referenced by",
            Self::Outbound => "References",
        }
    }

    fn x(self) -> u16 {
        match self {
            Self::Inbound => 16,
            Self::Outbound => 524,
        }
    }

    fn color(self) -> &'static str {
        match self {
            Self::Inbound => "#7cc6ee",
            Self::Outbound => "#f3b57d",
        }
    }
}

/// Draws the selected object's visible neighborhood as a self-contained image.
pub(crate) fn diagram_svg(snapshot: &CatalogSnapshot, selected: &Object) -> Option<SchemaDiagram> {
    let focus = object_key(selected);
    let mut inbound = BTreeMap::new();
    let mut outbound = BTreeMap::new();
    let mut self_references = 0;
    for (source, key) in edges(snapshot, Some(selected)) {
        let target = key.target();
        if source == focus && target == focus {
            self_references += 1;
        } else if source == focus {
            *outbound.entry(target).or_insert(0) += 1;
        } else {
            *inbound.entry(source).or_insert(0) += 1;
        }
    }
    if inbound.is_empty() && outbound.is_empty() && self_references == 0 {
        return None;
    }

    let peers = inbound.len().max(outbound.len()).min(DIAGRAM_NEIGHBORS_PER_SIDE);
    let height = diagram_height(peers, inbound.len() > DIAGRAM_NEIGHBORS_PER_SIDE || outbound.len() > DIAGRAM_NEIGHBORS_PER_SIDE);
    let center = height / 2 + 4;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="{height}" viewBox="0 0 720 {height}" role="img"><defs>
<marker id="in-arrow" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto" markerUnits="userSpaceOnUse"><path d="M0 0 L7 3.5 L0 7 Z" fill="#7cc6ee"/></marker>
<marker id="out-arrow" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto" markerUnits="userSpaceOnUse"><path d="M0 0 L7 3.5 L0 7 Z" fill="#f3b57d"/></marker>
</defs><rect width="720" height="{height}" rx="13" fill="#101922" stroke="#354556"/>"##
    );
    draw_peers(&mut svg, center, DiagramSide::Inbound, &inbound);
    draw_peers(&mut svg, center, DiagramSide::Outbound, &outbound);
    if self_references > 0 {
        let upper = center - 36;
        let loop_y = upper - 19;
        let _ = write!(
            svg,
            r##"<path d="M380 {upper} C410 {loop_y} 310 {loop_y} 341 {upper}" fill="none" stroke="#f3b57d" stroke-width="1.5" marker-end="url(#out-arrow)"/>"##
        );
    }
    let detail = if self_references > 0 {
        format!("{} self {}", self_references, if self_references == 1 { "reference" } else { "references" })
    } else {
        selected.kind.clone()
    };
    draw_entity(&mut svg, 258, center - 34, focus, &detail, EntityCard::Focus);
    svg.push_str("</svg>");

    let selected_name = abbreviate_diagram_label(&object_name(focus), 58);
    let tables = |count| if count == 1 { "table" } else { "tables" };
    let references = if self_references == 1 { "reference" } else { "references" };
    let mut alt = format!(
        "Foreign keys for {selected_name}. {} referencing {}, {} referenced {}, and {self_references} self {references}. Full column mappings appear in the table.",
        inbound.len(),
        tables(inbound.len()),
        outbound.len(),
        tables(outbound.len())
    );
    if snapshot.relationships_limited {
        alt.push_str(" Some foreign-key details are hidden from the current account.");
    }
    Some(SchemaDiagram { svg, alt })
}

fn diagram_height(visible_peers: usize, overflow: bool) -> u16 {
    let peers = u16::try_from(visible_peers).unwrap_or_default();
    (40 + peers * 57 + if overflow { 23 } else { 7 }).max(157)
}

fn draw_peers(svg: &mut String, center: u16, side: DiagramSide, peers: &BTreeMap<TableKey<'_>, usize>) {
    if peers.is_empty() {
        return;
    }
    let x = side.x();
    let heading = side.heading();
    let color = side.color();
    let _ = write!(svg, r#"<text x="{x}" y="24" fill="{color}" font-family="sans-serif" font-size="12" font-weight="700">{heading}</text>"#);
    let count = peers.len().min(DIAGRAM_NEIGHBORS_PER_SIDE);
    let mut top = center.saturating_sub(u16::try_from(count).unwrap_or_default() * 57 / 2).max(34);
    for (&entity, &keys) in peers.iter().take(DIAGRAM_NEIGHBORS_PER_SIDE) {
        let peer_y = top + 27;
        let (start_x, start_y, bend_x, end_x, end_y, arrow) = match side {
            DiagramSide::Inbound => (x + 182, peer_y, 228, 256, center, "in-arrow"),
            DiagramSide::Outbound => (464, center, 493, x - 2, peer_y, "out-arrow"),
        };
        let _ = write!(
            svg,
            r#"<path d="M{start_x} {start_y} C{bend_x} {start_y} {bend_x} {end_y} {end_x} {end_y}" fill="none" stroke="{color}" stroke-width="1.5" marker-end="url(#{arrow})"/>"#
        );
        let detail = if keys == 1 { "1 foreign key".to_owned() } else { format!("{keys} foreign keys") };
        draw_entity(svg, x, top, entity, &detail, EntityCard::Peer);
        top += 57;
    }
    if peers.len() > count {
        let remaining = peers.len() - count;
        let y = top + 11;
        let _ = write!(svg, r##"<text x="{x}" y="{y}" fill="#adbdcc" font-family="sans-serif" font-size="12">+{remaining} more tables</text>"##);
    }
}

enum EntityCard {
    Focus,
    Peer,
}

fn draw_entity(svg: &mut String, x: u16, y: u16, entity: TableKey<'_>, detail: &str, card: EntityCard) {
    let (width, height, title_y, surface, outline) = match card {
        EntityCard::Focus => (204, 68, 22, "#173747", "#6db9db"),
        EntityCard::Peer => (180, 49, 20, "#172634", "#3a5367"),
    };
    let (schema, name) = entity;
    let title = xml_text(&abbreviate_diagram_label(name, 19));
    let description = if schema.is_empty() || matches!(card, EntityCard::Focus) { detail.to_owned() } else { format!("{schema} · {detail}") };
    let description = xml_text(&abbreviate_diagram_label(&description, 24));
    let text_width = width - 22;
    let detail_y = title_y + 16;
    let left = x + 11;
    let _ = write!(
        svg,
        r##"<rect x="{x}" y="{y}" width="{width}" height="{height}" fill="{surface}" stroke="{outline}" rx="8"/>
<svg x="{left}" y="{y}" width="{text_width}" height="{height}" overflow="hidden">
<text x="0" y="{title_y}" fill="#f0f5fa" font-family="monospace" font-size="13" font-weight="700">{title}</text>
<text x="0" y="{detail_y}" fill="#adbdcc" font-family="sans-serif" font-size="11">{description}</text>"##
    );
    if matches!(card, EntityCard::Focus) && !schema.is_empty() {
        let schema = xml_text(&abbreviate_diagram_label(schema, 24));
        let _ = write!(svg, r##"<text x="0" y="54" fill="#adbdcc" font-family="sans-serif" font-size="11">{schema}</text>"##);
    }
    svg.push_str("</svg>");
}

fn abbreviate_diagram_label(label: &str, limit: usize) -> String {
    let mut text = String::new();
    for (index, character) in label.chars().enumerate() {
        if index == limit {
            text.push('…');
            break;
        }
        if character.is_control()
            || matches!(
                character,
                '\u{200B}'..='\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2060}'..='\u{2064}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{061C}'
                    | '\u{FEFF}'
                    | '\u{00AD}'
                    | '\u{FFFE}'
                    | '\u{FFFF}'
            )
        {
            text.push(' ');
        } else {
            text.push(character);
        }
    }
    text
}

fn xml_text(label: &str) -> String {
    let mut escaped = String::new();
    for character in label.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn snapshot(engine: &str, tables: Vec<Value>) -> CatalogSnapshot {
        serde_json::from_value(json!({ "engine": engine, "tables": tables })).unwrap()
    }

    fn table(schema: &str, name: &str, columns: Vec<Value>, foreign_keys: Vec<Value>, facets: Value) -> Value {
        json!({
            "object": {"schema": schema, "name": name, "kind": "table"},
            "columns": columns,
            "facets": facets,
            "foreign_keys": foreign_keys
        })
    }

    fn column(name: &str, data_type: &str) -> Value {
        json!({"name":name, "type":data_type, "nullable":false, "default":null, "primary_key":0, "options":""})
    }

    fn foreign_key(schema: &str, name: &str) -> Value {
        json!({
            "name":"fk_parent",
            "target_schema":schema,
            "target_name":name,
            "columns":[{"from":"tenant_id","to":"tenant"},{"from":"ref","to":"id"}],
            "on_update":"NO ACTION",
            "on_delete":"CASCADE",
            "match":"SIMPLE"
        })
    }

    #[test]
    fn compares_catalog_parts_and_reports_unavailable_definitions() {
        let current = snapshot(
            "postgres",
            vec![
                table(
                    "public",
                    "orders",
                    vec![column("id", "integer"), column("status", "text"), column("old", "text")],
                    Vec::new(),
                    json!({ "index orders_idx": "first", "object definition": "" }),
                ),
                table("public", "obsolete", Vec::new(), Vec::new(), json!({})),
            ],
        );
        let comparison = snapshot(
            "postgres",
            vec![
                table(
                    "public",
                    "orders",
                    vec![column("status", "varchar"), column("id", "integer"), column("new", "text")],
                    Vec::new(),
                    json!({ "index orders_idx": "second", "object definition": "" }),
                ),
                table("public", "replacement", Vec::new(), Vec::new(), json!({})),
            ],
        );
        let results = compare(&current, &comparison).unwrap();
        let summary: Vec<_> = results.rows.iter().map(|row| (row[0].text.as_str(), row[1].text.as_str(), row[2].text.as_str())).collect();
        assert_eq!(
            summary,
            [
                ("public.obsolete", "Object", "Current only"),
                ("public.orders", "Column new", "Comparison only"),
                ("public.orders", "Column old", "Current only"),
                ("public.orders", "Column status", "Changed"),
                ("public.orders", "Shared column order", "Changed"),
                ("public.orders", "index orders_idx", "Changed"),
                ("public.orders", "object definition", "Definition unavailable"),
                ("public.replacement", "Object", "Comparison only"),
            ]
        );
    }

    #[test]
    fn mysql_uses_relative_database_names_for_local_objects_and_references() {
        let make = |schema: &str, target_schema: &str| {
            snapshot("mysql", vec![table(schema, "orders", Vec::new(), vec![foreign_key(target_schema, "tenant")], json!({}))])
        };
        let current = make("stage", "stage");
        let comparison = make("prod", "prod");
        assert!(compare(&current, &comparison).unwrap().rows.is_empty());

        let external = make("prod", "another_db");
        let differences = compare(&current, &external).unwrap();
        assert_eq!(differences.rows.len(), 1);
        assert_eq!(differences.rows[0][1].text, "Foreign keys");
    }

    #[test]
    fn selected_relationships_include_outbound_and_inbound_keys_and_escape_mermaid_labels() {
        let unusual_name = "tenant\"]\nclick x";
        let mut snapshot = snapshot(
            "postgres",
            vec![
                table("public", "orders", Vec::new(), vec![foreign_key("public", unusual_name)], json!({})),
                table("public", unusual_name, Vec::new(), vec![foreign_key("public", "region")], json!({})),
                table("public", "other", Vec::new(), vec![foreign_key("public", "region")], json!({})),
            ],
        );
        let focused = Object { schema: "public".into(), name: unusual_name.into(), kind: "table".into() };
        let grid = relationships(&snapshot, Some(&focused));
        assert_eq!(grid.rows.len(), 2);
        assert_eq!(grid.rows[0][2].text, "tenant_id, ref");
        assert_eq!(grid.rows[0][4].text, "tenant, id");
        let peers = related_objects(&snapshot, &focused);
        assert_eq!(peers.len(), 1, "the unlisted target is not openable");
        assert_eq!(peers[0].object.name, "orders");
        assert_eq!(peers[0].detail(), "References the current object");
        let diagram = mermaid(&snapshot, Some(&focused)).unwrap();
        assert_eq!(diagram.lines().count(), 6);
        assert!(diagram.contains("tenant#34;#93; click x"));
        assert!(!diagram.contains("public.other"));

        snapshot.relationships_limited = true;
        let diagram = mermaid(&snapshot, Some(&focused)).unwrap();
        assert!(diagram.contains("%% Some foreign-key details are hidden from the current account."));
        assert!(diagram_svg(&snapshot, &focused).unwrap().alt.contains("Some foreign-key details are hidden from the current account."));
    }

    #[test]
    fn schema_preview_reports_excess_rows() {
        let empty = snapshot("sqlite", Vec::new());
        let comparison = snapshot("sqlite", (0..=PREVIEW_ROWS).map(|index| table("", &format!("t{index}"), Vec::new(), Vec::new(), json!({}))).collect());
        let grid = compare(&empty, &comparison).unwrap();
        assert_eq!(grid.rows.len(), PREVIEW_ROWS);
        assert!(grid.more_rows);
    }

    #[test]
    fn inline_diagram_bounds_nodes_and_summarizes_inbound_outbound_and_self_links() {
        let unusual = "<&\"focus\u{200b}";
        let mut tables = vec![table("public", unusual, Vec::new(), vec![foreign_key("public", unusual), foreign_key("public", "region")], json!({}))];
        tables.extend((0..6).map(|index| table("public", &format!("child{index}"), Vec::new(), vec![foreign_key("public", unusual)], json!({}))));
        let snapshot = snapshot("postgres", tables);
        let focus = Object { schema: "public".into(), name: unusual.into(), kind: "table".into() };
        let image = diagram_svg(&snapshot, &focus).unwrap();
        assert!(image.svg.starts_with("<svg xmlns="));
        assert!(image.svg.contains("&lt;&amp;&quot;focus "));
        assert!(image.svg.contains("Referenced by"));
        assert!(image.svg.contains("References"));
        assert!(image.svg.contains("1 self reference"));
        assert!(image.svg.contains("+2 more tables"));
        assert!(!image.svg.contains("child4"));
        assert!(!image.svg.contains("href="));
        assert!(!image.svg.contains('\u{200b}'));
        assert!(!image.alt.contains('\u{200b}'));
        assert!(image.alt.contains("6 referencing tables, 1 referenced table, and 1 self reference."));
        assert!(image.alt.chars().count() <= 256);
    }

    #[test]
    fn inline_diagram_without_visible_links_has_no_image() {
        let snapshot = snapshot("sqlite", vec![table("", "isolated", Vec::new(), Vec::new(), json!({}))]);
        let focus = Object { schema: String::new(), name: "isolated".into(), kind: "table".into() };
        assert!(diagram_svg(&snapshot, &focus).is_none());
    }
}
