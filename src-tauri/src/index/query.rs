use std::collections::HashMap;

use anyhow::Result;
use chrono::{Local, NaiveDate, TimeZone};
use rusqlite::types::Value;
use rusqlite::{params_from_iter, Connection};
use serde::{Deserialize, Serialize};

use crate::index::fields::{
    self, BoolFilter, DateFilter, ListFilter, NumberFilter, QueryFilters, SizeFilter,
};
use crate::prompt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    #[default]
    Relevance,
    Mtime,
    Path,
    Rating,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TagMode {
    #[default]
    Any,
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchParams {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub sampler: Option<String>,
    #[serde(default)]
    pub has_workflow: bool,
    #[serde(default)]
    pub rating: Option<u8>,
    #[serde(default)]
    pub min_rating: Option<u8>,
    #[serde(default)]
    pub unrated: bool,
    #[serde(default)]
    pub prompt_hash: Option<String>,
    #[serde(default)]
    pub loras: Vec<String>,
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default)]
    pub parse_statuses: Vec<String>,
    #[serde(default)]
    pub date_from: Option<String>,
    #[serde(default)]
    pub date_to: Option<String>,
    #[serde(default)]
    pub width_min: Option<u32>,
    #[serde(default)]
    pub width_max: Option<u32>,
    #[serde(default)]
    pub height_min: Option<u32>,
    #[serde(default)]
    pub height_max: Option<u32>,
    #[serde(default)]
    pub steps_min: Option<i64>,
    #[serde(default)]
    pub steps_max: Option<i64>,
    #[serde(default)]
    pub cfg_min: Option<f64>,
    #[serde(default)]
    pub cfg_max: Option<f64>,
    #[serde(default)]
    pub tag_ids: Vec<i64>,
    #[serde(default)]
    pub tag_mode: TagMode,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub album_id: Option<i64>,
    #[serde(default = "default_count_total")]
    pub count_total: bool,
    #[serde(default)]
    pub sort: Sort,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "default_limit")]
    pub limit: u32,
    #[serde(default)]
    pub cursor: Option<SearchCursor>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchCursor {
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub mtime_ns: i64,
    #[serde(default)]
    pub stars: i64,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            query: String::new(),
            model: None,
            sampler: None,
            has_workflow: false,
            rating: None,
            min_rating: None,
            unrated: false,
            prompt_hash: None,
            loras: Vec::new(),
            formats: Vec::new(),
            parse_statuses: Vec::new(),
            date_from: None,
            date_to: None,
            width_min: None,
            width_max: None,
            height_min: None,
            height_max: None,
            steps_min: None,
            steps_max: None,
            cfg_min: None,
            cfg_max: None,
            tag_ids: Vec::new(),
            tag_mode: TagMode::Any,
            favorite: false,
            album_id: None,
            count_total: true,
            sort: Sort::Relevance,
            offset: 0,
            limit: 200,
            cursor: None,
        }
    }
}

fn default_limit() -> u32 {
    200
}

fn default_count_total() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRow {
    pub id: i64,
    pub rel_path: String,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub parse_status: String,
    pub model_name: Option<String>,
    pub stars: Option<i64>,
    pub seed: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub items: Vec<ImageRow>,
    pub total: u64,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<SearchCursor>,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterOptions {
    pub models: Vec<String>,
    pub samplers: Vec<String>,
    pub loras: Vec<String>,
    pub formats: Vec<String>,
    pub parse_statuses: Vec<String>,
    pub unrated: u64,
    pub stars_exact: [u64; 5],
    pub stars_min: [u64; 5],
}

/// 与评级无关的筛选项，只在图片集合/索引内容变化时失效。
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterFacets {
    pub models: Vec<String>,
    pub samplers: Vec<String>,
    pub loras: Vec<String>,
    pub formats: Vec<String>,
    pub parse_statuses: Vec<String>,
}

/// 与评级相关的计数，评级变化时需要单独刷新。
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RatingCounts {
    pub unrated: u64,
    pub stars_exact: [u64; 5],
    pub stars_min: [u64; 5],
}

impl FilterOptions {
    pub fn from_parts(facets: FilterFacets, counts: RatingCounts) -> Self {
        Self {
            models: facets.models,
            samplers: facets.samplers,
            loras: facets.loras,
            formats: facets.formats,
            parse_statuses: facets.parse_statuses,
            unrated: counts.unrated,
            stars_exact: counts.stars_exact,
            stars_min: counts.stars_min,
        }
    }
}

#[derive(Debug)]
struct QueryTerm {
    tokens: Vec<String>,
    phrase: bool,
    exclude: bool,
}

struct QueryParts {
    has_fts: bool,
    need_rating: bool,
    from: String,
    from_count: String,
    where_sql: String,
    values: Vec<Value>,
}

fn build_query_parts(params: &SearchParams, include_stars: bool) -> (QueryParts, Vec<String>) {
    let parsed = fields::parse_query(&params.query);
    let mut filters = parsed.filters;
    merge_params(&mut filters, params);

    let (positive_expr, negative_expr) = build_fts_query(&parsed.fts, &filters.loras);
    let (match_expr, exclude_expr) = match (positive_expr, negative_expr) {
        // FTS5 原生支持 NOT，合并后避免一次额外的 NOT IN 子查询。
        (Some(positive), Some(negative)) => (Some(format!("({positive}) NOT ({negative})")), None),
        (positive, negative) => (positive, negative),
    };
    let has_fts = match_expr.is_some();
    let need_rating = include_stars
        || !filters.ratings.is_empty()
        || filters.unrated
        || params.sort == Sort::Rating;
    // COUNT 不输出 stars、也不排序，只有评级筛选才需要 join。
    let need_rating_filter = !filters.ratings.is_empty() || filters.unrated;

    let mut base_from = String::from("FROM image i");
    if has_fts {
        base_from.push_str(" JOIN image_fts ON image_fts.rowid = i.id");
    }
    let from = if need_rating {
        format!("{base_from} LEFT JOIN image_rating r ON r.rel_path = i.rel_path")
    } else {
        base_from.clone()
    };
    let from_count = if need_rating_filter {
        format!("{base_from} LEFT JOIN image_rating r ON r.rel_path = i.rel_path")
    } else {
        base_from
    };

    let mut values: Vec<Value> = Vec::new();
    let mut clauses = vec!["i.deleted_at IS NULL".to_string()];
    if let Some(expr) = &match_expr {
        clauses.push(format!(
            "image_fts MATCH {}",
            bind(&mut values, Value::Text(expr.clone()))
        ));
    }
    if let Some(expr) = &exclude_expr {
        clauses.push(format!(
            "i.id NOT IN (SELECT rowid FROM image_fts WHERE image_fts MATCH {})",
            bind(&mut values, Value::Text(expr.clone()))
        ));
    }

    for filter in &filters.models {
        clauses.push(list_clause("i.model_name", filter, &mut values));
    }
    for filter in &filters.samplers {
        clauses.push(list_clause("i.sampler", filter, &mut values));
    }
    for filter in &filters.formats {
        let filter = expanded_format_filter(filter);
        clauses.push(list_clause("i.format", &filter, &mut values));
    }
    for filter in &filters.statuses {
        clauses.push(list_clause("i.parse_status", filter, &mut values));
    }
    for filter in &filters.seeds {
        clauses.push(number_clause_i64("i.seed", filter, &mut values));
    }
    for filter in &filters.steps {
        clauses.push(number_clause_i64("i.steps", filter, &mut values));
    }
    for filter in &filters.cfg {
        clauses.push(number_clause_f64("i.cfg", filter, &mut values));
    }
    for filter in &filters.ratings {
        clauses.push(number_clause_i64("r.stars", filter, &mut values));
    }
    if filters.unrated {
        clauses.push("r.stars IS NULL".to_string());
    }
    for filter in &filters.dates {
        clauses.push(date_clause("i.mtime_ns", filter, &mut values));
    }
    for filter in &filters.sizes {
        clauses.push(size_clause(filter, &mut values));
    }
    for filter in &filters.has_workflow {
        clauses.push(bool_clause(
            "i.has_workflow = 1",
            "i.has_workflow = 0",
            filter,
        ));
    }
    for filter in &filters.has_lora {
        clauses.push(bool_clause(
            "(i.loras IS NOT NULL AND i.loras <> '')",
            "(i.loras IS NULL OR i.loras = '')",
            filter,
        ));
    }
    for filter in &filters.has_error {
        clauses.push(bool_clause(
            "i.parse_status = 'error'",
            "i.parse_status <> 'error'",
            filter,
        ));
    }
    if let Some(hash) = non_empty(&params.prompt_hash) {
        clauses.push(format!(
            "i.prompt_hash = {}",
            bind(&mut values, Value::Text(hash.to_string()))
        ));
    }
    if !params.tag_ids.is_empty() {
        let mut tag_ids = params.tag_ids.clone();
        tag_ids.sort_unstable();
        tag_ids.dedup();
        let placeholders = tag_ids
            .iter()
            .map(|id| bind(&mut values, Value::Integer(*id)))
            .collect::<Vec<_>>()
            .join(",");
        match params.tag_mode {
            TagMode::Any => clauses.push(format!(
                "EXISTS (SELECT 1 FROM image_tag it \
                 WHERE it.rel_path = i.rel_path AND it.tag_id IN ({placeholders}))"
            )),
            TagMode::All => clauses.push(format!(
                "(SELECT COUNT(DISTINCT it.tag_id) FROM image_tag it \
                 WHERE it.rel_path = i.rel_path AND it.tag_id IN ({placeholders})) = {}",
                tag_ids.len()
            )),
        }
    }
    if params.favorite {
        clauses.push(
            "EXISTS (SELECT 1 FROM image_favorite f WHERE f.rel_path = i.rel_path)".to_string(),
        );
    }
    if let Some(album_id) = params.album_id {
        clauses.push(format!(
            "EXISTS (SELECT 1 FROM album_image ai \
             WHERE ai.rel_path = i.rel_path AND ai.album_id = {})",
            bind(&mut values, Value::Integer(album_id))
        ));
    }

    (
        QueryParts {
            has_fts,
            need_rating,
            from,
            from_count,
            where_sql: clauses.join(" AND "),
            values,
        },
        parsed.warnings,
    )
}

fn merge_params(filters: &mut QueryFilters, params: &SearchParams) {
    if let Some(model) = non_empty(&params.model) {
        filters
            .models
            .push(list_filter(vec![model.to_string()], false));
    }
    if let Some(sampler) = non_empty(&params.sampler) {
        filters
            .samplers
            .push(list_filter(vec![sampler.to_string()], false));
    }
    if !params.loras.is_empty() {
        filters.loras.push(list_filter(params.loras.clone(), false));
    }
    if !params.formats.is_empty() {
        filters
            .formats
            .push(list_filter(params.formats.clone(), false));
    }
    if !params.parse_statuses.is_empty() {
        filters
            .statuses
            .push(list_filter(params.parse_statuses.clone(), false));
    }
    if params.has_workflow {
        filters.has_workflow.push(BoolFilter { exclude: false });
    }
    if let Some(rating) = params.rating.filter(|value| (1..=5).contains(value)) {
        filters.ratings.push(NumberFilter {
            min: Some(i64::from(rating)),
            max: Some(i64::from(rating)),
            min_inclusive: true,
            max_inclusive: true,
            exclude: false,
        });
    }
    if let Some(min_rating) = params.min_rating.filter(|value| (1..=5).contains(value)) {
        filters.ratings.push(NumberFilter {
            min: Some(i64::from(min_rating)),
            max: None,
            min_inclusive: true,
            max_inclusive: true,
            exclude: false,
        });
    }
    if params.unrated {
        filters.unrated = true;
    }
    if params.date_from.is_some() || params.date_to.is_some() {
        filters.dates.push(DateFilter {
            from: params.date_from.clone(),
            from_inclusive: true,
            to: params.date_to.clone(),
            to_inclusive: true,
            exclude: false,
        });
    }
    if params.width_min.is_some()
        || params.width_max.is_some()
        || params.height_min.is_some()
        || params.height_max.is_some()
    {
        filters.sizes.push(SizeFilter {
            width_min: params.width_min,
            width_max: params.width_max,
            width_min_inclusive: true,
            width_max_inclusive: true,
            height_min: params.height_min,
            height_max: params.height_max,
            height_min_inclusive: true,
            height_max_inclusive: true,
            exclude: false,
        });
    }
    if params.steps_min.is_some() || params.steps_max.is_some() {
        filters.steps.push(NumberFilter {
            min: params.steps_min,
            max: params.steps_max,
            min_inclusive: true,
            max_inclusive: true,
            exclude: false,
        });
    }
    if params.cfg_min.is_some() || params.cfg_max.is_some() {
        filters.cfg.push(NumberFilter {
            min: params.cfg_min,
            max: params.cfg_max,
            min_inclusive: true,
            max_inclusive: true,
            exclude: false,
        });
    }
}

fn list_filter(values: Vec<String>, exclude: bool) -> ListFilter {
    ListFilter {
        values,
        exclude,
        exact: true,
    }
}

fn list_clause(column: &str, filter: &ListFilter, values: &mut Vec<Value>) -> String {
    if filter.exact {
        let placeholders = filter
            .values
            .iter()
            .map(|value| bind(values, Value::Text(value.clone())))
            .collect::<Vec<_>>()
            .join(",");
        if filter.exclude {
            format!("({column} IS NULL OR {column} NOT IN ({placeholders}))")
        } else {
            format!("{column} IN ({placeholders})")
        }
    } else {
        let conditions = filter
            .values
            .iter()
            .map(|value| {
                format!(
                    "{column} LIKE {}",
                    bind(values, Value::Text(format!("%{value}%")))
                )
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        if filter.exclude {
            format!("({column} IS NULL OR NOT ({conditions}))")
        } else {
            format!("({conditions})")
        }
    }
}

fn expanded_format_filter(filter: &ListFilter) -> ListFilter {
    let mut values = Vec::new();
    for value in &filter.values {
        let value = value.to_ascii_lowercase();
        if value == "jpg" || value == "jpeg" {
            for item in ["jpg", "jpeg"] {
                if !values.iter().any(|existing| existing == item) {
                    values.push(item.to_string());
                }
            }
        } else if !values.iter().any(|existing| existing == &value) {
            values.push(value);
        }
    }
    ListFilter {
        values,
        exclude: filter.exclude,
        exact: filter.exact,
    }
}

fn number_clause_i64(column: &str, filter: &NumberFilter<i64>, values: &mut Vec<Value>) -> String {
    let mut conditions = Vec::new();
    if let Some(min) = filter.min {
        conditions.push(format!(
            "{column} {} {}",
            if filter.min_inclusive { ">=" } else { ">" },
            bind(values, Value::Integer(min))
        ));
    }
    if let Some(max) = filter.max {
        conditions.push(format!(
            "{column} {} {}",
            if filter.max_inclusive { "<=" } else { "<" },
            bind(values, Value::Integer(max))
        ));
    }
    wrap_exclude(column, &filter.exclude, &conditions)
}

fn number_clause_f64(column: &str, filter: &NumberFilter<f64>, values: &mut Vec<Value>) -> String {
    let mut conditions = Vec::new();
    if let Some(min) = filter.min {
        conditions.push(format!(
            "{column} {} {}",
            if filter.min_inclusive { ">=" } else { ">" },
            bind(values, Value::Real(min))
        ));
    }
    if let Some(max) = filter.max {
        conditions.push(format!(
            "{column} {} {}",
            if filter.max_inclusive { "<=" } else { "<" },
            bind(values, Value::Real(max))
        ));
    }
    wrap_exclude(column, &filter.exclude, &conditions)
}

fn wrap_exclude(column: &str, exclude: &bool, conditions: &[String]) -> String {
    let condition = conditions.join(" AND ");
    if *exclude {
        format!("({column} IS NULL OR NOT ({condition}))")
    } else {
        condition
    }
}

fn local_day_start_ns(day: &str) -> Option<i64> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let naive = date.and_hms_opt(0, 0, 0)?;
    Local
        .from_local_datetime(&naive)
        .earliest()?
        .timestamp_nanos_opt()
}

fn local_next_day_start_ns(day: &str) -> Option<i64> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let next = date.succ_opt()?;
    let naive = next.and_hms_opt(0, 0, 0)?;
    Local
        .from_local_datetime(&naive)
        .earliest()?
        .timestamp_nanos_opt()
}

fn date_clause(column: &str, filter: &DateFilter, values: &mut Vec<Value>) -> String {
    let legacy_expression = format!("date({column} / 1000000000, 'unixepoch', 'localtime')");
    let mut conditions = Vec::new();
    if let Some(from) = &filter.from {
        if filter.from_inclusive {
            if let Some(start) = local_day_start_ns(from) {
                let bound = bind(values, Value::Integer(start));
                conditions.push(format!("{column} >= {bound}"));
            } else {
                let bound = bind(values, Value::Text(from.clone()));
                conditions.push(format!("{legacy_expression} >= {bound}"));
            }
        } else if let Some(next) = local_next_day_start_ns(from) {
            let bound = bind(values, Value::Integer(next));
            conditions.push(format!("{column} >= {bound}"));
        } else {
            let bound = bind(values, Value::Text(from.clone()));
            conditions.push(format!("{legacy_expression} > {bound}"));
        }
    }
    if let Some(to) = &filter.to {
        if filter.to_inclusive {
            if let Some(next) = local_next_day_start_ns(to) {
                let bound = bind(values, Value::Integer(next));
                conditions.push(format!("{column} < {bound}"));
            } else {
                let bound = bind(values, Value::Text(to.clone()));
                conditions.push(format!("{legacy_expression} <= {bound}"));
            }
        } else if let Some(start) = local_day_start_ns(to) {
            let bound = bind(values, Value::Integer(start));
            conditions.push(format!("{column} < {bound}"));
        } else {
            let bound = bind(values, Value::Text(to.clone()));
            conditions.push(format!("{legacy_expression} < {bound}"));
        }
    }
    let condition = conditions.join(" AND ");
    if filter.exclude {
        format!("NOT ({condition})")
    } else {
        condition
    }
}

fn size_clause(filter: &SizeFilter, values: &mut Vec<Value>) -> String {
    let mut conditions = Vec::new();
    if let Some(min) = filter.width_min {
        conditions.push(format!(
            "i.width {} {}",
            if filter.width_min_inclusive {
                ">="
            } else {
                ">"
            },
            bind(values, Value::Integer(i64::from(min)))
        ));
    }
    if let Some(max) = filter.width_max {
        conditions.push(format!(
            "i.width {} {}",
            if filter.width_max_inclusive {
                "<="
            } else {
                "<"
            },
            bind(values, Value::Integer(i64::from(max)))
        ));
    }
    if let Some(min) = filter.height_min {
        conditions.push(format!(
            "i.height {} {}",
            if filter.height_min_inclusive {
                ">="
            } else {
                ">"
            },
            bind(values, Value::Integer(i64::from(min)))
        ));
    }
    if let Some(max) = filter.height_max {
        conditions.push(format!(
            "i.height {} {}",
            if filter.height_max_inclusive {
                "<="
            } else {
                "<"
            },
            bind(values, Value::Integer(i64::from(max)))
        ));
    }
    let condition = conditions.join(" AND ");
    if filter.exclude {
        format!("(i.width IS NULL OR i.height IS NULL OR NOT ({condition}))")
    } else {
        condition
    }
}

fn bool_clause(include: &str, exclude: &str, filter: &BoolFilter) -> String {
    if filter.exclude {
        exclude.to_string()
    } else {
        include.to_string()
    }
}

pub fn list_ids(conn: &Connection, params: &SearchParams) -> Result<Vec<i64>> {
    let (
        QueryParts {
            from,
            where_sql,
            values,
            ..
        },
        _,
    ) = build_query_parts(params, false);
    let sql = format!("SELECT i.id {from} WHERE {where_sql} ORDER BY i.id");
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map(params_from_iter(values.iter()), |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn search(conn: &Connection, params: &SearchParams) -> Result<SearchResult> {
    let (
        QueryParts {
            has_fts,
            need_rating,
            from,
            from_count,
            where_sql,
            values,
        },
        warnings,
    ) = build_query_parts(params, true);

    let total: i64 = if params.count_total {
        let count_sql = format!("SELECT COUNT(*) {from_count} WHERE {where_sql}");
        let mut statement = conn.prepare_cached(&count_sql)?;
        statement.query_row(params_from_iter(values.iter()), |row| row.get(0))?
    } else {
        0
    };

    if params.cursor.is_some() && params.sort == Sort::Relevance {
        return Err(anyhow::anyhow!("相关度排序暂不支持游标分页"));
    }

    let order_sql = match params.sort {
        Sort::Mtime => "i.mtime_ns DESC, i.rel_path ASC, i.id ASC",
        Sort::Path => "i.rel_path ASC, i.id ASC",
        Sort::Rating => "COALESCE(r.stars, -1) DESC, i.mtime_ns DESC, i.rel_path ASC, i.id ASC",
        Sort::Relevance if has_fts => {
            "bm25(image_fts, 5.0, 1.0, 2.0, 2.0) ASC, i.rel_path ASC, i.id ASC"
        }
        Sort::Relevance => "i.rel_path ASC, i.id ASC",
    };

    let stars_expr = if need_rating { "r.stars" } else { "NULL" };
    let mut page_values = values.clone();
    let mut page_where = where_sql.clone();
    if let Some(cursor) = &params.cursor {
        let clause = cursor_clause(params.sort, cursor, &mut page_values)
            .ok_or_else(|| anyhow::anyhow!("该排序不支持游标分页"))?;
        page_where = format!("{where_sql} AND {clause}");
    }
    let limit = params.limit.clamp(1, 500);
    let limit_placeholder = bind(&mut page_values, Value::Integer(i64::from(limit)));
    let page_sql = if params.cursor.is_some() {
        format!(
            "SELECT i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                    i.parse_status, i.model_name,
                    {stars_expr} AS stars,
                    i.seed
             {from} WHERE {page_where}
             ORDER BY {order_sql} LIMIT {limit_placeholder}"
        )
    } else {
        let offset_placeholder = bind(&mut page_values, Value::Integer(i64::from(params.offset)));
        format!(
            "SELECT i.id, i.rel_path, i.file_size, i.mtime_ns, i.width, i.height,
                    i.parse_status, i.model_name,
                    {stars_expr} AS stars,
                    i.seed
             {from} WHERE {page_where}
             ORDER BY {order_sql} LIMIT {limit_placeholder} OFFSET {offset_placeholder}"
        )
    };

    let mut statement = conn.prepare_cached(&page_sql)?;
    let rows = statement.query_map(params_from_iter(page_values.iter()), |row| {
        Ok(ImageRow {
            id: row.get(0)?,
            rel_path: row.get(1)?,
            file_size: row.get(2)?,
            mtime_ns: row.get(3)?,
            width: row.get(4)?,
            height: row.get(5)?,
            parse_status: row.get(6)?,
            model_name: row.get(7)?,
            stars: row.get(8)?,
            seed: row.get(9)?,
        })
    })?;
    let items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let next_cursor = if items.len() == limit as usize {
        items.last().map(|item| SearchCursor {
            rel_path: item.rel_path.clone(),
            mtime_ns: item.mtime_ns,
            stars: item.stars.unwrap_or(-1),
        })
    } else {
        None
    };

    Ok(SearchResult {
        items,
        total: total.max(0) as u64,
        warnings,
        next_cursor,
    })
}

fn cursor_clause(sort: Sort, cursor: &SearchCursor, values: &mut Vec<Value>) -> Option<String> {
    match sort {
        Sort::Path => Some(format!(
            "i.rel_path > {}",
            bind(values, Value::Text(cursor.rel_path.clone()))
        )),
        Sort::Mtime => {
            let mtime_left = bind(values, Value::Integer(cursor.mtime_ns));
            let mtime_equal = bind(values, Value::Integer(cursor.mtime_ns));
            let path = bind(values, Value::Text(cursor.rel_path.clone()));
            Some(format!(
                "(i.mtime_ns < {mtime_left} OR (i.mtime_ns = {mtime_equal} AND i.rel_path > {path}))"
            ))
        }
        Sort::Rating => {
            let stars_less = bind(values, Value::Integer(cursor.stars));
            let stars_equal = bind(values, Value::Integer(cursor.stars));
            let mtime_less = bind(values, Value::Integer(cursor.mtime_ns));
            let mtime_equal = bind(values, Value::Integer(cursor.mtime_ns));
            let path = bind(values, Value::Text(cursor.rel_path.clone()));
            Some(format!(
                "(COALESCE(r.stars, -1) < {stars_less}
                  OR (COALESCE(r.stars, -1) = {stars_equal}
                    AND (i.mtime_ns < {mtime_less}
                      OR (i.mtime_ns = {mtime_equal} AND i.rel_path > {path}))))"
            ))
        }
        Sort::Relevance => None,
    }
}

pub fn filter_options(conn: &Connection) -> Result<FilterOptions> {
    Ok(FilterOptions::from_parts(
        filter_facets(conn)?,
        rating_counts(conn)?,
    ))
}

pub fn filter_facets(conn: &Connection) -> Result<FilterFacets> {
    Ok(FilterFacets {
        models: collect_column(conn, "model_name")?,
        samplers: collect_column(conn, "sampler")?,
        loras: collect_loras(conn)?,
        formats: collect_column(conn, "format")?,
        parse_statuses: collect_column(conn, "parse_status")?,
    })
}

pub fn rating_counts(conn: &Connection) -> Result<RatingCounts> {
    let mut statement = conn.prepare_cached(
        "SELECT
           COUNT(CASE WHEN r.stars IS NULL THEN 1 END),
           COUNT(CASE WHEN r.stars = 1 THEN 1 END),
           COUNT(CASE WHEN r.stars = 2 THEN 1 END),
           COUNT(CASE WHEN r.stars = 3 THEN 1 END),
           COUNT(CASE WHEN r.stars = 4 THEN 1 END),
           COUNT(CASE WHEN r.stars = 5 THEN 1 END)
         FROM image i
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL",
    )?;
    let (unrated, s1, s2, s3, s4, s5): (i64, i64, i64, i64, i64, i64) =
        statement.query_row([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })?;
    let stars_exact = [
        s1.max(0) as u64,
        s2.max(0) as u64,
        s3.max(0) as u64,
        s4.max(0) as u64,
        s5.max(0) as u64,
    ];
    let mut stars_min = [0u64; 5];
    let mut running = 0u64;
    for index in (0..5).rev() {
        running += stars_exact[index];
        stars_min[index] = running;
    }
    Ok(RatingCounts {
        unrated: unrated.max(0) as u64,
        stars_exact,
        stars_min,
    })
}

fn collect_loras(conn: &Connection) -> Result<Vec<String>> {
    let mut counts: HashMap<String, u64> = HashMap::new();
    let mut statement = conn.prepare_cached(
        "SELECT loras FROM image
         WHERE deleted_at IS NULL AND loras IS NOT NULL AND loras <> ''",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    for row in rows {
        let text = row?;
        for item in text.split(',') {
            let name = item
                .rsplit_once(':')
                .map(|(name, _)| name)
                .unwrap_or(item)
                .trim();
            if !name.is_empty() {
                *counts.entry(name.to_string()).or_default() += 1;
            }
        }
    }
    let mut loras: Vec<(String, u64)> = counts.into_iter().collect();
    loras.sort_by(|left, right| right.1.cmp(&left.1).then(left.0.cmp(&right.0)));
    Ok(loras.into_iter().map(|(name, _)| name).collect())
}

fn collect_column(conn: &Connection, column: &str) -> Result<Vec<String>> {
    let sql = format!(
        "SELECT {column}, COUNT(*) AS n FROM image
         WHERE deleted_at IS NULL AND {column} IS NOT NULL AND {column} <> ''
         GROUP BY {column}
         ORDER BY n DESC, {column} ASC"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn non_empty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|text| !text.is_empty())
}

fn bind(values: &mut Vec<Value>, value: Value) -> String {
    values.push(value);
    format!("?{}", values.len())
}

fn build_fts_query(input: &str, loras: &[ListFilter]) -> (Option<String>, Option<String>) {
    let terms = parse_terms(input);
    let mut positive = Vec::new();
    let mut negative = Vec::new();
    for term in terms {
        if term.exclude {
            negative.push(term_expr(&term));
        } else {
            positive.push(term_expr(&term));
        }
    }
    for filter in loras {
        let Some(expression) = lora_expr(&filter.values) else {
            continue;
        };
        if filter.exclude {
            negative.push(expression);
        } else {
            positive.push(expression);
        }
    }
    let match_expr = if positive.is_empty() {
        None
    } else {
        Some(positive.join(" AND "))
    };
    let exclude_expr = if negative.is_empty() {
        None
    } else {
        Some(negative.join(" OR "))
    };
    (match_expr, exclude_expr)
}

fn lora_expr(values: &[String]) -> Option<String> {
    let mut expressions = Vec::new();
    for value in values {
        let tokens = prompt::search_tokens(value);
        if tokens.is_empty() {
            continue;
        }
        let terms = tokens
            .iter()
            .map(|token| format!("{}*", quote(token)))
            .collect::<Vec<_>>();
        let expression = if terms.len() == 1 {
            terms[0].clone()
        } else {
            format!("({})", terms.join(" AND "))
        };
        expressions.push(expression);
    }
    if expressions.is_empty() {
        None
    } else {
        Some(format!("loras : ({})", expressions.join(" OR ")))
    }
}

fn parse_terms(input: &str) -> Vec<QueryTerm> {
    let chars: Vec<char> = input.chars().collect();
    let mut terms = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        let mut exclude = false;
        if chars[index] == '-' {
            exclude = true;
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] == '"' {
            index += 1;
            let mut text = String::new();
            while index < chars.len() && chars[index] != '"' {
                text.push(chars[index]);
                index += 1;
            }
            if index < chars.len() {
                index += 1;
            }
            let tokens = prompt::search_tokens(&text);
            if !tokens.is_empty() {
                terms.push(QueryTerm {
                    tokens,
                    phrase: true,
                    exclude,
                });
            }
        } else {
            let mut text = String::new();
            while index < chars.len() && !chars[index].is_whitespace() {
                text.push(chars[index]);
                index += 1;
            }
            let tokens = prompt::search_tokens(&text);
            if !tokens.is_empty() {
                terms.push(QueryTerm {
                    tokens,
                    phrase: false,
                    exclude,
                });
            }
        }
    }
    terms
}

fn term_expr(term: &QueryTerm) -> String {
    if term.tokens.len() == 1 {
        quote(&term.tokens[0])
    } else if term.phrase {
        format!(
            "\"{}\"",
            term.tokens
                .iter()
                .map(|token| token.replace('"', "\"\""))
                .collect::<Vec<_>>()
                .join(" ")
        )
    } else {
        format!(
            "({})",
            term.tokens
                .iter()
                .map(|token| quote(token))
                .collect::<Vec<_>>()
                .join(" AND ")
        )
    }
}

fn quote(token: &str) -> String {
    format!("\"{}\"", token.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_and_query() {
        let (positive, negative) = build_fts_query("red dress", &[]);
        assert_eq!(positive.as_deref(), Some("\"red\" AND \"dress\""));
        assert!(negative.is_none());
    }

    #[test]
    fn builds_phrase_query() {
        let (positive, _) = build_fts_query("\"red dress\"", &[]);
        assert_eq!(positive.as_deref(), Some("\"red dress\""));
    }

    #[test]
    fn builds_exclusion() {
        let (positive, negative) = build_fts_query("red -blue", &[]);
        assert_eq!(positive.as_deref(), Some("\"red\""));
        assert_eq!(negative.as_deref(), Some("\"blue\""));
    }

    #[test]
    fn builds_only_exclusion() {
        let (positive, negative) = build_fts_query("-blue", &[]);
        assert!(positive.is_none());
        assert_eq!(negative.as_deref(), Some("\"blue\""));
    }

    #[test]
    fn ignores_punctuation_only() {
        let (positive, negative) = build_fts_query("!!! ---", &[]);
        assert!(positive.is_none());
        assert!(negative.is_none());
    }

    #[test]
    fn tokenizes_chinese_query() {
        let (positive, _) = build_fts_query("一个女孩", &[]);
        let positive = positive.expect("positive query");
        assert!(positive.contains('"'));
        assert!(positive.contains("女孩"));
    }

    #[test]
    fn count_query_skips_rating_join_without_rating_filters() {
        let params = SearchParams {
            query: "red".to_string(),
            ..SearchParams::default()
        };
        let (parts, _) = build_query_parts(&params, true);
        assert!(parts.from.contains("LEFT JOIN image_rating"));
        assert!(!parts.from_count.contains("LEFT JOIN image_rating"));
    }

    #[test]
    fn count_query_keeps_rating_join_for_rating_filters() {
        let exact = SearchParams {
            query: "red".to_string(),
            rating: Some(4),
            ..SearchParams::default()
        };
        let (parts, _) = build_query_parts(&exact, true);
        assert!(parts.from_count.contains("LEFT JOIN image_rating"));

        let unrated = SearchParams {
            query: "red".to_string(),
            unrated: true,
            ..SearchParams::default()
        };
        let (parts, _) = build_query_parts(&unrated, true);
        assert!(parts.from_count.contains("LEFT JOIN image_rating"));
    }

    #[test]
    fn count_query_skips_rating_join_for_rating_sort_only() {
        let params = SearchParams {
            query: "red".to_string(),
            sort: Sort::Rating,
            ..SearchParams::default()
        };
        let (parts, _) = build_query_parts(&params, true);
        assert!(parts.from.contains("LEFT JOIN image_rating"));
        assert!(!parts.from_count.contains("LEFT JOIN image_rating"));
    }
}
