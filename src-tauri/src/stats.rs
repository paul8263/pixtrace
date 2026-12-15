use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::commands::AppState;

const DEFAULT_TERM_LIMIT: u32 = 100;
const DEFAULT_MIN_COUNT: u32 = 3;
const DEFAULT_PRIOR_WEIGHT: f64 = 10.0;
const SEED_BUCKETS: [(&str, &str); 8] = [
    ("0–999", "seed:0..999"),
    ("1,000–9,999", "seed:1000..9999"),
    ("10,000–99,999", "seed:10000..99999"),
    ("100,000–999,999", "seed:100000..999999"),
    ("1,000,000–9,999,999", "seed:1000000..9999999"),
    ("10,000,000–99,999,999", "seed:10000000..99999999"),
    ("100,000,000–999,999,999", "seed:100000000..999999999"),
    ("1,000,000,000+", "seed:1000000000.."),
];

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsOverview {
    pub total_images: u64,
    pub rated_images: u64,
    pub unrated_images: u64,
    pub average_rating: Option<f64>,
    pub total_bytes: u64,
    pub rating_distribution: Vec<RatingBucket>,
    pub parse_statuses: Vec<StatsGroup>,
    pub models: Vec<StatsGroup>,
    pub samplers: Vec<StatsGroup>,
    pub formats: Vec<StatsGroup>,
    pub dates: Vec<DateBucket>,
    pub steps: Vec<StatsBucket>,
    pub cfg: Vec<StatsBucket>,
    pub seeds: Vec<StatsBucket>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RatingBucket {
    pub stars: u8,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsGroup {
    pub name: String,
    pub count: u64,
    pub average_rating: Option<f64>,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DateBucket {
    pub date: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsBucket {
    pub label: String,
    pub count: u64,
    pub average_rating: Option<f64>,
    pub filter: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTermInsight {
    pub term: String,
    pub count: u64,
    pub rated_count: u64,
    pub average_rating: Option<f64>,
    pub bayesian_rating: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTermAnalysisResult {
    pub items: Vec<PromptTermInsight>,
    pub hidden_count: u64,
}

#[derive(Default)]
pub struct StatsService {
    cached_analysis: Mutex<HashMap<String, PromptTermAnalysisResult>>,
    cached_overview: Mutex<Option<(String, StatsOverview)>>,
    cached_filter_facets: Mutex<Option<(String, crate::index::query::FilterFacets)>>,
    cached_rating_counts: Mutex<Option<(String, crate::index::query::RatingCounts)>>,
    cached_group_total: Mutex<Option<(String, u64)>>,
}

impl StatsService {
    fn get(&self, key: &str) -> Option<PromptTermAnalysisResult> {
        let cache = self.cached_analysis.lock().ok()?;
        cache.get(key).cloned()
    }

    fn set(&self, key: String, result: PromptTermAnalysisResult) {
        if let Ok(mut cache) = self.cached_analysis.lock() {
            if cache.len() >= 8 {
                cache.clear();
            }
            cache.insert(key, result);
        }
    }

    fn get_overview(&self, key: &str) -> Option<StatsOverview> {
        let cache = self.cached_overview.lock().ok()?;
        cache
            .as_ref()
            .filter(|(cached_key, _)| cached_key == key)
            .map(|(_, overview)| overview.clone())
    }

    fn set_overview(&self, key: String, overview: StatsOverview) {
        if let Ok(mut cache) = self.cached_overview.lock() {
            *cache = Some((key, overview));
        }
    }

    pub(crate) fn get_filter_facets(&self, key: &str) -> Option<crate::index::query::FilterFacets> {
        let cache = self.cached_filter_facets.lock().ok()?;
        cache
            .as_ref()
            .filter(|(cached_key, _)| cached_key == key)
            .map(|(_, facets)| facets.clone())
    }

    pub(crate) fn set_filter_facets(&self, key: String, facets: crate::index::query::FilterFacets) {
        if let Ok(mut cache) = self.cached_filter_facets.lock() {
            *cache = Some((key, facets));
        }
    }

    pub(crate) fn get_rating_counts(&self, key: &str) -> Option<crate::index::query::RatingCounts> {
        let cache = self.cached_rating_counts.lock().ok()?;
        cache
            .as_ref()
            .filter(|(cached_key, _)| cached_key == key)
            .map(|(_, counts)| counts.clone())
    }

    pub(crate) fn set_rating_counts(&self, key: String, counts: crate::index::query::RatingCounts) {
        if let Ok(mut cache) = self.cached_rating_counts.lock() {
            *cache = Some((key, counts));
        }
    }

    pub(crate) fn get_group_total(&self, key: &str) -> Option<u64> {
        let cache = self.cached_group_total.lock().ok()?;
        cache
            .as_ref()
            .filter(|(cached_key, _)| cached_key == key)
            .map(|(_, total)| *total)
    }

    pub(crate) fn set_group_total(&self, key: String, total: u64) {
        if let Ok(mut cache) = self.cached_group_total.lock() {
            *cache = Some((key, total));
        }
    }
}

#[tauri::command]
pub async fn get_stats_overview(app: AppHandle) -> Result<StatsOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let result = state.with_read_opt(|conn, root| {
            let key = revision_key(root);
            if let Some(cached) = state.stats.get_overview(&key) {
                return Ok(cached);
            }
            let overview = overview(conn)?;
            state.stats.set_overview(key, overview.clone());
            Ok(overview)
        });
        match result {
            Ok(Some(overview)) => Ok(overview),
            Ok(None) => Ok(StatsOverview::default()),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn get_prompt_term_analysis(
    app: AppHandle,
    limit: Option<u32>,
    min_count: Option<u32>,
    stop_words: Option<Vec<String>>,
    include_ratings: Option<bool>,
    prior_weight: Option<f64>,
) -> Result<PromptTermAnalysisResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let limit = limit.unwrap_or(DEFAULT_TERM_LIMIT).clamp(1, 500);
        let min_count = min_count.unwrap_or(DEFAULT_MIN_COUNT).clamp(1, 10_000);
        let prior_weight = prior_weight
            .unwrap_or(DEFAULT_PRIOR_WEIGHT)
            .clamp(0.0, 1_000.0);
        let stop_words = stop_words.unwrap_or_default();
        let include_ratings = include_ratings.unwrap_or(false);
        let state = app.state::<AppState>();
        let result = state.with_read_opt(|conn, root| {
            let revision = revision_key(root);
            let key = cache_key(
                &revision,
                limit,
                min_count,
                &stop_words,
                include_ratings,
                prior_weight,
            );
            if let Some(cached) = state.stats.get(&key) {
                return Ok(cached);
            }
            let vocab = state.wordcloud.vocabulary(conn, &revision)?;
            let result = prompt_term_analysis_with_vocab(
                conn,
                &vocab,
                limit.min(500) as usize,
                min_count,
                &stop_words,
                include_ratings,
                prior_weight,
            )?;
            state.stats.set(key, result.clone());
            Ok(result)
        });
        match result {
            Ok(Some(result)) => Ok(result),
            Ok(None) => Ok(PromptTermAnalysisResult {
                items: Vec::new(),
                hidden_count: 0,
            }),
            Err(error) => Err(error.to_string()),
        }
    })
    .await
    .map_err(|error| error.to_string())?
}

fn overview(conn: &Connection) -> Result<StatsOverview> {
    let (total, total_bytes, rated, average_rating): (i64, i64, i64, Option<f64>) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(i.file_size), 0),
                    COUNT(r.stars), AVG(r.stars)
             FROM image i
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             WHERE i.deleted_at IS NULL",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .context("统计图片总数失败")?;

    let mut rating_counts = [0u64; 5];
    {
        let mut statement = conn
            .prepare(
                "SELECT r.stars, COUNT(*)
                 FROM image i
                 JOIN image_rating r ON r.rel_path = i.rel_path
                 WHERE i.deleted_at IS NULL AND r.stars BETWEEN 1 AND 5
                 GROUP BY r.stars",
            )
            .context("统计评级分布失败")?;
        let rows =
            statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
        for row in rows {
            let (stars, count) = row?;
            if (1..=5).contains(&stars) {
                rating_counts[(stars - 1) as usize] = count_u64(count);
            }
        }
    }

    let rating_distribution = rating_counts
        .iter()
        .enumerate()
        .map(|(index, count)| RatingBucket {
            stars: (index + 1) as u8,
            count: *count,
        })
        .collect();

    let parse_statuses = query_groups(
        conn,
        "SELECT COALESCE(NULLIF(TRIM(i.parse_status), ''), '未知') AS name,
                COUNT(*), AVG(r.stars), COALESCE(SUM(i.file_size), 0)
         FROM image i
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL
         GROUP BY name
         ORDER BY COUNT(*) DESC, name ASC",
    )?;

    let models = query_groups(
        conn,
        "SELECT COALESCE(NULLIF(TRIM(i.model_name), ''), '未知') AS name,
                COUNT(*), AVG(r.stars), COALESCE(SUM(i.file_size), 0)
         FROM image i
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL
         GROUP BY name
         ORDER BY COUNT(*) DESC, name ASC",
    )?;

    let samplers = query_groups(
        conn,
        "SELECT COALESCE(NULLIF(TRIM(i.sampler), ''), '未知') AS name,
                COUNT(*), AVG(r.stars), COALESCE(SUM(i.file_size), 0)
         FROM image i
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL
         GROUP BY name
         ORDER BY COUNT(*) DESC, name ASC",
    )?;

    let formats = query_groups(
        conn,
        "SELECT COALESCE(NULLIF(TRIM(i.format), ''), '未知') AS name,
                COUNT(*), AVG(r.stars), COALESCE(SUM(i.file_size), 0)
         FROM image i
         LEFT JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL
         GROUP BY name
         ORDER BY COUNT(*) DESC, name ASC",
    )?;

    let dates = query_dates(conn)?;
    let steps = query_steps(conn)?;
    let cfg = query_cfg(conn)?;
    let seeds = query_seeds(conn)?;

    Ok(StatsOverview {
        total_images: count_u64(total),
        rated_images: count_u64(rated),
        unrated_images: count_u64(total.saturating_sub(rated)),
        average_rating,
        total_bytes: count_u64(total_bytes),
        rating_distribution,
        parse_statuses,
        models,
        samplers,
        formats,
        dates,
        steps,
        cfg,
        seeds,
    })
}

fn query_groups(conn: &Connection, sql: &str) -> Result<Vec<StatsGroup>> {
    let mut statement = conn.prepare(sql).context("准备统计查询失败")?;
    let rows = statement.query_map([], |row| {
        Ok(StatsGroup {
            name: row.get(0)?,
            count: count_u64(row.get(1)?),
            average_rating: row.get(2)?,
            bytes: count_u64(row.get(3)?),
        })
    })?;
    let mut groups = Vec::new();
    for row in rows {
        groups.push(row?);
    }
    Ok(groups)
}

fn query_dates(conn: &Connection) -> Result<Vec<DateBucket>> {
    let mut statement = conn
        .prepare(
            "SELECT strftime('%Y-%m-%d', i.mtime_ns / 1000000000, 'unixepoch', 'localtime') AS day,
                    COUNT(*)
             FROM image i
             WHERE i.deleted_at IS NULL AND i.mtime_ns > 0
             GROUP BY day
             HAVING day IS NOT NULL
             ORDER BY day ASC",
        )
        .context("准备时间统计失败")?;
    let rows = statement.query_map([], |row| {
        Ok(DateBucket {
            date: row.get(0)?,
            count: count_u64(row.get(1)?),
        })
    })?;
    let mut dates = Vec::new();
    for row in rows {
        dates.push(row?);
    }
    Ok(dates)
}

fn query_steps(conn: &Connection) -> Result<Vec<StatsBucket>> {
    let mut statement = conn
        .prepare(
            "SELECT i.steps, COUNT(*), AVG(r.stars)
             FROM image i
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             WHERE i.deleted_at IS NULL AND i.steps IS NOT NULL
             GROUP BY i.steps
             ORDER BY i.steps ASC
             LIMIT 200",
        )
        .context("准备步数统计失败")?;
    let rows = statement.query_map([], |row| {
        let steps = row.get::<_, i64>(0)?;
        Ok(StatsBucket {
            label: steps.to_string(),
            count: count_u64(row.get(1)?),
            average_rating: row.get(2)?,
            filter: format!("steps:{steps}"),
        })
    })?;
    let mut buckets = Vec::new();
    for row in rows {
        buckets.push(row?);
    }
    Ok(buckets)
}

fn query_cfg(conn: &Connection) -> Result<Vec<StatsBucket>> {
    let mut statement = conn
        .prepare(
            "SELECT i.cfg, COUNT(*), AVG(r.stars)
             FROM image i
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             WHERE i.deleted_at IS NULL AND i.cfg IS NOT NULL
             GROUP BY i.cfg
             ORDER BY i.cfg ASC
             LIMIT 200",
        )
        .context("准备 CFG 统计失败")?;
    let rows = statement.query_map([], |row| {
        let cfg = row.get::<_, f64>(0)?;
        Ok(StatsBucket {
            label: format_number(cfg),
            count: count_u64(row.get(1)?),
            average_rating: row.get(2)?,
            filter: format!("cfg:{cfg}"),
        })
    })?;
    let mut buckets = Vec::new();
    for row in rows {
        buckets.push(row?);
    }
    Ok(buckets)
}

fn query_seeds(conn: &Connection) -> Result<Vec<StatsBucket>> {
    let mut statement = conn
        .prepare(
            "SELECT CASE
                WHEN i.seed < 1000 THEN 0
                WHEN i.seed < 10000 THEN 1
                WHEN i.seed < 100000 THEN 2
                WHEN i.seed < 1000000 THEN 3
                WHEN i.seed < 10000000 THEN 4
                WHEN i.seed < 100000000 THEN 5
                WHEN i.seed < 1000000000 THEN 6
                ELSE 7
             END AS bucket,
             COUNT(*), AVG(r.stars)
             FROM image i
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             WHERE i.deleted_at IS NULL AND i.seed IS NOT NULL AND i.seed >= 0
             GROUP BY bucket
             ORDER BY bucket ASC",
        )
        .context("准备 seed 统计失败")?;
    let rows = statement.query_map([], |row| {
        let bucket = row.get::<_, i64>(0)?;
        let (label, filter) = SEED_BUCKETS
            .get(bucket.max(0) as usize)
            .copied()
            .unwrap_or(SEED_BUCKETS[0]);
        Ok(StatsBucket {
            label: label.to_string(),
            count: count_u64(row.get(1)?),
            average_rating: row.get(2)?,
            filter: filter.to_string(),
        })
    })?;
    let mut buckets = Vec::new();
    for row in rows {
        buckets.push(row?);
    }
    Ok(buckets)
}

#[cfg(test)]
fn prompt_term_analysis(
    conn: &Connection,
    limit: usize,
    min_count: u32,
    stop_words: &[String],
    include_ratings: bool,
    prior_weight: f64,
) -> Result<PromptTermAnalysisResult> {
    let vocab = crate::wordcloud::build_vocabulary(conn)?;
    prompt_term_analysis_with_vocab(
        conn,
        &vocab,
        limit,
        min_count,
        stop_words,
        include_ratings,
        prior_weight,
    )
}

fn prompt_term_analysis_with_vocab(
    conn: &Connection,
    vocab: &crate::wordcloud::Vocabulary,
    limit: usize,
    min_count: u32,
    stop_words: &[String],
    include_ratings: bool,
    prior_weight: f64,
) -> Result<PromptTermAnalysisResult> {
    let stop_terms: HashSet<String> = stop_words
        .iter()
        .flat_map(|term| crate::prompt::search_tokens(term))
        .collect();
    let min_count = u64::from(min_count);
    let qualified: Vec<&crate::wordcloud::WordFrequency> = vocab
        .positive
        .iter()
        .take(5000)
        .filter(|word| word.count >= min_count)
        .collect();
    let hidden_count = qualified
        .iter()
        .filter(|word| stop_terms.contains(&word.term))
        .count() as u64;
    let candidates: Vec<&crate::wordcloud::WordFrequency> = qualified
        .into_iter()
        .filter(|word| !stop_terms.contains(&word.term))
        .collect();

    let mut items = Vec::new();
    if include_ratings {
        let (global_average, stats) = term_rating_stats(conn, min_count)?;
        for word in candidates {
            if items.len() >= limit {
                break;
            }
            let Some((active_count, rated_count, rating_sum)) = stats.get(&word.term) else {
                continue;
            };
            if *active_count < min_count {
                continue;
            }
            let average_rating = if *rated_count > 0 {
                Some(*rating_sum as f64 / *rated_count as f64)
            } else {
                None
            };
            let bayesian_rating = match (global_average, average_rating) {
                (Some(global), Some(_)) => Some(
                    (prior_weight * global + *rating_sum as f64)
                        / (prior_weight + *rated_count as f64),
                ),
                _ => None,
            };
            items.push(PromptTermInsight {
                term: word.term.clone(),
                count: *active_count,
                rated_count: *rated_count,
                average_rating,
                bayesian_rating,
            });
        }
    } else {
        for word in candidates.into_iter().take(limit) {
            items.push(PromptTermInsight {
                term: word.term.clone(),
                count: word.count,
                rated_count: 0,
                average_rating: None,
                bayesian_rating: None,
            });
        }
    }

    items.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.term.cmp(&right.term))
    });
    Ok(PromptTermAnalysisResult {
        items,
        hidden_count,
    })
}

type TermRatingStats = HashMap<String, (u64, u64, i64)>;

/// 一次 fts5vocab('instance') + 评级表的聚合查询，替代“每个词一次 MATCH”的 N+1。
fn term_rating_stats(conn: &Connection, min_count: u64) -> Result<(Option<f64>, TermRatingStats)> {
    let (global_rated, global_sum): (i64, i64) = conn.query_row(
        "SELECT COUNT(r.stars), COALESCE(SUM(r.stars), 0)
         FROM image i
         JOIN image_rating r ON r.rel_path = i.rel_path
         WHERE i.deleted_at IS NULL",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let global_average = if global_rated > 0 {
        Some(global_sum as f64 / global_rated as f64)
    } else {
        None
    };

    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.image_fts_terms;
         CREATE VIRTUAL TABLE temp.image_fts_terms
         USING fts5vocab(main, image_fts, 'instance');",
    )?;
    let mut stats = HashMap::new();
    {
        let mut statement = conn.prepare(
            "SELECT t.term, COUNT(*) AS active,
                    COUNT(r.stars) AS rated, COALESCE(SUM(r.stars), 0) AS rating_sum
             FROM (
               SELECT DISTINCT v.term, v.doc
               FROM temp.image_fts_terms v
               WHERE v.col = 'positive'
             ) t
             JOIN image i ON i.id = t.doc AND i.deleted_at IS NULL
             LEFT JOIN image_rating r ON r.rel_path = i.rel_path
             GROUP BY t.term
             HAVING COUNT(*) >= ?1",
        )?;
        let rows = statement.query_map([min_count as i64], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (
                    row.get::<_, i64>(1)?.max(0) as u64,
                    row.get::<_, i64>(2)?.max(0) as u64,
                    row.get::<_, i64>(3)?,
                ),
            ))
        })?;
        for row in rows {
            let (term, values) = row?;
            stats.insert(term, values);
        }
    }
    let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.image_fts_terms;");
    Ok((global_average, stats))
}

/// 缓存修订号。写路径提交后递增 `revision::current()`，这里只做 O(1) 比较，
/// 不再对 `image` / `image_rating` 做全表聚合。
pub(crate) fn revision_key(root: &Path) -> String {
    format!("{}|{}", root.to_string_lossy(), crate::revision::current())
}

/// 只随图片集合/索引内容变化的 key。
pub(crate) fn image_revision_key(root: &Path) -> String {
    format!(
        "{}|{}",
        root.to_string_lossy(),
        crate::revision::image_revision()
    )
}

/// 与评级无关的筛选项 key：评级变化不会让它失效。
pub(crate) fn filter_facets_key(root: &Path) -> String {
    image_revision_key(root)
}

/// 评级计数 key：图片集合或评级变化都会让它失效。
pub(crate) fn filter_ratings_key(root: &Path) -> String {
    format!(
        "{}|{}|{}",
        root.to_string_lossy(),
        crate::revision::image_revision(),
        crate::revision::rating_revision()
    )
}

pub(crate) fn groups_total_key(root: &Path, multi_seed: bool) -> String {
    format!("{}|{multi_seed}", image_revision_key(root))
}

fn cache_key(
    revision: &str,
    limit: u32,
    min_count: u32,
    stop_words: &[String],
    include_ratings: bool,
    prior_weight: f64,
) -> String {
    let mut stops: Vec<String> = stop_words
        .iter()
        .map(|word| word.trim().to_lowercase())
        .filter(|word| !word.is_empty())
        .collect();
    stops.sort();
    stops.dedup();
    format!(
        "{revision}|{limit}|{min_count}|{include_ratings}|{prior_weight}|{}",
        stops.join("\u{1f}")
    )
}

fn count_u64(value: i64) -> u64 {
    value.max(0) as u64
}

fn format_number(value: f64) -> String {
    if value.fract().abs() < f64::EPSILON {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static REVISION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE image (
               id INTEGER PRIMARY KEY,
               rel_path TEXT NOT NULL,
               file_size INTEGER NOT NULL,
               mtime_ns INTEGER NOT NULL,
               format TEXT NOT NULL,
               parse_status TEXT NOT NULL,
               model_name TEXT,
               sampler TEXT,
               steps INTEGER,
               cfg REAL,
               seed INTEGER,
               indexed_at INTEGER,
               deleted_at INTEGER
             );
             CREATE TABLE image_rating (
               rel_path TEXT PRIMARY KEY,
               stars INTEGER NOT NULL,
               updated_at INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE image_fts USING fts5(
               positive, negative, model, loras,
               tokenize = 'unicode61 remove_diacritics 2'
             );",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO image VALUES
               (1, 'a.png', 100, 1700000000000000000, 'png', 'ok', 'sdxl', 'euler', 20, 7.0, 1234, 10, NULL),
               (2, 'b.png', 200, 1700100000000000000, 'png', 'ok', 'sdxl', 'dpmpp', 30, 8.0, 200000, 11, NULL),
               (3, 'c.png', 300, 1700200000000000000, 'png', 'ok', 'deleted', 'euler', 20, 7.0, 1234, 12, 99);
             INSERT INTO image_rating VALUES
               ('a.png', 4, 20),
               ('b.png', 5, 21),
               ('c.png', 3, 22);
             INSERT INTO image_fts(rowid, positive, negative, model, loras) VALUES
               (1, 'masterpiece red dress', 'lowres', 'sdxl', ''),
               (2, 'masterpiece blue sky', 'blurry', 'sdxl', ''),
               (3, 'deleted term', '', 'deleted', '');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn overview_excludes_deleted_images() {
        let conn = setup_db();
        let overview = overview(&conn).unwrap();
        assert_eq!(overview.total_images, 2);
        assert_eq!(overview.rated_images, 2);
        assert_eq!(overview.average_rating, Some(4.5));
        assert_eq!(overview.total_bytes, 300);
        assert_eq!(overview.rating_distribution[3].count, 1);
        assert_eq!(overview.rating_distribution[4].count, 1);
        assert_eq!(overview.models.len(), 1);
        assert_eq!(overview.models[0].name, "sdxl");
        assert_eq!(overview.models[0].count, 2);
        assert_eq!(overview.steps.len(), 2);
        assert!(!overview.dates.is_empty());
    }

    #[test]
    fn prompt_analysis_uses_ratings_and_bayesian_average() {
        let conn = setup_db();
        let analysis = prompt_term_analysis(&conn, 20, 1, &[], true, 10.0).unwrap();
        let masterpiece = analysis
            .items
            .iter()
            .find(|item| item.term == "masterpiece")
            .unwrap();
        assert_eq!(masterpiece.count, 2);
        assert_eq!(masterpiece.rated_count, 2);
        assert_eq!(masterpiece.average_rating, Some(4.5));
        assert_eq!(masterpiece.bayesian_rating, Some(4.5));

        let red = analysis
            .items
            .iter()
            .find(|item| item.term == "red")
            .unwrap();
        assert_eq!(red.count, 1);
        assert_eq!(red.average_rating, Some(4.0));
        assert!((red.bayesian_rating.unwrap() - 4.4545).abs() < 0.001);
        assert!(analysis.items.iter().all(|item| item.term != "deleted"));
    }

    #[test]
    fn prompt_analysis_filters_stop_words_and_skips_ratings() {
        let conn = setup_db();
        let analysis =
            prompt_term_analysis(&conn, 20, 1, &["masterpiece".to_string()], false, 10.0).unwrap();
        assert_eq!(analysis.hidden_count, 1);
        assert!(analysis.items.iter().all(|item| item.term != "masterpiece"));
        let red = analysis
            .items
            .iter()
            .find(|item| item.term == "red")
            .unwrap();
        assert_eq!(red.count, 1);
        assert_eq!(red.rated_count, 0);
        assert_eq!(red.average_rating, None);
    }

    #[test]
    fn prompt_analysis_counts_repeated_terms_once_per_image() {
        let conn = setup_db();
        conn.execute(
            "UPDATE image_fts SET positive = 'masterpiece red red dress' WHERE rowid = 1",
            [],
        )
        .unwrap();
        let analysis = prompt_term_analysis(&conn, 20, 1, &[], true, 10.0).unwrap();
        let red = analysis
            .items
            .iter()
            .find(|item| item.term == "red")
            .unwrap();
        assert_eq!(red.count, 1);
        assert_eq!(red.rated_count, 1);
        assert_eq!(red.average_rating, Some(4.0));
    }

    #[test]
    fn empty_database_returns_empty_stats() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE image (
               id INTEGER PRIMARY KEY, rel_path TEXT NOT NULL, file_size INTEGER NOT NULL,
               mtime_ns INTEGER NOT NULL, format TEXT NOT NULL, parse_status TEXT NOT NULL,
               model_name TEXT, sampler TEXT, steps INTEGER, cfg REAL, seed INTEGER,
               indexed_at INTEGER, deleted_at INTEGER
             );
             CREATE TABLE image_rating (
               rel_path TEXT PRIMARY KEY, stars INTEGER NOT NULL, updated_at INTEGER NOT NULL
             );
             CREATE VIRTUAL TABLE image_fts USING fts5(positive, negative, model, loras);",
        )
        .unwrap();
        let overview = overview(&conn).unwrap();
        assert_eq!(overview.total_images, 0);
        assert_eq!(overview.average_rating, None);
        assert!(overview.models.is_empty());
        assert!(prompt_term_analysis(&conn, 10, 1, &[], true, 10.0)
            .unwrap()
            .items
            .is_empty());
    }

    #[test]
    fn revision_key_tracks_data_revision() {
        let _guard = REVISION_TEST_LOCK.lock().unwrap();
        let root = Path::new("workspace");
        let before = revision_key(root);
        crate::revision::bump();
        let after = revision_key(root);
        assert_ne!(before, after);
    }

    #[test]
    fn filter_keys_split_image_and_rating_revisions() {
        let _guard = REVISION_TEST_LOCK.lock().unwrap();
        let root = Path::new("workspace");
        let facets_before = filter_facets_key(root);
        let ratings_before = filter_ratings_key(root);

        crate::revision::bump_rating();
        assert_eq!(filter_facets_key(root), facets_before);
        assert_ne!(filter_ratings_key(root), ratings_before);

        let facets_after_rating = filter_facets_key(root);
        crate::revision::bump_image();
        assert_ne!(filter_facets_key(root), facets_after_rating);
        assert_ne!(filter_ratings_key(root), ratings_before);
    }

    #[test]
    fn group_total_key_tracks_image_revision_and_mode() {
        let _guard = REVISION_TEST_LOCK.lock().unwrap();
        let root = Path::new("workspace");
        let all_before = groups_total_key(root, false);
        assert_ne!(all_before, groups_total_key(root, true));

        crate::revision::bump_image();
        assert_ne!(groups_total_key(root, false), all_before);
    }
}
