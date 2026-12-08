use std::collections::{HashMap, HashSet};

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

#[tauri::command]
pub async fn get_prompt_word_frequencies(
    app: AppHandle,
    limit: Option<u32>,
) -> Result<Vec<WordFrequency>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        get_prompt_word_frequencies_impl(state, limit.unwrap_or(5000))
    })
    .await
    .map_err(|error| error.to_string())?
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

fn get_prompt_word_frequencies_impl(
    state: State<'_, AppState>,
    limit: u32,
) -> Result<Vec<WordFrequency>, String> {
    let limit = limit.clamp(50, 20_000) as usize;
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Ok(Vec::new());
    };
    match vocabulary_frequencies(&workspace.db, limit) {
        Ok(words) => Ok(words),
        Err(error) => {
            tracing::debug!(%error, "fts5vocab unavailable, falling back");
            fallback_frequencies(&workspace.db, limit).map_err(|error| error.to_string())
        }
    }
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
    let workspace = state
        .workspace
        .lock()
        .map_err(|_| "工作区状态锁已损坏".to_string())?;
    let Some(workspace) = workspace.as_ref() else {
        return Ok(Vec::new());
    };
    match vocabulary_suggestions(&workspace.db, prefix, limit) {
        Ok(words) => Ok(words),
        Err(error) => {
            tracing::debug!(%error, "fts5vocab unavailable for suggestions, falling back");
            fallback_suggestions(&workspace.db, prefix, limit).map_err(|error| error.to_string())
        }
    }
}

pub(crate) fn vocabulary_frequencies(
    conn: &Connection,
    limit: usize,
) -> anyhow::Result<Vec<WordFrequency>> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.image_fts_vocab;
         CREATE VIRTUAL TABLE temp.image_fts_vocab
         USING fts5vocab(main, image_fts, 'col');",
    )?;
    let mut statement = conn.prepare(
        "SELECT term, doc FROM temp.image_fts_vocab
         WHERE col = 'positive'
         ORDER BY doc DESC, term ASC
         LIMIT ?1",
    )?;
    let rows = statement.query_map([limit as i64], |row| {
        Ok(WordFrequency {
            term: row.get(0)?,
            count: row.get::<_, i64>(1)?.max(0) as u64,
        })
    })?;
    let mut words = Vec::new();
    for row in rows {
        let word = row?;
        if meaningful(&word.term) {
            words.push(word);
        }
    }
    drop(statement);
    let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.image_fts_vocab;");
    Ok(words)
}

fn vocabulary_suggestions(
    conn: &Connection,
    prefix: &str,
    limit: usize,
) -> anyhow::Result<Vec<WordFrequency>> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.image_fts_vocab;
         CREATE VIRTUAL TABLE temp.image_fts_vocab
         USING fts5vocab(main, image_fts, 'col');",
    )?;
    let pattern = format!("{}%", escape_like(prefix));
    let mut statement = conn.prepare(
        "SELECT term, MAX(doc) AS frequency
         FROM temp.image_fts_vocab
         WHERE col IN ('positive', 'negative')
           AND term LIKE ?1 ESCAPE '\\'
         GROUP BY term
         ORDER BY frequency DESC, term ASC
         LIMIT ?2",
    )?;
    let rows = statement.query_map(rusqlite::params![pattern, limit as i64], |row| {
        Ok(WordFrequency {
            term: row.get(0)?,
            count: row.get::<_, i64>(1)?.max(0) as u64,
        })
    })?;
    let mut words = Vec::new();
    for row in rows {
        let word = row?;
        if meaningful(&word.term) {
            words.push(word);
        }
    }
    drop(statement);
    let _ = conn.execute_batch("DROP TABLE IF EXISTS temp.image_fts_vocab;");
    Ok(words)
}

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

fn escape_like(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '%' | '_' | '\\') {
            output.push('\\');
        }
        output.push(ch);
    }
    output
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
