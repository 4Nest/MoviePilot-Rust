use super::expression::{parse_filter_rule, FilterError, FilterResult, RuleExpr};
use super::model::{FilterGroup, MediaSnapshot, RuleMatcher, RuleSpec, TorrentSnapshot};
use super::redos::has_regex_redos_risk;
use crate::metainfo::{build_meta_info, ParseOptions};
use crate::support::cache::BoundedCache;
use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

static REGEX_CACHE: Lazy<Mutex<BoundedCache<String, Option<FancyRegex>>>> =
    Lazy::new(|| Mutex::new(BoundedCache::new(256)));
const SIZE_UNIT: f64 = 1024.0 * 1024.0;
const REGEX_BACKTRACK_LIMIT: usize = 10_000;

type FilterOutput = (Vec<(usize, i64)>, Vec<String>);

struct FilterContext<'a> {
    matcher: &'a RuleMatcher,
    media: &'a MediaSnapshot,
    metainfo_options: &'a ParseOptions,
}

#[derive(Default)]
struct FilterTrace {
    messages: Vec<String>,
}

enum TraceEvent {
    RuleMissing { rule_name: String },
    TmdbMatched { rule_name: String },
    TmdbMismatch { rule_name: String },
    IncludeMissing { includes: Vec<String> },
    ExcludeMatched { exclude: String },
    SizeMismatch { size_range: String },
    SeedersMismatch { seeders: i64 },
    DownloadFactorMismatch { download_factor: f64 },
    PublishTimeBelow { min_minutes: f64 },
    PublishTimeRangeMismatch { min_minutes: f64, max_minutes: f64 },
    PriorityMatched { priority: i64 },
    GroupMismatch { group_name: String },
}

/// 对纯 Rust 快照执行完整过滤，并返回索引优先级和可选追踪消息。
pub(crate) fn filter_torrents(
    groups: &[FilterGroup],
    torrents: &[TorrentSnapshot],
    matcher: &RuleMatcher,
    media: &MediaSnapshot,
    metainfo_options: &Arc<ParseOptions>,
    collect_trace: bool,
) -> FilterResult<FilterOutput> {
    if groups.is_empty() {
        let kept = torrents
            .iter()
            .enumerate()
            .map(|(index, torrent)| (index, torrent.pri_order))
            .collect();
        return Ok((kept, Vec::new()));
    }
    let mut results = Vec::new();
    let mut traces = Vec::new();
    let mut parsed_rule_cache: HashMap<String, RuleExpr> = HashMap::new();
    let mut episode_count_cache: HashMap<String, i64> = HashMap::new();
    let context = FilterContext {
        matcher,
        media,
        metainfo_options,
    };
    for (index, torrent) in torrents.iter().enumerate() {
        let mut trace = collect_trace.then(FilterTrace::default);
        if let Some(priority) = match_torrent(
            torrent,
            groups,
            &context,
            &mut parsed_rule_cache,
            &mut episode_count_cache,
            trace.as_mut(),
        )? {
            results.push((index, priority));
        }
        if let Some(trace) = trace {
            traces.extend(trace.messages);
        }
    }
    Ok((results, traces))
}

impl FilterTrace {
    /// 记录与 Python 旧过滤路径一致的调试日志文本。
    fn push(&mut self, torrent: &TorrentSnapshot, event: TraceEvent) {
        let message = match event {
            TraceEvent::RuleMissing { rule_name } => format!("规则 {rule_name} 不存在"),
            TraceEvent::TmdbMatched { rule_name } => {
                format!(
                    "种子 {} - {} 符合 {} 的TMDB规则，匹配成功",
                    torrent.site_name, torrent.title, rule_name
                )
            }
            TraceEvent::TmdbMismatch { rule_name } => {
                format!(
                    "种子 {} - {} 未通过 {}：tmdb_mismatch",
                    torrent.site_name, torrent.title, rule_name
                )
            }
            TraceEvent::IncludeMissing { includes } => {
                format!(
                    "种子 {} - {} 不包含任何项 {}",
                    torrent.site_name,
                    torrent.title,
                    format_string_list(&includes)
                )
            }
            TraceEvent::ExcludeMatched { exclude } => {
                format!(
                    "种子 {} - {} 包含 {}",
                    torrent.site_name, torrent.title, exclude
                )
            }
            TraceEvent::SizeMismatch { size_range } => {
                format!(
                    "种子 {} - {} 大小 {} 不在范围 {}MB",
                    torrent.site_name,
                    torrent.title,
                    format_filesize(torrent.size),
                    size_range
                )
            }
            TraceEvent::SeedersMismatch { seeders } => {
                format!(
                    "种子 {} - {} 做种人数 {} 小于 {}",
                    torrent.site_name, torrent.title, torrent.seeders, seeders
                )
            }
            TraceEvent::DownloadFactorMismatch { download_factor } => {
                format!(
                    "种子 {} - {} FREE值 {} 不是 {}",
                    torrent.site_name,
                    torrent.title,
                    format_optional_f64(torrent.downloadvolumefactor),
                    format_f64(download_factor)
                )
            }
            TraceEvent::PublishTimeBelow { min_minutes } => {
                format!(
                    "种子 {} - {} 发布时间 {} 小于 {}",
                    torrent.site_name,
                    torrent.title,
                    format_f64(torrent.pub_minutes),
                    format_f64(min_minutes)
                )
            }
            TraceEvent::PublishTimeRangeMismatch {
                min_minutes,
                max_minutes,
            } => {
                format!(
                    "种子 {} - {} 发布时间 {} 不在 {}-{} 时间区间",
                    torrent.site_name,
                    torrent.title,
                    format_f64(torrent.pub_minutes),
                    format_f64(min_minutes),
                    format_f64(max_minutes)
                )
            }
            TraceEvent::PriorityMatched { priority } => {
                format!(
                    "种子 {} - {} 优先级为 {}",
                    torrent.site_name,
                    torrent.title,
                    100 - priority + 1
                )
            }
            TraceEvent::GroupMismatch { group_name } => {
                format!(
                    "种子 {} - {} {} 不匹配 {} 过滤规则",
                    torrent.site_name, torrent.title, torrent.description, group_name
                )
            }
        };
        self.messages.push(message);
    }
}

/// 执行完整种子过滤并返回匹配优先级。
fn match_torrent(
    torrent: &TorrentSnapshot,
    groups: &[FilterGroup],
    context: &FilterContext<'_>,
    parsed_rule_cache: &mut HashMap<String, RuleExpr>,
    episode_count_cache: &mut HashMap<String, i64>,
    mut trace: Option<&mut FilterTrace>,
) -> FilterResult<Option<i64>> {
    let mut combined_rank: i64 = 0;
    for group in groups {
        let level_count = group.levels.len().max(1) as i64;
        let mut matched_rank = None;
        for (idx, level) in group.levels.iter().enumerate() {
            let expr = parse_cached_expr(level, parsed_rule_cache)?;
            if match_group(
                torrent,
                expr,
                context.matcher,
                context.media,
                context.metainfo_options,
                episode_count_cache,
                trace.as_deref_mut(),
            )? {
                let rank = idx as i64;
                let level_priority = 100i64 - rank;
                matched_rank = Some(rank);
                if let Some(trace) = trace.as_deref_mut() {
                    trace.push(
                        torrent,
                        TraceEvent::PriorityMatched {
                            priority: level_priority,
                        },
                    );
                }
                break;
            }
        }
        match matched_rank {
            Some(rank) => {
                combined_rank = combined_rank
                    .saturating_mul(level_count)
                    .saturating_add(rank)
                    .min(1_000_000_000);
            }
            None => {
                if let Some(trace) = trace.as_deref_mut() {
                    trace.push(
                        torrent,
                        TraceEvent::GroupMismatch {
                            group_name: effective_group_name(group),
                        },
                    );
                }
                return Ok(None);
            }
        }
    }
    Ok(Some(100i64 - combined_rank))
}

/// 延迟解析并缓存优先级层级表达式，保持命中高优先级后不解析低层级的语义。
fn parse_cached_expr<'a>(
    level: &str,
    parsed_rule_cache: &'a mut HashMap<String, RuleExpr>,
) -> FilterResult<&'a RuleExpr> {
    if !parsed_rule_cache.contains_key(level) {
        let expr = parse_filter_rule(level)?;
        parsed_rule_cache.insert(level.to_string(), expr);
    }
    Ok(parsed_rule_cache.get(level).expect("cached rule exists"))
}

/// 递归求值规则布尔表达式。
fn match_group(
    torrent: &TorrentSnapshot,
    expr: &RuleExpr,
    matcher: &RuleMatcher,
    media: &MediaSnapshot,
    metainfo_options: &ParseOptions,
    episode_count_cache: &mut HashMap<String, i64>,
    mut trace: Option<&mut FilterTrace>,
) -> FilterResult<bool> {
    match expr {
        RuleExpr::Name(name) => match_rule(
            torrent,
            name,
            matcher,
            media,
            metainfo_options,
            episode_count_cache,
            trace,
        ),
        RuleExpr::Not(inner) => Ok(!match_group(
            torrent,
            inner,
            matcher,
            media,
            metainfo_options,
            episode_count_cache,
            trace,
        )?),
        RuleExpr::And(left, right) => {
            if !match_group(
                torrent,
                left,
                matcher,
                media,
                metainfo_options,
                episode_count_cache,
                trace.as_deref_mut(),
            )? {
                return Ok(false);
            }
            match_group(
                torrent,
                right,
                matcher,
                media,
                metainfo_options,
                episode_count_cache,
                trace,
            )
        }
        RuleExpr::Or(left, right) => {
            if match_group(
                torrent,
                left,
                matcher,
                media,
                metainfo_options,
                episode_count_cache,
                trace.as_deref_mut(),
            )? {
                return Ok(true);
            }
            match_group(
                torrent,
                right,
                matcher,
                media,
                metainfo_options,
                episode_count_cache,
                trace,
            )
        }
    }
}

/// 执行单条规则匹配。
fn match_rule(
    torrent: &TorrentSnapshot,
    rule_name: &str,
    matcher: &RuleMatcher,
    media: &MediaSnapshot,
    metainfo_options: &ParseOptions,
    episode_count_cache: &mut HashMap<String, i64>,
    mut trace: Option<&mut FilterTrace>,
) -> FilterResult<bool> {
    let Some(rule) = matcher.get(rule_name) else {
        if let Some(trace) = trace.as_mut() {
            trace.push(
                torrent,
                TraceEvent::RuleMissing {
                    rule_name: rule_name.to_string(),
                },
            );
        }
        return Ok(false);
    };
    let has_tmdb_condition = rule.tmdb.values().any(|value| !value.trim().is_empty());
    if has_tmdb_condition && match_tmdb_rule(rule, media) {
        if let Some(trace) = trace.as_mut() {
            trace.push(
                torrent,
                TraceEvent::TmdbMatched {
                    rule_name: rule_name.to_string(),
                },
            );
        }
        return Ok(true);
    }
    let has_other_conditions = !rule.includes.is_empty()
        || !rule.excludes.is_empty()
        || rule.size_range.is_some()
        || rule.seeders.is_some_and(|v| v > 0)
        || rule.download_factor.is_some()
        || rule.publish_time.is_some();
    if has_tmdb_condition && !has_other_conditions {
        if let Some(trace) = trace.as_mut() {
            trace.push(
                torrent,
                TraceEvent::TmdbMismatch {
                    rule_name: rule_name.to_string(),
                },
            );
        }
        return Ok(false);
    }
    let content = rule_match_content(rule, torrent);
    let includes = rule.includes.clone();
    if !includes.is_empty() {
        let mut included = false;
        for pattern in &includes {
            if regex_search(pattern, &content) {
                included = true;
                break;
            }
        }
        if !included {
            if let Some(trace) = trace.as_mut() {
                trace.push(torrent, TraceEvent::IncludeMissing { includes });
            }
            return Ok(false);
        }
    }
    let excludes = rule.excludes.clone();
    for pattern in excludes {
        if regex_search(&pattern, &content) {
            if let Some(trace) = trace.as_mut() {
                trace.push(torrent, TraceEvent::ExcludeMatched { exclude: pattern });
            }
            return Ok(false);
        }
    }
    if let Some(size_range) = rule.size_range.clone() {
        if !match_size(torrent, &size_range, metainfo_options, episode_count_cache) {
            if let Some(trace) = trace.as_mut() {
                trace.push(torrent, TraceEvent::SizeMismatch { size_range });
            }
            return Ok(false);
        }
    }
    if let Some(seeders) = rule.seeders {
        if seeders > 0 && torrent.seeders < seeders {
            if let Some(trace) = trace.as_mut() {
                trace.push(torrent, TraceEvent::SeedersMismatch { seeders });
            }
            return Ok(false);
        }
    }
    if let Some(download_factor) = rule.download_factor {
        if torrent.downloadvolumefactor != Some(download_factor) {
            if let Some(trace) = trace.as_mut() {
                trace.push(
                    torrent,
                    TraceEvent::DownloadFactorMismatch { download_factor },
                );
            }
            return Ok(false);
        }
    }
    if let Some(publish_time) = rule.publish_time.as_deref() {
        if let Some(event) = match_publish_time_event(torrent.pub_minutes, publish_time)? {
            if let Some(trace) = trace.as_mut() {
                trace.push(torrent, event);
            }
            return Ok(false);
        }
    }
    Ok(true)
}

/// 判断规则中的 TMDB 条件是否匹配媒体信息。
fn match_tmdb_rule(rule: &RuleSpec, media: &MediaSnapshot) -> bool {
    if rule.tmdb.is_empty() || !media.available {
        return false;
    }
    for (key, value) in &rule.tmdb {
        if !media.matches(key, value) {
            return false;
        }
    }
    true
}

/// 计算规则实际用于正则匹配的内容；显式指定 match 字段但字段全空时返回空串，绝不回退全文。
fn rule_match_content(rule: &RuleSpec, torrent: &TorrentSnapshot) -> String {
    if rule.match_fields.is_empty() {
        return torrent.default_content();
    }
    let mut content = Vec::new();
    for field in &rule.match_fields {
        if let Some(values) = torrent.field_values(field) {
            content.extend(values.iter().filter(|item| !item.is_empty()).cloned());
        }
    }
    content.join(" ")
}

/// 匹配大小范围，剧集按总集数折算单集大小。
fn match_size(
    torrent: &TorrentSnapshot,
    size_range: &str,
    metainfo_options: &ParseOptions,
    episode_count_cache: &mut HashMap<String, i64>,
) -> bool {
    if size_range.trim().is_empty() {
        return true;
    }
    let cache_key = format!("{}\n{}", torrent.title, torrent.description);
    let episode_count = match episode_count_cache.get(&cache_key) {
        Some(value) => *value,
        None => {
            let value = build_meta_info(
                torrent.title.as_str(),
                Some(torrent.description.as_str()),
                metainfo_options,
                true,
            )
            .total_episode;
            episode_count_cache.insert(cache_key, value);
            value
        }
    }
    .max(1) as f64;
    let raw_size = if torrent.size.is_finite() && torrent.size >= 0.0 {
        torrent.size
    } else {
        0.0
    };
    let torrent_size = raw_size / episode_count;
    match parse_size_range(size_range) {
        SizeRange::Between(min, max) => min <= torrent_size && torrent_size <= max,
        SizeRange::Gte(min) => torrent_size >= min,
        SizeRange::Gt(min) => torrent_size > min,
        SizeRange::Lte(max) => torrent_size <= max,
        SizeRange::Lt(max) => torrent_size < max,
        SizeRange::Unknown => false,
    }
}

enum SizeRange {
    Between(f64, f64),
    Gte(f64),
    Gt(f64),
    Lte(f64),
    Lt(f64),
    Unknown,
}

fn parse_non_negative_finite(value: &str) -> Option<f64> {
    let parsed = value.trim().parse::<f64>().ok()?;
    (parsed.is_finite() && parsed >= 0.0).then_some(parsed)
}

/// 解析大小规则（单位 MB），与 Python `_parse_size_range` 保持 100% 一致语义。
fn parse_size_range(size_range: &str) -> SizeRange {
    let normalized = size_range.trim();
    if normalized.is_empty() {
        return SizeRange::Unknown;
    }
    if let Some(value) = normalized.strip_prefix(">=") {
        return parse_non_negative_finite(value)
            .map(|v| SizeRange::Gte(v * SIZE_UNIT))
            .unwrap_or(SizeRange::Unknown);
    }
    if let Some(value) = normalized.strip_prefix('>') {
        return parse_non_negative_finite(value)
            .map(|v| SizeRange::Gt(v * SIZE_UNIT))
            .unwrap_or(SizeRange::Unknown);
    }
    if let Some(value) = normalized.strip_prefix("<=") {
        return parse_non_negative_finite(value)
            .map(|v| SizeRange::Lte(v * SIZE_UNIT))
            .unwrap_or(SizeRange::Unknown);
    }
    if let Some(value) = normalized.strip_prefix('<') {
        return parse_non_negative_finite(value)
            .map(|v| SizeRange::Lt(v * SIZE_UNIT))
            .unwrap_or(SizeRange::Unknown);
    }
    if let Some((left, right)) = normalized.split_once('-') {
        let left_str = left.trim();
        let right_str = right.trim();
        if !left_str.is_empty() && !right_str.is_empty() {
            if let (Some(mut min_val), Some(mut max_val)) = (
                parse_non_negative_finite(left_str),
                parse_non_negative_finite(right_str),
            ) {
                if min_val > max_val {
                    std::mem::swap(&mut min_val, &mut max_val);
                }
                return SizeRange::Between(min_val * SIZE_UNIT, max_val * SIZE_UNIT);
            }
        }
    }
    SizeRange::Unknown
}

/// 返回发布时间规则不匹配原因，供调试日志复用。
fn match_publish_time_event(
    pub_minutes: f64,
    publish_time: &str,
) -> FilterResult<Option<TraceEvent>> {
    let values = publish_time
        .split('-')
        .map(|item| parse_f64(item, "发布时间规则"))
        .collect::<FilterResult<Vec<_>>>()?;
    if values.len() == 1 {
        if pub_minutes < values[0] {
            return Ok(Some(TraceEvent::PublishTimeBelow {
                min_minutes: values[0],
            }));
        }
        Ok(None)
    } else if values.len() >= 2 {
        if !(values[0] <= pub_minutes && pub_minutes <= values[1]) {
            return Ok(Some(TraceEvent::PublishTimeRangeMismatch {
                min_minutes: values[0],
                max_minutes: values[1],
            }));
        }
        Ok(None)
    } else {
        Ok(None)
    }
}

/// 执行忽略大小写的安全正则搜索：先做静态 ReDoS 拦截，非法正则与回溯超限安全降级返回 false。
fn regex_search(pattern: &str, content: &str) -> bool {
    let cache_key = format!("(?i){pattern}");
    let cached = {
        let mut cache = REGEX_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.get_cloned(&cache_key)
    };
    if let Some(entry) = cached {
        return entry
            .as_ref()
            .and_then(|regex| regex.is_match(content).ok())
            .unwrap_or(false);
    }
    let compiled = if has_regex_redos_risk(pattern) {
        None
    } else {
        FancyRegexBuilder::new(&cache_key)
            .backtrack_limit(REGEX_BACKTRACK_LIMIT)
            .build()
            .ok()
    };
    let matched = compiled
        .as_ref()
        .and_then(|regex| regex.is_match(content).ok())
        .unwrap_or(false);
    let mut cache = REGEX_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.insert(cache_key, compiled);
    matched
}

/// 返回规则组日志展示名称，匹配 Python 旧路径的 name/rule_string 回退顺序。
fn effective_group_name(group: &FilterGroup) -> String {
    if group.name.is_empty() {
        group.rule_string.clone()
    } else {
        group.name.clone()
    }
}

/// 按 MoviePilot Python 侧 str_filesize 的主要格式输出大小。
fn format_filesize(size: f64) -> String {
    let units = [
        (1024.0 - 1.0, "K"),
        (1024.0_f64.powi(2) - 1.0, "M"),
        (1024.0_f64.powi(3) - 1.0, "G"),
        (1024.0_f64.powi(4) - 1.0, "T"),
    ];
    let index = units
        .iter()
        .position(|(threshold, _)| size <= *threshold)
        .map(|index| index as isize - 1)
        .unwrap_or(units.len() as isize - 1);
    if index == -1 {
        format!("{}B", format_f64(size))
    } else {
        let (base, unit) = units[index as usize];
        format!("{}{}", format_f64(round_to(size / (base + 1.0), 2)), unit)
    }
}

/// 格式化可选浮点值，保持 None 文本与 Python 日志一致。
fn format_optional_f64(value: Option<f64>) -> String {
    match value {
        Some(value) => format_f64(value),
        None => "None".to_string(),
    }
}

/// 按 Python 字符串列表展示形式格式化规则项。
fn format_string_list(values: &[String]) -> String {
    let items = values
        .iter()
        .map(|value| format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'")))
        .collect::<Vec<_>>();
    format!("[{}]", items.join(", "))
}

/// 格式化浮点数，去掉无意义的小数 0。
fn format_f64(value: f64) -> String {
    let rounded = round_to(value, 6);
    if (rounded.fract()).abs() < f64::EPSILON {
        format!("{}", rounded as i64)
    } else {
        let text = format!("{rounded:.6}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// 按指定小数位四舍五入。
fn round_to(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    (value * factor).round() / factor
}

/// 解析浮点数字符串，保持 Python float 转换失败时抛异常的语义。
fn parse_f64(value: &str, context: &str) -> FilterResult<f64> {
    value
        .trim()
        .parse::<f64>()
        .map_err(|error| FilterError::new(format!("{context}解析失败: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metainfo::ParseOptions;

    fn make_torrent(
        title: &str,
        desc: &str,
        labels: &[&str],
        size_mb: f64,
        pri: i64,
    ) -> TorrentSnapshot {
        let mut fields = HashMap::new();
        if !title.is_empty() {
            fields.insert("title".to_string(), vec![title.to_string()]);
        }
        if !desc.is_empty() {
            fields.insert("description".to_string(), vec![desc.to_string()]);
        }
        if !labels.is_empty() {
            fields.insert(
                "labels".to_string(),
                labels.iter().map(|s| s.to_string()).collect(),
            );
        }
        TorrentSnapshot::new(
            "TestSite".to_string(),
            title.to_string(),
            desc.to_string(),
            labels.iter().map(|s| s.to_string()).collect(),
            fields,
            size_mb * SIZE_UNIT,
            10,
            Some(1.0),
            30.0,
            pri,
        )
    }

    fn default_opts() -> Arc<ParseOptions> {
        ParseOptions::empty()
    }

    #[test]
    fn size_range_aligns_all_six_boundary_semantics() {
        let opts = default_opts();
        let media = MediaSnapshot::new(false, HashMap::new());
        let torrent_100 = make_torrent("Movie 1080p", "", &[], 100.0, 0);
        let torrent_150 = make_torrent("Movie 1080p", "", &[], 150.0, 0);

        let check = |range: &str, torrent: &TorrentSnapshot| -> bool {
            let mut rules = HashMap::new();
            rules.insert(
                "SZ".to_string(),
                RuleSpec {
                    size_range: Some(range.to_string()),
                    ..RuleSpec::default()
                },
            );
            let matcher = RuleMatcher::new(rules);
            let groups = vec![FilterGroup::new("g".to_string(), "SZ".to_string()).unwrap()];
            let (res, _) = filter_torrents(
                &groups,
                std::slice::from_ref(torrent),
                &matcher,
                &media,
                &opts,
                false,
            )
            .expect("size_range should not error");
            !res.is_empty()
        };

        // 1. 严格大于/小于拒绝边界 100MB
        assert!(!check(">100", &torrent_100));
        assert!(check(">100", &torrent_150));
        assert!(!check("<100", &torrent_100));
        assert!(check("<150", &torrent_100));
        // 2. >= / <= 放行边界且不抛错
        assert!(check(">=100", &torrent_100));
        assert!(check("<=100", &torrent_100));
        // 3. 反向区间自动交换归一化
        assert!(check("200-100", &torrent_150));
        assert!(check("200-100", &torrent_100));
        // 4. 非有限值 0-inf / nan 拒绝且不抛错
        assert!(!check("0-inf", &torrent_100));
        assert!(!check("0-nan", &torrent_100));
        // 5. 负值 >-10 / -10-200 拒绝且不抛错
        assert!(!check(">-10", &torrent_100));
        assert!(!check("-10-200", &torrent_100));
        // 6. 非法单值/文本安全拒绝且不抛错
        assert!(!check("100", &torrent_100));
        assert!(!check(">=abc", &torrent_100));
    }

    #[test]
    fn empty_groups_keep_all_torrents_and_empty_tier_errors_when_reached() {
        let opts = default_opts();
        let media = MediaSnapshot::new(false, HashMap::new());
        let matcher = RuleMatcher::new(HashMap::from([(
            "R1".to_string(),
            RuleSpec {
                includes: vec!["alpha".to_string()],
                ..RuleSpec::default()
            },
        )]));
        let t1 = make_torrent("alpha", "", &[], 100.0, 42);
        let t2 = make_torrent("beta", "", &[], 100.0, 7);

        // 空 rule_string 组全部跳过后应保留所有种子原 pri_order
        assert!(FilterGroup::new("empty".to_string(), "   ".to_string()).is_none());
        let (kept, _) = filter_torrents(&[], &[t1, t2], &matcher, &media, &opts, false).unwrap();
        assert_eq!(kept, vec![(0, 42), (1, 7)]);

        // R1 > > R2：命中 R1 时延迟解析不报错，未命中 R1 落入空层级时返回错误
        let group = FilterGroup::new("g".to_string(), "R1 > > R2".to_string()).unwrap();
        assert_eq!(group.levels, vec!["R1", "", "R2"]);
        let t_hit = make_torrent("alpha", "", &[], 100.0, 0);
        let (hit_res, _) = filter_torrents(
            std::slice::from_ref(&group),
            &[t_hit],
            &matcher,
            &media,
            &opts,
            false,
        )
        .unwrap();
        assert_eq!(hit_res, vec![(0, 100)]);

        let t_miss = make_torrent("other", "", &[], 100.0, 0);
        assert!(filter_torrents(&[group], &[t_miss], &matcher, &media, &opts, false).is_err());
    }

    #[test]
    fn redos_invalid_regex_empty_desc_match_fields_and_pure_tmdb() {
        let opts = default_opts();
        let mut rules = HashMap::new();
        rules.insert(
            "REDOS".to_string(),
            RuleSpec {
                includes: vec![r"(a+)+\1b".to_string()],
                ..RuleSpec::default()
            },
        );
        rules.insert(
            "BADRE".to_string(),
            RuleSpec {
                includes: vec!["[unclosed".to_string()],
                ..RuleSpec::default()
            },
        );
        rules.insert(
            "NOONE".to_string(),
            RuleSpec {
                excludes: vec!["one".to_string(), "none".to_string()],
                ..RuleSpec::default()
            },
        );
        rules.insert(
            "GZ".to_string(),
            RuleSpec {
                includes: vec!["官方".to_string()],
                match_fields: vec!["labels".to_string()],
                ..RuleSpec::default()
            },
        );
        rules.insert(
            "ONLYTMDB".to_string(),
            RuleSpec {
                tmdb: HashMap::from([("title_year".to_string(), "TestMovie (2024)".to_string())]),
                ..RuleSpec::default()
            },
        );
        let matcher = RuleMatcher::new(rules);
        let empty_media = MediaSnapshot::new(false, HashMap::new());

        // ReDoS 与非法正则安全降级为 false，不报错、不卡顿
        let long_a = format!("{}c", "a".repeat(40));
        let t_redos = make_torrent(&long_a, "", &[], 100.0, 0);
        let g_redos = FilterGroup::new("r".to_string(), "REDOS".to_string()).unwrap();
        let (res, _) =
            filter_torrents(&[g_redos], &[t_redos], &matcher, &empty_media, &opts, false).unwrap();
        assert!(res.is_empty());

        let t_bad = make_torrent("anything", "", &[], 100.0, 0);
        let g_bad = FilterGroup::new("b".to_string(), "!BADRE".to_string()).unwrap();
        let (res, _) =
            filter_torrents(&[g_bad], &[t_bad], &matcher, &empty_media, &opts, false).unwrap();
        assert_eq!(res, vec![(0, 100)]);

        // description="" 不拼 "None"，exclude: ["one", "none"] 放行
        let t_no_desc = make_torrent("Movie 1080p", "", &[], 100.0, 0);
        let g_no_one = FilterGroup::new("n".to_string(), "NOONE".to_string()).unwrap();
        let (res, _) = filter_torrents(
            &[g_no_one],
            &[t_no_desc],
            &matcher,
            &empty_media,
            &opts,
            false,
        )
        .unwrap();
        assert_eq!(res, vec![(0, 100)]);

        // GZ (match=["labels"]) 在 labels 为空时不回退全文，不误判副标题 "Netflix 官方中字"
        let t_no_label = make_torrent("Movie 1080p", "Netflix 官方中字", &[], 100.0, 0);
        let t_with_label = make_torrent("Movie 1080p", "", &["官方"], 100.0, 0);
        let g_gz = FilterGroup::new("gz".to_string(), "GZ".to_string()).unwrap();
        let (res, _) = filter_torrents(
            &[g_gz],
            &[t_no_label, t_with_label],
            &matcher,
            &empty_media,
            &opts,
            false,
        )
        .unwrap();
        assert_eq!(res, vec![(1, 100)]);

        // 纯 TMDB 规则：命中返回 true，未命中或无 mediainfo 返回 false
        let t_any = make_torrent("Movie", "", &[], 100.0, 0);
        let g_tmdb = FilterGroup::new("t".to_string(), "ONLYTMDB".to_string()).unwrap();
        let (miss_no_media, _) = filter_torrents(
            std::slice::from_ref(&g_tmdb),
            std::slice::from_ref(&t_any),
            &matcher,
            &empty_media,
            &opts,
            false,
        )
        .unwrap();
        assert!(miss_no_media.is_empty());

        let wrong_media = MediaSnapshot::new(
            true,
            HashMap::from([("title_year".to_string(), vec!["OTHER (2020)".to_string()])]),
        );
        let (miss_wrong_media, _) = filter_torrents(
            std::slice::from_ref(&g_tmdb),
            std::slice::from_ref(&t_any),
            &matcher,
            &wrong_media,
            &opts,
            false,
        )
        .unwrap();
        assert!(miss_wrong_media.is_empty());

        let ok_media = MediaSnapshot::new(
            true,
            HashMap::from([(
                "title_year".to_string(),
                vec!["TESTMOVIE (2024)".to_string()],
            )]),
        );
        let (hit_media, _) =
            filter_torrents(&[g_tmdb], &[t_any], &matcher, &ok_media, &opts, false).unwrap();
        assert_eq!(hit_media, vec![(0, 100)]);
    }

    #[test]
    fn chained_rule_groups_preserve_tiered_priorities() {
        let opts = default_opts();
        let media = MediaSnapshot::new(false, HashMap::new());
        let matcher = RuleMatcher::new(HashMap::from([
            (
                "4K".to_string(),
                RuleSpec {
                    includes: vec!["2160p".to_string()],
                    ..RuleSpec::default()
                },
            ),
            (
                "1080P".to_string(),
                RuleSpec {
                    includes: vec!["1080p".to_string()],
                    ..RuleSpec::default()
                },
            ),
            (
                "CNSUB".to_string(),
                RuleSpec {
                    includes: vec!["中字".to_string()],
                    ..RuleSpec::default()
                },
            ),
        ]));
        let t_4k = make_torrent("Movie 2160p", "中字", &[], 100.0, 0);
        let t_1080 = make_torrent("Movie 1080p", "中字", &[], 100.0, 0);

        // 多档组在前 + 单档组在后：单档组不得覆盖前组优先级
        let groups = vec![
            FilterGroup::new("res".to_string(), "4K > 1080P".to_string()).unwrap(),
            FilterGroup::new("sub".to_string(), "CNSUB".to_string()).unwrap(),
        ];
        let (res, _) =
            filter_torrents(&groups, &[t_4k, t_1080], &matcher, &media, &opts, false).unwrap();
        assert_eq!(res, vec![(0, 100), (1, 99)]);
    }

    #[test]
    fn default_content_skips_empty_fields_without_trailing_spaces() {
        let title_only = make_torrent("Movie 2026 1080p", "", &[], 100.0, 0);
        assert_eq!(title_only.default_content(), "Movie 2026 1080p");

        let with_blank_labels = make_torrent("Movie 2026", "  ", &["", " 中字 ", "  "], 100.0, 0);
        assert_eq!(with_blank_labels.default_content(), "Movie 2026 中字");

        let full = make_torrent("Movie 2026", "副标题", &["中字", "HDR"], 100.0, 0);
        assert_eq!(full.default_content(), "Movie 2026 副标题 中字 HDR");
    }
}
