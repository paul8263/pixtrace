use std::str::FromStr;

#[derive(Debug, Clone, Default)]
pub struct ParsedQuery {
    pub fts: String,
    pub filters: QueryFilters,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct QueryFilters {
    pub models: Vec<ListFilter>,
    pub samplers: Vec<ListFilter>,
    pub loras: Vec<ListFilter>,
    pub formats: Vec<ListFilter>,
    pub statuses: Vec<ListFilter>,
    pub seeds: Vec<NumberFilter<i64>>,
    pub steps: Vec<NumberFilter<i64>>,
    pub cfg: Vec<NumberFilter<f64>>,
    pub ratings: Vec<NumberFilter<i64>>,
    pub dates: Vec<DateFilter>,
    pub sizes: Vec<SizeFilter>,
    pub has_workflow: Vec<BoolFilter>,
    pub has_lora: Vec<BoolFilter>,
    pub has_error: Vec<BoolFilter>,
    pub unrated: bool,
}

#[derive(Debug, Clone)]
pub struct ListFilter {
    pub values: Vec<String>,
    pub exclude: bool,
    pub exact: bool,
}

#[derive(Debug, Clone)]
pub struct NumberFilter<T> {
    pub min: Option<T>,
    pub max: Option<T>,
    pub min_inclusive: bool,
    pub max_inclusive: bool,
    pub exclude: bool,
}

#[derive(Debug, Clone)]
pub struct DateFilter {
    pub from: Option<String>,
    pub from_inclusive: bool,
    pub to: Option<String>,
    pub to_inclusive: bool,
    pub exclude: bool,
}

#[derive(Debug, Clone)]
pub struct SizeFilter {
    pub width_min: Option<u32>,
    pub width_max: Option<u32>,
    pub width_min_inclusive: bool,
    pub width_max_inclusive: bool,
    pub height_min: Option<u32>,
    pub height_max: Option<u32>,
    pub height_min_inclusive: bool,
    pub height_max_inclusive: bool,
    pub exclude: bool,
}

#[derive(Debug, Clone)]
pub struct BoolFilter {
    pub exclude: bool,
}

#[derive(Debug, Clone)]
struct RawToken {
    text: String,
    phrase: bool,
    exclude: bool,
}

const FIELDS: &[&str] = &[
    "model", "sampler", "lora", "seed", "steps", "cfg", "rating", "date", "size", "format", "has",
    "status",
];

pub fn parse_query(input: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    let mut fts = Vec::new();
    for token in lex(input) {
        if !parse_field_token(&token, &mut parsed) {
            fts.push(serialize_token(&token));
        }
    }
    parsed.fts = fts.join(" ");
    parsed
}

fn lex(input: &str) -> Vec<RawToken> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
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
        let mut text = String::new();
        let mut phrase = false;
        while index < chars.len() && !chars[index].is_whitespace() {
            if chars[index] == '"' {
                phrase = true;
                index += 1;
                while index < chars.len() && chars[index] != '"' {
                    text.push(chars[index]);
                    index += 1;
                }
                if index < chars.len() {
                    index += 1;
                }
            } else {
                text.push(chars[index]);
                index += 1;
            }
        }
        if !text.is_empty() {
            tokens.push(RawToken {
                text,
                phrase,
                exclude,
            });
        }
    }
    tokens
}

fn parse_field_token(token: &RawToken, parsed: &mut ParsedQuery) -> bool {
    let Some((field, value)) = token.text.split_once(':') else {
        return false;
    };
    let field = field.to_ascii_lowercase();
    if !FIELDS.contains(&field.as_str()) {
        return false;
    }
    let value = value.trim();
    if value.is_empty() {
        return false;
    }

    let result =
        match field.as_str() {
            "model" => parse_list(value, token.exclude, false, &mut parsed.filters.models),
            "sampler" => parse_list(value, token.exclude, false, &mut parsed.filters.samplers),
            "lora" => parse_list(value, token.exclude, false, &mut parsed.filters.loras),
            "format" => parse_format(value, token.exclude, &mut parsed.filters.formats),
            "status" => parse_list(value, token.exclude, true, &mut parsed.filters.statuses),
            "seed" => parse_i64_filter(value, token.exclude)
                .map(|filter| parsed.filters.seeds.push(filter)),
            "steps" => parse_i64_filter(value, token.exclude)
                .map(|filter| parsed.filters.steps.push(filter)),
            "cfg" => {
                parse_f64_filter(value, token.exclude).map(|filter| parsed.filters.cfg.push(filter))
            }
            "rating" => {
                if value.eq_ignore_ascii_case("unrated") {
                    parsed.filters.unrated = !token.exclude;
                    Ok(())
                } else {
                    parse_rating_filter(value, token.exclude)
                        .map(|filter| parsed.filters.ratings.push(filter))
                }
            }
            "date" => parse_date_filter(value, token.exclude)
                .map(|filter| parsed.filters.dates.push(filter)),
            "size" => parse_size_filter(value, token.exclude)
                .map(|filter| parsed.filters.sizes.push(filter)),
            "has" => parse_has(value, token.exclude, parsed),
            _ => Ok(()),
        };

    match result {
        Ok(()) => true,
        Err(message) => {
            parsed.warnings.push(format!(
                "{message}（{}{}），已按普通关键词处理",
                if token.exclude { "-" } else { "" },
                token.text
            ));
            false
        }
    }
}

fn parse_list(
    value: &str,
    exclude: bool,
    exact: bool,
    target: &mut Vec<ListFilter>,
) -> Result<(), String> {
    let values = split_values(value)?;
    target.push(ListFilter {
        values,
        exclude,
        exact,
    });
    Ok(())
}

fn parse_format(value: &str, exclude: bool, target: &mut Vec<ListFilter>) -> Result<(), String> {
    let values = split_values(value)?
        .into_iter()
        .map(|value| value.to_ascii_lowercase())
        .collect::<Vec<_>>();
    if values
        .iter()
        .any(|value| !matches!(value.as_str(), "png" | "jpg" | "jpeg" | "webp"))
    {
        return Err(format!("不支持的格式: {value}"));
    }
    target.push(ListFilter {
        values,
        exclude,
        exact: true,
    });
    Ok(())
}

fn parse_has(value: &str, exclude: bool, parsed: &mut ParsedQuery) -> Result<(), String> {
    let values = split_values(value)?;
    for value in values {
        match value.to_ascii_lowercase().as_str() {
            "workflow" => parsed.filters.has_workflow.push(BoolFilter { exclude }),
            "lora" => parsed.filters.has_lora.push(BoolFilter { exclude }),
            "error" => parsed.filters.has_error.push(BoolFilter { exclude }),
            other => return Err(format!("未知的 has 值: {other}")),
        }
    }
    Ok(())
}

fn split_values(value: &str) -> Result<Vec<String>, String> {
    let values = value
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if values.is_empty() {
        Err("字段值为空".to_string())
    } else {
        Ok(values)
    }
}

fn parse_i64_filter(value: &str, exclude: bool) -> Result<NumberFilter<i64>, String> {
    let (min, max, min_inclusive, max_inclusive) = parse_bounds(value, |text| {
        text.parse::<i64>()
            .map_err(|_| format!("无法解析数字: {text}"))
    })?;
    validate_bounds(min, max)?;
    Ok(NumberFilter {
        min,
        max,
        min_inclusive,
        max_inclusive,
        exclude,
    })
}

fn parse_f64_filter(value: &str, exclude: bool) -> Result<NumberFilter<f64>, String> {
    let (min, max, min_inclusive, max_inclusive) = parse_bounds(value, |text| {
        let number = f64::from_str(text).map_err(|_| format!("无法解析数字: {text}"))?;
        if number.is_finite() {
            Ok(number)
        } else {
            Err(format!("无法解析数字: {text}"))
        }
    })?;
    validate_bounds(min, max)?;
    Ok(NumberFilter {
        min,
        max,
        min_inclusive,
        max_inclusive,
        exclude,
    })
}

fn parse_rating_filter(value: &str, exclude: bool) -> Result<NumberFilter<i64>, String> {
    let filter = parse_i64_filter(value, exclude)?;
    for bound in [filter.min, filter.max].into_iter().flatten() {
        if !(1..=5).contains(&bound) {
            return Err("评级需在 1 到 5 星之间".to_string());
        }
    }
    Ok(filter)
}

fn parse_bounds<T: Clone>(
    value: &str,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Result<(Option<T>, Option<T>, bool, bool), String> {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix(">=") {
        return Ok((Some(parse(rest)?), None, true, true));
    }
    if let Some(rest) = value.strip_prefix("<=") {
        return Ok((None, Some(parse(rest)?), true, true));
    }
    if let Some(rest) = value.strip_prefix('>') {
        return Ok((Some(parse(rest)?), None, false, true));
    }
    if let Some(rest) = value.strip_prefix('<') {
        return Ok((None, Some(parse(rest)?), true, false));
    }
    if let Some((left, right)) = value.split_once("..") {
        let min = if left.trim().is_empty() {
            None
        } else {
            Some(parse(left.trim())?)
        };
        let max = if right.trim().is_empty() {
            None
        } else {
            Some(parse(right.trim())?)
        };
        if min.is_none() && max.is_none() {
            return Err("区间两端不能同时为空".to_string());
        }
        return Ok((min, max, true, true));
    }
    let number = parse(value)?;
    Ok((Some(number.clone()), Some(number), true, true))
}

fn validate_bounds<T: PartialOrd>(min: Option<T>, max: Option<T>) -> Result<(), String> {
    if let (Some(min), Some(max)) = (min, max) {
        if min > max {
            return Err("区间起点大于终点".to_string());
        }
    }
    Ok(())
}

fn parse_date_filter(value: &str, exclude: bool) -> Result<DateFilter, String> {
    let (from, to, from_inclusive, to_inclusive) = parse_bounds(value, validate_date)?;
    Ok(DateFilter {
        from,
        from_inclusive,
        to,
        to_inclusive,
        exclude,
    })
}

fn validate_date(value: &str) -> Result<String, String> {
    let parts: Vec<&str> = value.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return Err(format!("日期格式应为 YYYY-MM-DD: {value}"));
    }
    let year = parts[0]
        .parse::<u32>()
        .map_err(|_| format!("日期格式应为 YYYY-MM-DD: {value}"))?;
    let month = parts[1]
        .parse::<u32>()
        .map_err(|_| format!("日期格式应为 YYYY-MM-DD: {value}"))?;
    let day = parts[2]
        .parse::<u32>()
        .map_err(|_| format!("日期格式应为 YYYY-MM-DD: {value}"))?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(format!("日期格式应为 YYYY-MM-DD: {value}"));
    }
    Ok(value.to_string())
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_size_filter(value: &str, exclude: bool) -> Result<SizeFilter, String> {
    let mut filter = SizeFilter {
        width_min: None,
        width_max: None,
        width_min_inclusive: true,
        width_max_inclusive: true,
        height_min: None,
        height_max: None,
        height_min_inclusive: true,
        height_max_inclusive: true,
        exclude,
    };

    if let Some((left, right)) = value.split_once("..") {
        let (min_width, min_height) = parse_dimensions(left)?;
        let (max_width, max_height) = parse_dimensions(right)?;
        filter.width_min = min_width;
        filter.width_max = max_width;
        filter.height_min = min_height;
        filter.height_max = max_height;
    } else if let Some(rest) = value.strip_prefix(">=") {
        let (width, height) = parse_dimensions(rest)?;
        filter.width_min = width;
        filter.height_min = height;
    } else if let Some(rest) = value.strip_prefix("<=") {
        let (width, height) = parse_dimensions(rest)?;
        filter.width_max = width;
        filter.height_max = height;
    } else if let Some(rest) = value.strip_prefix('>') {
        let (width, height) = parse_dimensions(rest)?;
        filter.width_min = width;
        filter.height_min = height;
        filter.width_min_inclusive = false;
        filter.height_min_inclusive = false;
    } else if let Some(rest) = value.strip_prefix('<') {
        let (width, height) = parse_dimensions(rest)?;
        filter.width_max = width;
        filter.height_max = height;
        filter.width_max_inclusive = false;
        filter.height_max_inclusive = false;
    } else {
        let (width, height) = parse_dimensions(value)?;
        filter.width_min = width;
        filter.width_max = width;
        filter.height_min = height;
        filter.height_max = height;
    }

    if filter.width_min.is_none()
        && filter.width_max.is_none()
        && filter.height_min.is_none()
        && filter.height_max.is_none()
    {
        return Err("尺寸条件不能全为 *".to_string());
    }
    if let (Some(min), Some(max)) = (filter.width_min, filter.width_max) {
        if min > max {
            return Err("宽度区间起点大于终点".to_string());
        }
    }
    if let (Some(min), Some(max)) = (filter.height_min, filter.height_max) {
        if min > max {
            return Err("高度区间起点大于终点".to_string());
        }
    }
    Ok(filter)
}

fn parse_dimensions(value: &str) -> Result<(Option<u32>, Option<u32>), String> {
    let Some((width, height)) = value.trim().split_once('x') else {
        return Err(format!("尺寸格式应为 宽x高: {value}"));
    };
    let parse = |text: &str| -> Result<Option<u32>, String> {
        let text = text.trim();
        if text == "*" {
            return Ok(None);
        }
        text.parse::<u32>()
            .map(Some)
            .map_err(|_| format!("无法解析尺寸: {value}"))
    };
    Ok((parse(width)?, parse(height)?))
}

fn serialize_token(token: &RawToken) -> String {
    let body = if token.phrase {
        format!("\"{}\"", token.text.replace('"', ""))
    } else {
        token.text.clone()
    };
    format!("{}{}", if token.exclude { "-" } else { "" }, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_fields() {
        let parsed = parse_query(
            "red dress model:sdxl sampler:euler lora:detail steps:>=20 cfg:5..8 rating:>=4 format:webp has:workflow",
        );
        assert_eq!(parsed.warnings.len(), 0);
        assert_eq!(parsed.fts, "red dress");
        assert_eq!(parsed.filters.models[0].values, vec!["sdxl"]);
        assert_eq!(parsed.filters.samplers[0].values, vec!["euler"]);
        assert_eq!(parsed.filters.loras[0].values, vec!["detail"]);
        assert_eq!(parsed.filters.steps[0].min, Some(20));
        assert_eq!(parsed.filters.cfg[0].min, Some(5.0));
        assert_eq!(parsed.filters.cfg[0].max, Some(8.0));
        assert_eq!(parsed.filters.ratings[0].min, Some(4));
        assert_eq!(parsed.filters.formats[0].values, vec!["webp"]);
        assert_eq!(parsed.filters.has_workflow.len(), 1);
    }

    #[test]
    fn parses_exclusion_and_quoted_values() {
        let parsed = parse_query("-\"red dress\" -model:\"sd xl\"");
        assert_eq!(parsed.fts, "-\"red dress\"");
        assert!(parsed.filters.models[0].exclude);
        assert_eq!(parsed.filters.models[0].values, vec!["sd xl"]);
    }

    #[test]
    fn parses_size_and_date_ranges() {
        let parsed = parse_query("size:>=1024x768 date:2026-01-01..2026-06-30");
        assert_eq!(parsed.filters.sizes[0].width_min, Some(1024));
        assert_eq!(parsed.filters.sizes[0].height_min, Some(768));
        assert_eq!(parsed.filters.dates[0].from.as_deref(), Some("2026-01-01"));
        assert_eq!(parsed.filters.dates[0].to.as_deref(), Some("2026-06-30"));
    }

    #[test]
    fn parses_status_and_unrated_rating() {
        let parsed = parse_query("status:partial rating:unrated");
        assert!(parsed.warnings.is_empty());
        assert_eq!(parsed.filters.statuses[0].values, vec!["partial"]);
        assert!(parsed.filters.unrated);
        assert!(parsed.filters.ratings.is_empty());
    }

    #[test]
    fn invalid_field_degrades_to_keyword_with_warning() {
        let parsed = parse_query("steps:abc model:sdxl");
        assert_eq!(parsed.fts, "steps:abc");
        assert_eq!(parsed.warnings.len(), 1);
        assert_eq!(parsed.filters.models[0].values, vec!["sdxl"]);
    }

    #[test]
    fn unknown_field_stays_keyword() {
        let parsed = parse_query("foo:bar");
        assert_eq!(parsed.fts, "foo:bar");
        assert!(parsed.warnings.is_empty());
    }
}
