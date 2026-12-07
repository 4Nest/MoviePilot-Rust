use super::parser::{cn_number_to_i64, i64_to_cn_number, is_chinese_char};
use super::patterns::{LEADING_ZERO_RE, SUBTITLE_EPISODE_RANGE_FIN_RE, SUBTITLE_VOLUME_PREFIX_RE};
use super::regex::{Regex, RegexBuilder};
use crate::filter::redos::has_regex_redos_risk;
use fancy_regex::{Captures, Expr};
use once_cell::sync::Lazy;
use std::borrow::Cow;
use std::collections::HashMap;

const CUSTOM_WORD_BACKTRACK_LIMIT: usize = 10_000;
/// 预检字面量的最短长度，过短的片段几乎总会出现，预检收益不足。
const MIN_PREFILTER_LITERAL_CHARS: usize = 2;

/// 替换类规则命中所必需的字面量集合：目标文本中一个都不出现时正则必然不命中。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LiteralPrefilter {
    /// 任一出现即可能命中的字面量；忽略大小写时已按预检口径折叠。
    needles: Vec<String>,
    /// 是否需要在折叠后的文本上比较。
    casei: bool,
}

/// 随解析选项保存整份词表的规则与正则，避免逐条 LRU 淘汰导致循环重编译。
#[derive(Default)]
pub(super) struct PreparedWords {
    rules: Vec<(String, String, Vec<String>)>,
    regexes: HashMap<String, Option<Regex>>,
    /// 按替换正则文本缓存的字面量预检；无法安全推导时不存在条目，规则始终执行正则。
    prefilters: HashMap<String, LiteralPrefilter>,
}

impl PreparedWords {
    /// 一次解析并编译词表；无效正则或高危 ReDoS 正则也保留结果，后续标题不再重复编译。
    pub(super) fn new(words: &[String]) -> Self {
        let mut prepared = Self::default();
        for word in words {
            if word.is_empty() || word.starts_with('#') {
                continue;
            }
            let Some((word_type, params)) = parse_custom_word(word) else {
                continue;
            };
            let mut patterns = Vec::new();
            match word_type.as_str() {
                "replace_and_offset" => {
                    patterns.push(params[0].clone());
                    patterns.extend(offset_patterns(&params[2], &params[3]));
                }
                "offset" => patterns.extend(offset_patterns(&params[0], &params[1])),
                _ => patterns.push(params[0].clone()),
            }
            for pattern in patterns {
                prepared.regexes.entry(pattern.clone()).or_insert_with(|| {
                    if has_regex_redos_risk(&pattern) {
                        None
                    } else {
                        RegexBuilder::new(&pattern)
                            .backtrack_limit(CUSTOM_WORD_BACKTRACK_LIMIT)
                            .build()
                            .ok()
                    }
                });
            }
            // 仅替换/屏蔽阶段可预检；集数偏移的定位正则沿用原逻辑。
            if word_type != "offset" && !prepared.prefilters.contains_key(&params[0]) {
                let compiled = matches!(prepared.regexes.get(&params[0]), Some(Some(_)));
                if let Some(filter) = compiled.then(|| literal_prefilter(&params[0])).flatten() {
                    prepared.prefilters.insert(params[0].clone(), filter);
                }
            }
            prepared.rules.push((word.clone(), word_type, params));
        }
        prepared
    }

    /// 借用词表持有的编译结果，解析期间无需全局锁或 LRU 顺序更新。
    fn regex(&self, pattern: &str) -> Option<&Regex> {
        self.regexes.get(pattern)?.as_ref()
    }

    /// 判断替换正则是否可能命中目标文本；必需字面量全部缺失时返回 false。
    fn may_match(&self, pattern: &str, text: &str, folded: &mut Option<String>) -> bool {
        let Some(filter) = self.prefilters.get(pattern) else {
            return true;
        };
        let haystack = if filter.casei {
            folded
                .get_or_insert_with(|| fold_for_prefilter(text))
                .as_str()
        } else {
            text
        };
        filter
            .needles
            .iter()
            .any(|needle| haystack.contains(needle.as_str()))
    }
}

/// 按预检口径折叠大小写：特殊字符先映射到 ASCII 再转小写，覆盖忽略大小写时能匹配到 ASCII 字母的全部情形。
fn fold_for_prefilter(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\u{017f}' => folded.push('s'),
            '\u{212a}' => folded.push('k'),
            '\u{0131}' | '\u{0130}' => folded.push('i'),
            _ => folded.extend(ch.to_lowercase()),
        }
    }
    folded
}

/// 忽略大小写时只接受 ASCII 或无大小写区分的字符，避免 Unicode 折叠差异导致误跳过。
fn prefilter_char_allowed(ch: char, casei: bool) -> bool {
    !casei || ch.is_ascii() || (!ch.is_lowercase() && !ch.is_uppercase())
}

/// 用执行引擎自身的解析树推导必需字面量，保证预检与实际匹配语义一致。
fn literal_prefilter(pattern: &str) -> Option<LiteralPrefilter> {
    let tree = Expr::parse_tree(pattern).ok()?;
    let mut casei = false;
    let needles = required_literals(&tree.expr, &mut casei)?;
    let needles = if casei {
        let mut folded: Vec<String> = Vec::with_capacity(needles.len());
        for needle in needles {
            let value = fold_for_prefilter(&needle);
            if !folded.contains(&value) {
                folded.push(value);
            }
        }
        folded
    } else {
        needles
    };
    Some(LiteralPrefilter { needles, casei })
}

/// 在一段表达式中选出最有区分度的必需字面量：连续字面量取单值，分支取各分支的并集。
fn required_literals(expr: &Expr, casei: &mut bool) -> Option<Vec<String>> {
    let mut candidates: Vec<(Vec<String>, bool)> = Vec::new();
    let mut run = String::new();
    let mut run_casei = false;
    collect_required(expr, &mut candidates, &mut run, &mut run_casei);
    flush_run(&mut candidates, &mut run, &mut run_casei);
    let (needles, needles_casei) = candidates
        .into_iter()
        .filter(|(items, _)| {
            items
                .iter()
                .all(|item| item.chars().count() >= MIN_PREFILTER_LITERAL_CHARS)
        })
        .max_by_key(|(items, _)| {
            let shortest = items.iter().map(|item| item.chars().count()).min();
            (shortest.unwrap_or(0), std::cmp::Reverse(items.len()))
        })?;
    *casei |= needles_casei;
    Some(needles)
}

/// 结束当前连续字面量片段并记为候选。
fn flush_run(candidates: &mut Vec<(Vec<String>, bool)>, run: &mut String, run_casei: &mut bool) {
    if !run.is_empty() {
        candidates.push((vec![std::mem::take(run)], *run_casei));
    }
    *run_casei = false;
}

/// 深度优先收集必需字面量候选；不认识或可为空的节点只切断连续片段，从不产生误判。
fn collect_required(
    expr: &Expr,
    candidates: &mut Vec<(Vec<String>, bool)>,
    run: &mut String,
    run_casei: &mut bool,
) {
    match expr {
        Expr::Literal { val, casei } => {
            for ch in val.chars() {
                if prefilter_char_allowed(ch, *casei) {
                    run.push(ch);
                    *run_casei |= *casei;
                } else {
                    flush_run(candidates, run, run_casei);
                }
            }
        }
        // 零宽断言不消耗字符，两侧字面量在文本中仍然相邻。
        Expr::Assertion(_) => {}
        Expr::Concat(items) => {
            for item in items {
                collect_required(item, candidates, run, run_casei);
            }
        }
        Expr::Group(inner) => collect_required(inner, candidates, run, run_casei),
        Expr::Alt(alternatives) => {
            flush_run(candidates, run, run_casei);
            let mut merged: Vec<String> = Vec::new();
            let mut merged_casei = false;
            for alternative in alternatives {
                let mut alt_casei = false;
                let Some(items) = required_literals(alternative, &mut alt_casei) else {
                    return;
                };
                merged_casei |= alt_casei;
                for item in items {
                    if !merged.contains(&item) {
                        merged.push(item);
                    }
                }
            }
            if !merged.is_empty() {
                candidates.push((merged, merged_casei));
            }
        }
        Expr::Repeat { child, lo, .. } if *lo >= 1 => {
            flush_run(candidates, run, run_casei);
            let mut child_casei = false;
            if let Some(items) = required_literals(child, &mut child_casei) {
                candidates.push((items, child_casei));
            }
        }
        _ => flush_run(candidates, run, run_casei),
    }
}

/// 收集集数偏移使用的定位正则与区间/完整匹配正则。
fn offset_patterns(front: &str, back: &str) -> Vec<String> {
    let mut patterns = vec![
        front.to_string(),
        back.to_string(),
        offset_pattern(front, back),
    ];
    if !front.is_empty() && !back.is_empty() {
        patterns.push(offset_span_pattern(front, back));
    }
    patterns
}

/// 统一编译与执行阶段的集数偏移非贪婪区间匹配表达式。
fn offset_span_pattern(front: &str, back: &str) -> String {
    format!(r"(?:{front})(?P<mid>.*?)(?:{back})")
}

/// 统一编译与执行阶段的集数偏移匹配表达式。
fn offset_pattern(front: &str, back: &str) -> String {
    format!(
        r"(?<={}.*?)[0-9一二三四五六七八九十两兩〇]+(?=.*?{})",
        front, back
    )
}

static OFFSET_NUM_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[0-9一二三四五六七八九十两兩〇]+").unwrap());
static NON_EPISODE_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"^(?:[pPiIkK](?![A-Za-z0-9])|fps(?![A-Za-z0-9])|bits?(?![A-Za-z0-9])|hz(?![A-Za-z0-9])|audios?(?![A-Za-z0-9]))",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
static NON_EPISODE_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(?:x|h\.?|av|vc-?|mpeg-?|ddp?|dd\+?|ac|aac|dts|flac|opus|lpcm|hevc|avc|truehd)$",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
static EXPLICIT_EPISODE_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?:EP?|第|-)\s*$")
        .case_insensitive(true)
        .build()
        .unwrap()
});

// 副标题跨字段集数偏移排除「期」（防止误改第二期等季号）并支持中文两/兩/〇
static SUBTITLE_EPISODE_SPAN_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![0-9一二三四五六七八九十百零两兩〇])([0-9一二三四五六七八九十百零两兩〇]+)\s*(?:[集话話幕]?\s*[-~～–—至]\s*第?\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*)?[集话話幕](?!\s*[全共](?!\s*[0-9一二三四五六七八九十百零两兩〇]))",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
static SUBTITLE_EPISODE_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<![A-Za-z0-9_])Episode\s+(\d{1,4})(?![A-Za-z0-9_])")
        .case_insensitive(true)
        .build()
        .unwrap()
});
static SUBTITLE_EPISODE_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9_])(?:EP|E)(\d{1,4})(?:\s*[-~～–—]\s*(?:EP|E)?(\d{1,4}))?(?![A-Za-z0-9_])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 应用自定义识别词，覆盖替换、屏蔽和集数偏移三类规则。
pub(super) fn prepare_words(
    title: &str,
    subtitle: Option<&str>,
    words: &PreparedWords,
) -> (String, Option<String>, Vec<String>) {
    let mut title = title.to_string();
    let mut subtitle = subtitle.map(str::to_string);
    let mut applied = Vec::new();
    let mut title_folded: Option<String> = None;
    let mut subtitle_folded: Option<String> = None;
    for (word, word_type, params) in &words.rules {
        let mut state = false;
        match word_type.as_str() {
            "replace_and_offset" => {
                // 替换阶段仅作用于标题，缺失必需字面量时直接跳过。
                if !words.may_match(&params[0], &title, &mut title_folded) {
                    continue;
                }
                let (new_title, replace_state) =
                    replace_regex(&title, &params[0], &params[1], words);
                title = new_title;
                if replace_state {
                    title_folded = None;
                    let (new_title, new_subtitle, offset_state) = episode_offset_with_subtitle(
                        &title,
                        subtitle.as_deref(),
                        &params[2],
                        &params[3],
                        &params[4],
                        words,
                    );
                    if new_title != title {
                        title_folded = None;
                    }
                    if new_subtitle != subtitle {
                        subtitle_folded = None;
                    }
                    title = new_title;
                    subtitle = new_subtitle;
                    state = offset_state;
                }
            }
            "replace" => {
                let title_state = if words.may_match(&params[0], &title, &mut title_folded) {
                    let (new_title, changed) = replace_regex(&title, &params[0], &params[1], words);
                    title = new_title;
                    if changed {
                        title_folded = None;
                    }
                    changed
                } else {
                    false
                };
                let sub_state = if let Some(sub) = subtitle.as_deref() {
                    if words.may_match(&params[0], sub, &mut subtitle_folded) {
                        let (new_sub, changed) = replace_regex(sub, &params[0], &params[1], words);
                        subtitle = Some(new_sub);
                        if changed {
                            subtitle_folded = None;
                        }
                        changed
                    } else {
                        false
                    }
                } else {
                    false
                };
                state = title_state || sub_state;
            }
            "offset" => {
                let (new_title, new_subtitle, offset_state) = episode_offset_with_subtitle(
                    &title,
                    subtitle.as_deref(),
                    &params[0],
                    &params[1],
                    &params[2],
                    words,
                );
                if new_title != title {
                    title_folded = None;
                }
                if new_subtitle != subtitle {
                    subtitle_folded = None;
                }
                title = new_title;
                subtitle = new_subtitle;
                state = offset_state;
            }
            _ => {
                let title_state = if words.may_match(&params[0], &title, &mut title_folded) {
                    let (new_title, changed) = replace_regex(&title, &params[0], "", words);
                    title = new_title;
                    if changed {
                        title_folded = None;
                    }
                    changed
                } else {
                    false
                };
                let sub_state = if let Some(sub) = subtitle.as_deref() {
                    if words.may_match(&params[0], sub, &mut subtitle_folded) {
                        let (new_sub, changed) = replace_regex(sub, &params[0], "", words);
                        subtitle = Some(new_sub);
                        if changed {
                            subtitle_folded = None;
                        }
                        changed
                    } else {
                        false
                    }
                } else {
                    false
                };
                state = title_state || sub_state;
            }
        }
        if state {
            applied.push(word.clone());
        }
    }
    (title, subtitle, applied)
}

/// 解析自定义识别词格式。
fn parse_custom_word(word: &str) -> Option<(String, Vec<String>)> {
    if word.contains(" => ")
        && word.contains(" && ")
        && word.contains(" >> ")
        && word.contains(" <> ")
    {
        static COMBINED_WORD_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"^\s*(.*?)\s*=>\s*(.*?)\s*&&\s*(.*?)\s*<>\s*(.*?)\s*>>\s*(.*?)\s*$")
                .unwrap()
        });
        return COMBINED_WORD_RE.captures(word).map(|cap| {
            (
                "replace_and_offset".to_string(),
                (1..=5)
                    .map(|index| cap.get(index).unwrap().as_str().trim().to_string())
                    .collect(),
            )
        });
    }
    if word.contains(" => ") {
        let parts = word.split(" => ").map(str::to_string).collect::<Vec<_>>();
        return Some(("replace".to_string(), parts));
    }
    if word.contains(" >> ") && word.contains(" <> ") {
        let mut parts = word.split(" <> ").map(str::to_string).collect::<Vec<_>>();
        if parts.len() < 2 {
            return None;
        }
        let offsets = parts[1]
            .split(" >> ")
            .map(str::to_string)
            .collect::<Vec<_>>();
        if offsets.len() < 2 {
            return None;
        }
        parts[1] = offsets[0].clone();
        parts.push(offsets[1].clone());
        return Some(("offset".to_string(), parts));
    }
    (!word.trim().is_empty()).then(|| ("block".to_string(), vec![word.to_string()]))
}

/// 执行自定义识别词正则替换。
fn replace_regex(
    title: &str,
    replaced: &str,
    replacement: &str,
    words: &PreparedWords,
) -> (String, bool) {
    let Some(regex) = words.regex(replaced) else {
        return (title.to_string(), false);
    };
    let Ok(result) = regex.inner.try_replacen(title, 0, |cap: &Captures<'_>| {
        expand_python_replacement(cap, replacement)
    }) else {
        return (title.to_string(), false);
    };
    let state = matches!(result, Cow::Owned(_));
    (result.into_owned(), state)
}

/// 判断匹配到的数字是否属于年份、分辨率、编码或声道等技术标记，避免集数偏移误伤。
fn is_non_episode_number_context(
    text: &str,
    start: usize,
    end: usize,
    episode_num_str: &str,
    episode_num_int: i64,
) -> bool {
    let before = &text[..start];
    let after = &text[end..];
    if NON_EPISODE_SUFFIX_RE.is_match(after) {
        return true;
    }
    if NON_EPISODE_PREFIX_RE.is_match(before) {
        return true;
    }
    if before.ends_with('.')
        && before[..before.len() - 1]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_ascii_digit())
    {
        return true;
    }
    if after.starts_with('.')
        && after[1..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit())
    {
        return true;
    }
    if episode_num_str.chars().all(|ch| ch.is_ascii_digit())
        && episode_num_str.len() == 4
        && (1900..=2099).contains(&episode_num_int)
        && !EXPLICIT_EPISODE_PREFIX_RE.is_match(before)
    {
        return true;
    }
    false
}

/// 在给定文本片段中对集数数字做单趟安全偏移，跳过技术标记并拦截非正集号结果。
fn offset_numbers_in_segment(
    source_text: &str,
    segment_start: usize,
    segment_end: usize,
    offset: &str,
    regex: &Regex,
) -> Option<(String, usize)> {
    let segment = &source_text[segment_start..segment_end];
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for cap in regex.captures_iter(segment) {
        let Some(mat) = cap.get(0) else {
            continue;
        };
        let value = mat.as_str();
        let Some(number) = cn_number_to_i64(value) else {
            continue;
        };
        let abs_start = segment_start + mat.start();
        let abs_end = segment_start + mat.end();
        if is_non_episode_number_context(source_text, abs_start, abs_end, value, number) {
            continue;
        }
        let Some(offset_value) = eval_episode_offset(offset, number) else {
            continue;
        };
        if offset_value <= 0 {
            return None;
        }
        replacements.push((
            mat.start(),
            mat.end(),
            format_episode_offset(value, offset_value),
        ));
    }
    if replacements.is_empty() {
        return Some((segment.to_string(), 0));
    }
    let count = replacements.len();
    let mut replaced = segment.to_string();
    for (start, end, text) in replacements.into_iter().rev() {
        replaced.replace_range(start..end, &text);
    }
    Some((replaced, count))
}

/// 执行自定义识别词集数偏移（非贪婪区间单趟替换，跳过年份/分辨率并拦截非正结果）。
fn episode_offset(
    title: &str,
    front: &str,
    back: &str,
    offset: &str,
    words: &PreparedWords,
) -> (String, bool) {
    if !back.is_empty()
        && words
            .regex(back)
            .map(|regex| regex.is_match(title))
            .map(|matched| !matched)
            .unwrap_or(true)
    {
        return (title.to_string(), false);
    }
    if !front.is_empty()
        && words
            .regex(front)
            .map(|regex| regex.is_match(title))
            .map(|matched| !matched)
            .unwrap_or(true)
    {
        return (title.to_string(), false);
    }

    if !front.is_empty() && !back.is_empty() {
        let span_pattern = offset_span_pattern(front, back);
        let Some(span_re) = words.regex(&span_pattern) else {
            return (title.to_string(), false);
        };
        let matched_spans = span_re
            .captures_iter(title)
            .filter_map(|cap| cap.name("mid").map(|m| (m.start(), m.end())))
            .collect::<Vec<_>>();
        if matched_spans.is_empty() {
            return (title.to_string(), false);
        }
        let mut pieces = String::with_capacity(title.len());
        let mut cursor = 0usize;
        let mut total_count = 0usize;
        for (mid_start, mid_end) in matched_spans {
            pieces.push_str(&title[cursor..mid_start]);
            let Some((replaced_mid, count)) =
                offset_numbers_in_segment(title, mid_start, mid_end, offset, &OFFSET_NUM_RE)
            else {
                return (title.to_string(), false);
            };
            pieces.push_str(&replaced_mid);
            total_count += count;
            cursor = mid_end;
        }
        pieces.push_str(&title[cursor..]);
        return if total_count > 0 {
            (pieces, true)
        } else {
            (title.to_string(), false)
        };
    }

    let pattern = offset_pattern(front, back);
    let Some(regex) = words.regex(&pattern) else {
        return (title.to_string(), false);
    };
    match offset_numbers_in_segment(title, 0, title.len(), offset, regex) {
        Some((replaced, count)) if count > 0 => (replaced, true),
        _ => (title.to_string(), false),
    }
}

/// 在标题和副标题中按现有规则尝试集数偏移，并保留两个字段的边界。
fn episode_offset_with_subtitle(
    title: &str,
    subtitle: Option<&str>,
    front: &str,
    back: &str,
    offset: &str,
    words: &PreparedWords,
) -> (String, Option<String>, bool) {
    let (new_title, title_state) = episode_offset(title, front, back, offset, words);
    if title_state {
        return (new_title, subtitle.map(str::to_string), true);
    }
    let Some(subtitle) = subtitle else {
        return (title.to_string(), None, false);
    };
    let (new_subtitle, subtitle_state) = episode_offset(subtitle, front, back, offset, words);
    if subtitle_state {
        return (title.to_string(), Some(new_subtitle), true);
    }
    let context = format!("{title} {subtitle}");
    if !locators_match(&context, front, back, words) {
        return (title.to_string(), Some(subtitle.to_string()), false);
    }
    let (new_subtitle, subtitle_state) = episode_offset_subtitle(subtitle, offset);
    if subtitle_state {
        return (title.to_string(), Some(new_subtitle), true);
    }
    (title.to_string(), Some(subtitle.to_string()), false)
}

/// 判断定位词是否在标题和副标题组成的上下文中同时出现。
fn locators_match(text: &str, front: &str, back: &str, words: &PreparedWords) -> bool {
    for locator in [front, back] {
        if !locator.is_empty()
            && !words
                .regex(locator)
                .map(|regex| regex.is_match(text))
                .unwrap_or(false)
        {
            return false;
        }
    }
    true
}

/// 收集副标题中会被 MetaInfo 识别为集数的数字范围。
fn subtitle_episode_spans(subtitle: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for captures in SUBTITLE_EPISODE_RANGE_FIN_RE.captures_iter(subtitle) {
        if captures
            .get(0)
            .is_some_and(|m| SUBTITLE_VOLUME_PREFIX_RE.is_match(&subtitle[..m.start()]))
        {
            continue;
        }
        let begin = captures
            .get(1)
            .and_then(|item| item.as_str().parse::<i64>().ok());
        let end = captures
            .get(2)
            .and_then(|item| item.as_str().parse::<i64>().ok());
        if let (Some(begin), Some(end)) = (begin, end) {
            if begin >= 1 && end >= begin && end < 10000 && !(1900..=2155).contains(&begin) {
                push_capture_span(&mut spans, &captures, 1);
                push_capture_span(&mut spans, &captures, 2);
            }
        }
    }
    for captures in SUBTITLE_EPISODE_SPAN_RE.captures_iter(subtitle) {
        let Some(full_match) = captures.get(0) else {
            continue;
        };
        let prefix = subtitle[..full_match.start()].trim_end();
        let before_ordinal = prefix
            .strip_suffix("EP")
            .or_else(|| prefix.strip_suffix("ep"))
            .or_else(|| prefix.strip_suffix('E'))
            .or_else(|| prefix.strip_suffix('e'))
            .map(str::trim_end)
            .unwrap_or(prefix);
        let before_di = before_ordinal
            .strip_suffix('第')
            .map(str::trim_end)
            .unwrap_or(before_ordinal);
        if prefix.ends_with(['全', '共'])
            || before_di.ends_with(['全', '共'])
            || before_di.ends_with("不包含")
            || before_di.ends_with("不包括")
            || before_di.ends_with("不含")
        {
            continue;
        }
        push_capture_span(&mut spans, &captures, 1);
        push_capture_span(&mut spans, &captures, 2);
    }
    for captures in SUBTITLE_EPISODE_TITLE_RE.captures_iter(subtitle) {
        push_capture_span(&mut spans, &captures, 1);
    }
    for captures in SUBTITLE_EPISODE_TOKEN_RE.captures_iter(subtitle) {
        push_capture_span(&mut spans, &captures, 1);
        push_capture_span(&mut spans, &captures, 2);
    }
    spans.sort_unstable_by_key(|(start, _)| *start);
    spans
}

/// 添加不与已有范围重叠的正则捕获范围。
fn push_capture_span(spans: &mut Vec<(usize, usize)>, captures: &Captures<'_>, index: usize) {
    let Some(value) = captures.get(index) else {
        return;
    };
    let span = (value.start(), value.end());
    if !spans
        .iter()
        .any(|(start, end)| span.0 < *end && span.1 > *start)
    {
        spans.push(span);
    }
}

/// 只偏移副标题中的集数表达式，避免修改副标题里的季数或年份。
fn episode_offset_subtitle(subtitle: &str, offset: &str) -> (String, bool) {
    let spans = subtitle_episode_spans(subtitle);
    if spans.is_empty() {
        return (subtitle.to_string(), false);
    }
    let mut replacements = Vec::with_capacity(spans.len());
    for (start, end) in &spans {
        let value = &subtitle[*start..*end];
        let Some(number) = cn_number_to_i64(value) else {
            return (subtitle.to_string(), false);
        };
        let Some(offset_value) = eval_episode_offset(offset, number) else {
            return (subtitle.to_string(), false);
        };
        if offset_value <= 0 {
            return (subtitle.to_string(), false);
        }
        replacements.push((*start, *end, format_episode_offset(value, offset_value)));
    }
    let mut result = subtitle.to_string();
    for (start, end, replacement) in replacements.into_iter().rev() {
        result.replace_range(start..end, &replacement);
    }
    (result, true)
}

/// 按 Python regex.sub 的反斜杠分组语义展开替换词（支持 \1 与 \g<1> / \g<name>）。
fn expand_python_replacement(cap: &Captures<'_>, replacement: &str) -> String {
    let mut result = String::new();
    let mut chars = replacement.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            result.push(ch);
            continue;
        }
        let Some(next) = chars.next() else {
            result.push('\\');
            break;
        };
        if next.is_ascii_digit() {
            let mut index = next.to_digit(10).unwrap_or(0) as usize;
            while let Some(peek) = chars.peek().copied().filter(char::is_ascii_digit) {
                chars.next();
                index = index * 10 + peek.to_digit(10).unwrap_or(0) as usize;
            }
            if let Some(group) = cap.get(index) {
                result.push_str(group.as_str());
            }
        } else if next == 'g' && chars.peek() == Some(&'<') {
            chars.next(); // consume '<'
            let mut token = String::new();
            let mut closed = false;
            for c in chars.by_ref() {
                if c == '>' {
                    closed = true;
                    break;
                }
                token.push(c);
            }
            if !closed {
                result.push_str("\\g<");
                result.push_str(&token);
            } else if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(index) = token.parse::<usize>() {
                    if let Some(group) = cap.get(index) {
                        result.push_str(group.as_str());
                    }
                }
            } else if let Some(group) = cap.name(&token) {
                result.push_str(group.as_str());
            }
        } else {
            result.push(next);
        }
    }
    result
}

/// 按原集数字符串格式返回偏移后的集数字符串。
fn format_episode_offset(value: &str, offset_value: i64) -> String {
    if value.chars().any(is_chinese_char) {
        return i64_to_cn_number(offset_value);
    }
    if LEADING_ZERO_RE.find(value).is_none() {
        return offset_value.to_string();
    }
    let width = value.len();
    if offset_value < 0 {
        return format!("-{:0width$}", offset_value.saturating_abs(), width = width);
    }
    format!("{:0width$}", offset_value, width = width)
}

/// 集数偏移算术表达式的词法单元。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EpisodeOffsetToken {
    Number(i64),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LeftParen,
    RightParen,
}

/// 计算 EP 偏移表达式，支持数字、EP、括号和基础算术运算符。
fn eval_episode_offset(expr: &str, episode: i64) -> Option<i64> {
    let tokens = tokenize_episode_offset(expr, episode)?;
    let mut parser = EpisodeOffsetParser {
        tokens: &tokens,
        index: 0,
    };
    let value = parser.parse_expression()?;
    (parser.index == tokens.len()).then_some(value)
}

/// 将 EP 偏移表达式拆成可安全计算的 token。
fn tokenize_episode_offset(expr: &str, episode: i64) -> Option<Vec<EpisodeOffsetToken>> {
    let chars = expr.chars().collect::<Vec<_>>();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let ch = chars[index];
        if ch.is_whitespace() {
            index += 1;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = index;
            index += 1;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
            let value = chars[start..index]
                .iter()
                .collect::<String>()
                .parse()
                .ok()?;
            tokens.push(EpisodeOffsetToken::Number(value));
            continue;
        }
        if ch == 'E' && chars.get(index + 1) == Some(&'P') {
            tokens.push(EpisodeOffsetToken::Number(episode));
            index += 2;
            continue;
        }
        let token = match ch {
            '+' => EpisodeOffsetToken::Plus,
            '-' => EpisodeOffsetToken::Minus,
            '*' => EpisodeOffsetToken::Star,
            '/' => EpisodeOffsetToken::Slash,
            '%' => EpisodeOffsetToken::Percent,
            '(' => EpisodeOffsetToken::LeftParen,
            '\\' => return None,
            ')' => EpisodeOffsetToken::RightParen,
            _ => return None,
        };
        tokens.push(token);
        index += 1;
    }
    (!tokens.is_empty()).then_some(tokens)
}

/// 按算术优先级计算集数偏移的解析状态。
struct EpisodeOffsetParser<'a> {
    tokens: &'a [EpisodeOffsetToken],
    index: usize,
}

impl EpisodeOffsetParser<'_> {
    /// 解析加减表达式。
    fn parse_expression(&mut self) -> Option<i64> {
        let mut value = self.parse_term()?;
        loop {
            match self.peek() {
                Some(EpisodeOffsetToken::Plus) => {
                    self.index += 1;
                    value = value.checked_add(self.parse_term()?)?;
                }
                Some(EpisodeOffsetToken::Minus) => {
                    self.index += 1;
                    value = value.checked_sub(self.parse_term()?)?;
                }
                _ => return Some(value),
            }
        }
    }

    /// 解析乘除和取余表达式。
    fn parse_term(&mut self) -> Option<i64> {
        let mut value = self.parse_factor()?;
        loop {
            match self.peek() {
                Some(EpisodeOffsetToken::Star) => {
                    self.index += 1;
                    value = value.checked_mul(self.parse_factor()?)?;
                }
                Some(EpisodeOffsetToken::Slash) => {
                    self.index += 1;
                    let right = self.parse_factor()?;
                    if right == 0 {
                        return None;
                    }
                    value = value.checked_div(right)?;
                }
                Some(EpisodeOffsetToken::Percent) => {
                    self.index += 1;
                    let right = self.parse_factor()?;
                    if right == 0 {
                        return None;
                    }
                    value = value.checked_rem(right)?;
                }
                _ => return Some(value),
            }
        }
    }

    /// 解析一元正负号和括号。
    fn parse_factor(&mut self) -> Option<i64> {
        match self.next()? {
            EpisodeOffsetToken::Number(value) => Some(value),
            EpisodeOffsetToken::Plus => self.parse_factor(),
            EpisodeOffsetToken::Minus => self.parse_factor()?.checked_neg(),
            EpisodeOffsetToken::LeftParen => {
                let value = self.parse_expression()?;
                (self.next() == Some(EpisodeOffsetToken::RightParen)).then_some(value)
            }
            _ => None,
        }
    }

    /// 查看下一个 token。
    fn peek(&self) -> Option<EpisodeOffsetToken> {
        self.tokens.get(self.index).copied()
    }

    /// 消耗下一个 token。
    fn next(&mut self) -> Option<EpisodeOffsetToken> {
        let token = self.peek()?;
        self.index += 1;
        Some(token)
    }
}

#[cfg(test)]
mod tests {
    use super::{literal_prefilter, prepare_words, LiteralPrefilter, PreparedWords};
    use crate::metainfo::options::ParseOptions;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// 超过旧容量乃至 1024 的词表须完整保存正则，并跨标题复用同一编译对象。
    #[test]
    fn retains_large_working_set_in_cached_options() {
        let words = (0..1200)
            .map(|i| format!("Rule{i}x => Value{i}x"))
            .collect::<Vec<_>>();
        let options = ParseOptions::cached(
            words.clone(),
            Vec::new(),
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let regex = options.custom_words.regex("Rule0x").unwrap() as *const _;
        for _ in 0..3 {
            let (title, _, applied) =
                prepare_words("Rule0x Rule1199x", None, &options.custom_words);
            assert_eq!(title, "Value0x Value1199x");
            assert_eq!(applied, vec![words[0].clone(), words[1199].clone()]);
        }
        let reused =
            ParseOptions::cached(words, Vec::new(), String::new(), Vec::new(), HashMap::new());
        assert!(Arc::ptr_eq(&options, &reused));
        assert_eq!(
            reused.custom_words.regex("Rule0x").unwrap() as *const _,
            regex
        );
        assert_eq!(reused.custom_words.regexes.len(), 1200);
    }

    /// 词表内容和顺序变化必须映射到不同缓存项，不能共享旧编译结果。
    #[test]
    fn isolates_changed_words_and_preserves_rule_order() {
        let first = ParseOptions::cached(
            vec!["Alpha => Beta".to_string(), "Beta => Gamma".to_string()],
            Vec::new(),
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let reordered = ParseOptions::cached(
            vec!["Beta => Gamma".to_string(), "Alpha => Beta".to_string()],
            Vec::new(),
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        assert!(!Arc::ptr_eq(&first, &reordered));
        assert_eq!(prepare_words("Alpha", None, &first.custom_words).0, "Gamma");
        assert_eq!(
            prepare_words("Alpha", None, &reordered.custom_words).0,
            "Beta"
        );
    }

    /// 无效正则和重复正则在词表构建期处理，不影响后续有效规则。
    #[test]
    fn caches_invalid_and_duplicate_patterns_without_aborting_valid_rules() {
        let prepared = PreparedWords::new(&[
            "[ => invalid".to_string(),
            "Dup => One".to_string(),
            "Dup => Two".to_string(),
        ]);
        assert!(prepared.regex("[").is_none());
        assert_eq!(prepared.regexes.len(), 2);
        let (title, _, applied) = prepare_words("Dup", None, &prepared);
        assert_eq!(title, "One");
        assert_eq!(applied, vec!["Dup => One".to_string()]);
    }

    /// 跨字段偏移只改写副标题中的真实集数，不触碰季号、总集数或否定集数，且标题已偏移时不重复偏移。
    #[test]
    fn offsets_subtitle_episodes_safely_across_variants() {
        let bleach_words = PreparedWords::new(&[
            "BLEACH Thousand-Year Blood War S04 => BLEACH 2004 S02 && S02 <> 1080p >> EP+40"
                .to_string(),
        ]);
        let (title, subtitle, applied) = prepare_words(
            "BLEACH Thousand-Year Blood War S04 1080p Disney+ WEB-DL",
            Some("死神 千年血战篇 -祸进谭- 第四季 第8集 全13集 不含第9集"),
            &bleach_words,
        );
        assert_eq!(title, "BLEACH 2004 S02 1080p Disney+ WEB-DL");
        assert_eq!(
            subtitle.as_deref(),
            Some("死神 千年血战篇 -祸进谭- 第四季 第48集 全13集 不含第9集")
        );
        assert_eq!(applied.len(), 1);

        // 标题本身已偏移集数时，不得再二次偏移副标题。
        let (title_both, sub_both, _) = prepare_words(
            "BLEACH Thousand-Year Blood War S04 08 1080p Disney+ WEB-DL",
            Some("死神 第四季 第8集"),
            &bleach_words,
        );
        assert_eq!(title_both, "BLEACH 2004 S02 48 1080p Disney+ WEB-DL");
        assert_eq!(sub_both.as_deref(), Some("死神 第四季 第8集"));

        // 区间集数与完结范围集数两端同时偏移。
        let range_words = PreparedWords::new(&["S02 <> 1080p >> EP+12".to_string()]);
        let (_, range_sub, range_applied) = prepare_words(
            "Show S02 1080p WEB-DL",
            Some("某剧 第01-02集"),
            &range_words,
        );
        assert_eq!(range_sub.as_deref(), Some("某剧 第13-14集"));
        assert_eq!(range_applied.len(), 1);

        let (_, fin_sub, fin_applied) = prepare_words(
            "Show S02 1080p WEB-DL",
            Some("某剧 [01-12Fin]"),
            &range_words,
        );
        assert_eq!(fin_sub.as_deref(), Some("某剧 [13-24Fin]"));
        assert_eq!(fin_applied.len(), 1);

        let (_, total_only_sub, total_only_applied) =
            prepare_words("Show S02 1080p WEB-DL", Some("某剧 24集全"), &range_words);
        assert_eq!(total_only_sub.as_deref(), Some("某剧 24集全"));
        assert!(total_only_applied.is_empty());
    }

    /// 验证 P1-14 & P1-9 第 5 条底层：副标题屏蔽词、负偏移防破坏年份/分辨率、\g<N> 替换、区间双端与排除「期」及 ReDoS 拦截。
    #[test]
    fn custom_words_handles_subtitle_block_negative_offset_group_ref_and_redos() {
        // 1. 屏蔽词同时作用于副标题（如 ["全10集"]）
        let block_words = PreparedWords::new(&["全10集".to_string()]);
        let (title, sub, applied) = prepare_words(
            "Show S01 2024 1080p WEB-DL",
            Some("某剧 第一季 全10集"),
            &block_words,
        );
        assert_eq!(title, "Show S01 2024 1080p WEB-DL");
        assert_eq!(sub.as_deref(), Some("某剧 第一季 "));
        assert_eq!(applied, vec!["全10集".to_string()]);

        // 2. 负偏移 EP-10 不破坏年份 2024 / 分辨率 1080p，且非正集号（E01 -> -9）自动中止不产出 E-09
        let neg_words = PreparedWords::new(&["S01 <> 1080p >> EP-10".to_string()]);
        let (neg_title, _, neg_applied) =
            prepare_words("Show S01E01 2024 1080p WEB-DL", None, &neg_words);
        assert_eq!(neg_title, "Show S01E01 2024 1080p WEB-DL");
        assert!(neg_applied.is_empty());

        let (pos_title, _, pos_applied) =
            prepare_words("Show S01E15 2024 1080p WEB-DL", None, &neg_words);
        assert_eq!(pos_title, "Show S01E5 2024 1080p WEB-DL");
        assert_eq!(pos_applied.len(), 1);

        // 3. \g<1> / \g<2> 与命名分组替换支持
        let g_words = PreparedWords::new(&[r"(TestShow) (\d+) => \g<1> S01E\g<2>".to_string()]);
        let (g_title, _, g_applied) = prepare_words("TestShow 01 1080p", None, &g_words);
        assert_eq!(g_title, "TestShow S01E01 1080p");
        assert_eq!(g_applied.len(), 1);

        // 4. 副标题跨字段偏移支持 E01-02、第01-02集，且不误改「第二期」与「不含第9集」
        let sub_offset_words = PreparedWords::new(&["S02 <> 1080p >> EP+12".to_string()]);
        let (_, sub_e_range, _) = prepare_words(
            "Show S02 1080p WEB-DL",
            Some("某剧 E01-02"),
            &sub_offset_words,
        );
        assert_eq!(sub_e_range.as_deref(), Some("某剧 E13-14"));

        let (_, sub_period, _) = prepare_words(
            "Show S02 1080p WEB-DL",
            Some("某番 第二期 第01话 不含第9集"),
            &sub_offset_words,
        );
        assert_eq!(sub_period.as_deref(), Some("某番 第二期 第13话 不含第9集"));

        // 5. ReDoS 高危正则在编译期被拦截跳过，不发生指数回溯
        let redos_words = PreparedWords::new(&["(a|aa)+$ => X".to_string()]);
        assert!(redos_words.regex("(a|aa)+$").is_none());
        let input = format!("{}!", "a".repeat(28));
        let (safe_title, _, redos_applied) = prepare_words(&input, None, &redos_words);
        assert_eq!(safe_title, input);
        assert!(redos_applied.is_empty());
    }

    /// 复用 filter::redos 后合法正则不被误杀，含可选嵌套量词的 ReDoS 正则被精准拦截。
    #[test]
    fn redos_guard_allows_safe_custom_words_and_blocks_optional_nested_repeat() {
        let words = PreparedWords::new(&[
            "(?:CHS|CHT)+ => SUB".to_string(),
            "(?:foo|bar){2} => BAZ".to_string(),
            r"(\d+){2} => NUM".to_string(),
            "(a?)+$ => X".to_string(),
        ]);
        assert!(words.regex("(?:CHS|CHT)+").is_some());
        assert!(words.regex("(?:foo|bar){2}").is_some());
        assert!(words.regex(r"(\d+){2}").is_some());
        assert!(words.regex("(a?)+$").is_none());

        let (chs_title, _, chs_applied) = prepare_words("Show CHS CHT", None, &words);
        assert_eq!(chs_title, "Show SUB SUB");
        assert_eq!(chs_applied, vec!["(?:CHS|CHT)+ => SUB".to_string()]);

        let (foo_title, _, foo_applied) = prepare_words("Show foobar", None, &words);
        assert_eq!(foo_title, "Show BAZ");
        assert_eq!(foo_applied, vec!["(?:foo|bar){2} => BAZ".to_string()]);

        let (num_title, _, num_applied) = prepare_words("Show 1234", None, &words);
        assert_eq!(num_title, "Show NUM");
        assert_eq!(num_applied, vec![r"(\d+){2} => NUM".to_string()]);

        let bad_input = format!("{}!", "a".repeat(28));
        let (bad_title, _, bad_applied) = prepare_words(&bad_input, None, &words);
        assert_eq!(bad_title, bad_input);
        assert!(bad_applied.is_empty());
    }

    fn needles(pattern: &str) -> Option<(Vec<String>, bool)> {
        literal_prefilter(pattern).map(|LiteralPrefilter { needles, casei }| (needles, casei))
    }

    /// 连续字面量取最长必需片段，整体分支取各分支并集，可为空的结构放弃预检。
    #[test]
    fn derives_required_literals_from_engine_parse_tree() {
        assert_eq!(
            needles(r"宇宙世紀余話\s*#?0?(\d{1,2})"),
            Some((vec!["宇宙世紀余話".into()], false))
        );
        assert_eq!(
            needles(r"(?i)(Gundam)[.\s_]+00(?=[.\s_]+S\d{1,2}E\d{1,3})"),
            Some((vec!["gundam".into()], true))
        );
        assert_eq!(
            needles(r"(?i)(?:药屋少女的呢喃|The[ ._-]*Apothecary[ ._-]*Diaries)"),
            Some((vec!["药屋少女的呢喃".into(), "apothecary".into()], true))
        );
        assert_eq!(needles("a(b|)c"), None);
        assert_eq!(needles(r"\d+"), None);
        assert_eq!(needles("(?i)ß"), None);
        assert_eq!(needles("x(?:ab)*yz"), Some((vec!["yz".into()], false)));
    }

    /// 带预检的执行结果与逐条执行完全一致，包括 Unicode 特殊大小写折叠、前序改写与副标题独立预检。
    #[test]
    fn prefilter_never_changes_results_including_subtitle() {
        let words: Vec<String> = vec![
            r"(?i)(Gundam)[.\s_]+00(?=[.\s_]+S\d{1,2}E\d{1,3}) => \1 OO".into(),
            "(?i)kis => KIS".into(),
            "(?i)straight => STRAIGHT".into(),
            "(?i)foo => BarBaz".into(),
            "(?i)barbaz => 命中".into(),
            r"(?i)(CHS|GB|SC)(&|_)(CHT|BIG5|TC) => 简繁".into(),
            "1080p".into(),
            "仅副标题词 => 副标题替换".into(),
            "旧名 => 新名 && 第 <> 集 >> EP+1".into(),
        ];
        let filtered = PreparedWords::new(&words);
        let mut plain = PreparedWords::new(&words);
        plain.prefilters.clear();
        assert!(!filtered.prefilters.is_empty());
        let mut titles = vec![
            "Gundam 00 S01E05 1080p".to_string(),
            "GUNDAM.00.S02E01".into(),
            "ſtraight xfoox CHS&CHT".into(),
            "旧名 第02集".into(),
            "nothing here".into(),
        ];
        for a in ['k', 'K', '\u{212a}'] {
            for b in ['i', 'I', '\u{0131}', '\u{0130}'] {
                for c in ['s', 'S', '\u{017f}'] {
                    titles.push(format!("{a}{b}{c}"));
                }
            }
        }
        for title in &titles {
            assert_eq!(
                prepare_words(title, Some("第02集 仅副标题词"), &filtered),
                prepare_words(title, Some("第02集 仅副标题词"), &plain),
                "{title}"
            );
        }
        assert_eq!(prepare_words("xfoox", None, &filtered).0, "x命中x");
        // 仅在副标题中出现的替换词不能被标题侧预检跳过。
        let (title_only, sub_replaced, sub_applied) =
            prepare_words("Unrelated Title", Some("包含 仅副标题词"), &filtered);
        assert_eq!(title_only, "Unrelated Title");
        assert_eq!(sub_replaced.as_deref(), Some("包含 副标题替换"));
        assert_eq!(sub_applied, vec!["仅副标题词 => 副标题替换".to_string()]);
    }
}
