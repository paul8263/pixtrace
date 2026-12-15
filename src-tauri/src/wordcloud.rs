use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::commands::AppState;
use crate::prompt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WordFrequency {
    pub term: String,
    pub count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Vocabulary {
    /// 正面提示词中的词频，按出现次数降序、词条升序。
    pub positive: Vec<WordFrequency>,
    /// 正面 + 负面合并后的最大词频，用于输入补全。
    pub max: Vec<WordFrequency>,
}

#[derive(Default)]
pub struct WordCloudService {
    cache: Mutex<Option<(String, Arc<Vocabulary>)>>,
    build_lock: Mutex<()>,
}

impl WordCloudService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 词表只在索引/图片集合变化时重建；输入补全和词云共用同一份。
    pub fn vocabulary(&self, conn: &Connection, revision: &str) -> anyhow::Result<Arc<Vocabulary>> {
        if let Ok(cache) = self.cache.lock() {
            if let Some((cached_revision, vocab)) = cache.as_ref() {
                if cached_revision == revision {
                    return Ok(vocab.clone());
                }
            }
        }
        // 并发请求同一 revision 时只构建一次；后到的请求复用结果。
        let _build_guard = self
            .build_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("词表构建锁已损坏"))?;
        if let Ok(cache) = self.cache.lock() {
            if let Some((cached_revision, vocab)) = cache.as_ref() {
                if cached_revision == revision {
                    return Ok(vocab.clone());
                }
            }
        }
        let vocab = Arc::new(build_vocabulary(conn)?);
        if let Ok(mut cache) = self.cache.lock() {
            *cache = Some((revision.to_string(), vocab.clone()));
        }
        Ok(vocab)
    }
}

#[tauri::command]
pub async fn expand_prompt_terms(terms: Vec<String>) -> Vec<String> {
    tauri::async_runtime::spawn_blocking(move || expand_prompt_terms_impl(&terms))
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn suggest_prompt_terms(
    app: AppHandle,
    prefix: String,
    limit: Option<u32>,
) -> Result<Vec<WordFrequency>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        suggest_prompt_terms_impl(state, &prefix, limit.unwrap_or(8))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn suggest_prompt_terms_impl(
    state: State<'_, AppState>,
    raw_prefix: &str,
    limit: u32,
) -> Result<Vec<WordFrequency>, String> {
    let limit = limit.clamp(1, 20) as usize;
    let tokens = prompt::search_tokens(raw_prefix);
    let Some(prefix) = tokens.last() else {
        return Ok(Vec::new());
    };
    if !meaningful(prefix) {
        return Ok(Vec::new());
    }
    let result = state.with_read_opt(|conn, root| {
        let revision = crate::stats::revision_key(root);
        let vocab = state.wordcloud.vocabulary(conn, &revision)?;
        Ok(vocabulary_suggestions_from(&vocab, prefix, limit))
    });
    match result {
        Ok(Some(words)) => Ok(words),
        Ok(None) => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// 从 FTS 词表一次性构建正/负向词频，供词云、补全和提示词洞察共享。
pub fn build_vocabulary(conn: &Connection) -> anyhow::Result<Vocabulary> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.image_fts_vocab_all;
         CREATE VIRTUAL TABLE temp.image_fts_vocab_all
         USING fts5vocab(main, image_fts, 'col');",
    )?;
    let mut positive: HashMap<String, u64> = HashMap::new();
    let mut max: HashMap<String, u64> = HashMap::new();
    {
        let mut statement = conn.prepare(
            "SELECT term, col, doc FROM temp.image_fts_vocab_all
             WHERE col IN ('positive', 'negative')",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for row in rows {
            let (term, col, doc) = row?;
            let doc = doc.max(0) as u64;
            if col == "positive" {
                positive.insert(term.clone(), doc);
            }
            if col == "positive" || col == "negative" {
                max.entry(term)
                    .and_modify(|value| *value = (*value).max(doc))
                    .or_insert(doc);
            }
        }
    }
    let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.image_fts_vocab_all;");
    Ok(Vocabulary {
        positive: sorted_frequencies(positive),
        max: sorted_frequencies(max),
    })
}

fn sorted_frequencies(counts: HashMap<String, u64>) -> Vec<WordFrequency> {
    let mut words: Vec<WordFrequency> = counts
        .into_iter()
        .map(|(term, count)| WordFrequency { term, count })
        .collect();
    words.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.term.cmp(&right.term))
    });
    words
}

#[cfg(test)]
fn vocabulary_frequencies_from(vocab: &Vocabulary, limit: usize) -> Vec<WordFrequency> {
    vocab
        .positive
        .iter()
        .take(limit)
        .filter(|word| meaningful(&word.term))
        .cloned()
        .collect()
}

fn vocabulary_suggestions_from(
    vocab: &Vocabulary,
    prefix: &str,
    limit: usize,
) -> Vec<WordFrequency> {
    vocab
        .max
        .iter()
        .filter(|word| word.term.starts_with(prefix))
        .take(limit)
        .filter(|word| meaningful(&word.term))
        .cloned()
        .collect()
}

#[cfg(test)]
pub(crate) fn vocabulary_frequencies(
    conn: &Connection,
    limit: usize,
) -> anyhow::Result<Vec<WordFrequency>> {
    let vocab = build_vocabulary(conn)?;
    Ok(vocabulary_frequencies_from(&vocab, limit))
}

#[cfg(test)]
fn vocabulary_suggestions(
    conn: &Connection,
    prefix: &str,
    limit: usize,
) -> anyhow::Result<Vec<WordFrequency>> {
    let vocab = build_vocabulary(conn)?;
    Ok(vocabulary_suggestions_from(&vocab, prefix, limit))
}

#[cfg(test)]
fn fallback_frequencies(conn: &Connection, limit: usize) -> anyhow::Result<Vec<WordFrequency>> {
    let mut statement = conn.prepare(
        "SELECT search_positive FROM image
         WHERE deleted_at IS NULL AND search_positive IS NOT NULL AND search_positive <> ''",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut counts: HashMap<String, u64> = HashMap::new();
    for row in rows {
        let text = row?;
        let mut seen = HashSet::new();
        for token in text.split_whitespace() {
            if meaningful(token) && seen.insert(token) {
                *counts.entry(token.to_string()).or_default() += 1;
            }
        }
    }
    let mut words: Vec<WordFrequency> = counts
        .into_iter()
        .map(|(term, count)| WordFrequency { term, count })
        .collect();
    words.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.term.cmp(&right.term))
    });
    words.truncate(limit);
    Ok(words)
}

#[cfg(test)]
fn fallback_suggestions(
    conn: &Connection,
    prefix: &str,
    limit: usize,
) -> anyhow::Result<Vec<WordFrequency>> {
    let mut statement = conn.prepare(
        "SELECT search_positive, search_negative FROM image
         WHERE deleted_at IS NULL
           AND ((search_positive IS NOT NULL AND search_positive <> '')
             OR (search_negative IS NOT NULL AND search_negative <> ''))",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
        ))
    })?;
    let mut counts: HashMap<String, u64> = HashMap::new();
    for row in rows {
        let (positive, negative) = row?;
        let mut seen = HashSet::new();
        for text in [positive, negative].into_iter().flatten() {
            for token in text.split_whitespace() {
                if token.starts_with(prefix) && meaningful(token) && seen.insert(token.to_string())
                {
                    *counts.entry(token.to_string()).or_default() += 1;
                }
            }
        }
    }
    let mut words: Vec<WordFrequency> = counts
        .into_iter()
        .map(|(term, count)| WordFrequency { term, count })
        .collect();
    words.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.term.cmp(&right.term))
    });
    words.truncate(limit);
    Ok(words)
}

fn expand_prompt_terms_impl(terms: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for term in terms {
        for token in prompt::search_tokens(term) {
            if meaningful(&token) && seen.insert(token.clone()) {
                result.push(token);
            }
        }
    }
    result
}

fn meaningful(term: &str) -> bool {
    let mut has_alphanumeric = false;
    let mut has_non_digit = false;
    for ch in term.chars() {
        if ch.is_alphanumeric() {
            has_alphanumeric = true;
            if !ch.is_ascii_digit() {
                has_non_digit = true;
            }
        }
    }
    has_alphanumeric && has_non_digit
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_conn() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    #[test]
    fn expands_terms_with_search_tokenizer() {
        let terms = vec![
            "best quality".to_string(),
            "Masterpiece, 1girl".to_string(),
            "best".to_string(),
        ];
        let expanded = expand_prompt_terms_impl(&terms);
        assert!(expanded.iter().any(|term| term == "best"));
        assert!(expanded.iter().any(|term| term == "quality"));
        assert!(expanded.iter().any(|term| term == "masterpiece"));
        assert!(expanded.iter().any(|term| term == "1girl"));
        assert_eq!(
            expanded
                .iter()
                .filter(|term| term.as_str() == "best")
                .count(),
            1
        );
    }

    #[test]
    fn filters_numeric_and_punctuation_terms() {
        assert!(!meaningful("12345"));
        assert!(!meaningful("..."));
        assert!(meaningful("1girl"));
        assert!(meaningful("女孩"));
    }

    #[test]
    fn vocabulary_counts_images_per_positive_term() {
        let conn = memory_conn();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE image_fts USING fts5(
               positive, negative, model, loras,
               tokenize = 'unicode61 remove_diacritics 2'
             );
             INSERT INTO image_fts(rowid, positive, negative, model, loras)
             VALUES (1, 'red dress, 1girl', 'lowres', 'sdxl', 'detail');
             INSERT INTO image_fts(rowid, positive, negative, model, loras)
             VALUES (2, 'red dress, blue sky', 'blurry', 'pony', '');
             INSERT INTO image_fts(rowid, positive, negative, model, loras)
             VALUES (3, 'blue sky', 'lowres', 'sdxl', '');",
        )
        .unwrap();

        let words = vocabulary_frequencies(&conn, 100).unwrap();
        let count = |term: &str| {
            words
                .iter()
                .find(|word| word.term == term)
                .map(|word| word.count)
        };
        assert_eq!(count("red"), Some(2));
        assert_eq!(count("dress"), Some(2));
        assert_eq!(count("blue"), Some(2));
        assert_eq!(count("sky"), Some(2));
        assert_eq!(count("1girl"), Some(1));
        assert_eq!(count("lowres"), None);
        assert_eq!(count("sdxl"), None);
        assert_eq!(count("detail"), None);
    }

    #[test]
    fn fallback_counts_distinct_images_per_term() {
        let conn = memory_conn();
        conn.execute_batch(
            "CREATE TABLE image (
               deleted_at INTEGER,
               search_positive TEXT
             );
             INSERT INTO image(deleted_at, search_positive)
             VALUES (NULL, 'red dress 1girl');
             INSERT INTO image(deleted_at, search_positive)
             VALUES (NULL, 'red dress blue sky');
             INSERT INTO image(deleted_at, search_positive)
             VALUES (NULL, 'blue sky');
             INSERT INTO image(deleted_at, search_positive)
             VALUES (123, 'red dress');",
        )
        .unwrap();

        let words = fallback_frequencies(&conn, 100).unwrap();
        let count = |term: &str| {
            words
                .iter()
                .find(|word| word.term == term)
                .map(|word| word.count)
        };
        assert_eq!(count("red"), Some(2));
        assert_eq!(count("dress"), Some(2));
        assert_eq!(count("blue"), Some(2));
        assert_eq!(count("sky"), Some(2));
        assert_eq!(count("1girl"), Some(1));
    }

    #[test]
    fn suggests_terms_by_prefix() {
        let conn = memory_conn();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE image_fts USING fts5(
               positive, negative, model, loras,
               tokenize = 'unicode61 remove_diacritics 2'
             );
             INSERT INTO image_fts(rowid, positive, negative, model, loras)
             VALUES (1, 'red dress, 1girl', 'lowres', 'sdxl', '');
             INSERT INTO image_fts(rowid, positive, negative, model, loras)
             VALUES (2, 'red sky, detailed', '', 'pony', '');",
        )
        .unwrap();
        let words = vocabulary_suggestions(&conn, "red", 10).unwrap();
        let terms: Vec<&str> = words.iter().map(|word| word.term.as_str()).collect();
        assert!(terms.contains(&"red"));
        assert!(!terms.contains(&"dress"));
        let words = vocabulary_suggestions(&conn, "dr", 10).unwrap();
        assert!(words.iter().any(|word| word.term == "dress"));
    }

    #[test]
    fn fallback_suggests_terms_by_prefix() {
        let conn = memory_conn();
        conn.execute_batch(
            "CREATE TABLE image (
               deleted_at INTEGER,
               search_positive TEXT,
               search_negative TEXT
             );
             INSERT INTO image(deleted_at, search_positive, search_negative)
             VALUES (NULL, 'red dress 1girl', 'lowres');
             INSERT INTO image(deleted_at, search_positive, search_negative)
             VALUES (NULL, 'red sky', '');",
        )
        .unwrap();
        let words = fallback_suggestions(&conn, "red", 10).unwrap();
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].term, "red");
        assert_eq!(words[0].count, 2);
        let words = fallback_suggestions(&conn, "low", 10).unwrap();
        assert!(words.iter().any(|word| word.term == "lowres"));
    }
}
