use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Selector};

static HAS_QUOTED_SELECTOR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#":has\(\s*"([^"]+)"\s*\)|:has\(\s*'([^']+)'\s*\)"#).unwrap());
static HAS_SELECTOR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#":has\(\s*(?:"([^"]+)"|'([^']+)'|([^)]*))\s*\)"#).unwrap());
static TABLE_DIRECT_TR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"\b(table[^>,]*?)\s*>\s*(tr(?:[^\s>,]*)?)"#).unwrap());

pub(crate) struct QuerySpec {
    pub(super) selector_text: String,
    pub(super) selector: SelectorPlan,
    pub(super) attribute: Option<String>,
    pub(super) remove_selectors: Vec<Selector>,
    pub(super) contents: Option<i64>,
    pub(super) index: Option<i64>,
}

pub(crate) enum SelectorPlan {
    Direct(Selector),
    Has {
        base: Selector,
        inner: Selector,
        suffix: Option<SuffixPlan>,
    },
}

pub(crate) enum SuffixPlan {
    Descendant(Selector),
    DirectChild {
        child: Selector,
        next: Option<Box<SuffixPlan>>,
    },
}

impl QuerySpec {
    /// 编译字段查询配置，selector 或 remove selector 任一无法编译时返回空，由调用方整体回退。
    pub(crate) fn compile(
        selector_text: String,
        attribute: Option<String>,
        remove_selector_texts: Vec<String>,
        contents: Option<i64>,
        index: Option<i64>,
    ) -> Option<Self> {
        let selector = parse_selector_plan(&selector_text)?;
        let remove_selectors = remove_selector_texts
            .iter()
            .map(|selector| parse_css_selector(selector))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            selector_text,
            selector,
            attribute,
            remove_selectors,
            contents,
            index,
        })
    }
}

impl SelectorPlan {
    /// 编译供 case 配置使用的选择器计划。
    pub(crate) fn compile(selector_text: &str) -> Option<Self> {
        parse_selector_plan(selector_text)
    }
}
/// 解析标准 CSS selector，并保留 table > tr 的 HTML5 tbody 兼容扩展。
fn parse_css_selector(selector_text: &str) -> Option<Selector> {
    if selector_text == "*" {
        return Selector::parse("*").ok();
    }
    let normalized = normalize_pyquery_selector(selector_text);
    let expanded = expand_table_direct_tr_selector(&normalized);
    if let Ok(selector) = Selector::parse(&expanded) {
        return Some(selector);
    }
    if expanded != normalized {
        if let Ok(selector) = Selector::parse(&normalized) {
            return Some(selector);
        }
    }
    Selector::parse(selector_text).ok()
}

/// 查询站点选择器，额外支持 PyQuery 的 :has("selector") 写法。
pub(super) fn select_site_elements<'a>(
    root: ElementRef<'a>,
    selector_text: &str,
) -> Option<Vec<ElementRef<'a>>> {
    let plan = parse_selector_plan(selector_text)?;
    Some(select_site_elements_with_plan(root, &plan))
}

/// 将站点选择器预编译为可复用计划，覆盖 PyQuery 的 :has("selector") 写法及 `> child` 直接子匹配。
pub(super) fn parse_selector_plan(selector_text: &str) -> Option<SelectorPlan> {
    let Some(captures) = HAS_SELECTOR_RE.captures(selector_text) else {
        let selector = parse_css_selector(selector_text)?;
        return Some(SelectorPlan::Direct(selector));
    };
    let matched = captures.get(0)?;
    let prefix = selector_text[..matched.start()].trim();
    let suffix = selector_text[matched.end()..].trim();
    // 多个 :has(...) 或前置为空等复杂选择器安全返回 None 触发 Python 兜底
    if prefix.is_empty() || HAS_SELECTOR_RE.is_match(suffix) || has_top_level_comma(selector_text) {
        return None;
    }
    let inner = captures
        .get(1)
        .or_else(|| captures.get(2))
        .or_else(|| captures.get(3))?
        .as_str()
        .trim();
    let base_selector = parse_css_selector(prefix)?;
    let has_selector = parse_css_selector(inner)?;
    let suffix_plan = if suffix.is_empty() {
        None
    } else {
        Some(parse_suffix_plan(suffix)?)
    };
    Some(SelectorPlan::Has {
        base: base_selector,
        inner: has_selector,
        suffix: suffix_plan,
    })
}

/// 判断选择器中是否存在括号/方括号外的顶层逗号。
fn has_top_level_comma(selector_text: &str) -> bool {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;
    for ch in selector_text.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            ',' if paren_depth == 0 && bracket_depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// 将 `:has(...)` 后的后缀编译为直接子/后代组合计划，严格保留 `>` 直接子语义。
fn parse_suffix_plan(suffix: &str) -> Option<SuffixPlan> {
    let trimmed = suffix.trim();
    if trimmed.is_empty() || has_top_level_comma(trimmed) {
        return None;
    }
    // 兄弟组合器 (+ / ~) 回退 Python 处理
    if trimmed.starts_with('+') || trimmed.starts_with('~') {
        return None;
    }
    if let Some(after_gt) = trimmed.strip_prefix('>') {
        let after_gt = after_gt.trim_start();
        if after_gt.is_empty() {
            return None;
        }
        let (first_segment, rest) = split_first_selector_segment(after_gt);
        if first_segment.is_empty() {
            return None;
        }
        let child = parse_css_selector(first_segment)?;
        let rest_trimmed = rest.trim();
        let next = if rest_trimmed.is_empty() {
            None
        } else {
            Some(Box::new(parse_suffix_plan(rest_trimmed)?))
        };
        return Some(SuffixPlan::DirectChild { child, next });
    }
    Some(SuffixPlan::Descendant(parse_css_selector(trimmed)?))
}

/// 在不拆断 `(...)` 和 `[...]` 的前提下拆分第一段复合选择器与后续组合器后缀。
fn split_first_selector_segment(text: &str) -> (&str, &str) {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut quote: Option<char> = None;
    for (idx, ch) in text.char_indices() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => paren_depth += 1,
            ')' => paren_depth = paren_depth.saturating_sub(1),
            '[' => bracket_depth += 1,
            ']' => bracket_depth = bracket_depth.saturating_sub(1),
            c if paren_depth == 0
                && bracket_depth == 0
                && (c.is_whitespace() || matches!(c, '>' | '+' | '~')) =>
            {
                return (&text[..idx], &text[idx..]);
            }
            _ => {}
        }
    }
    (text, "")
}

/// 递归执行 `:has(...)` 后缀计划，严格区分直接子元素与后代元素。
fn eval_suffix_plan<'a>(base: ElementRef<'a>, plan: &SuffixPlan, out: &mut Vec<ElementRef<'a>>) {
    match plan {
        SuffixPlan::Descendant(selector) => {
            out.extend(base.select(selector));
        }
        SuffixPlan::DirectChild { child, next } => {
            let is_table = base.value().name().eq_ignore_ascii_case("table");
            for child_el in base.children().filter_map(ElementRef::wrap) {
                if child.matches(&child_el) {
                    if let Some(next_plan) = next.as_deref() {
                        eval_suffix_plan(child_el, next_plan, out);
                    } else {
                        out.push(child_el);
                    }
                } else if is_table
                    && matches!(
                        child_el.value().name().to_ascii_lowercase().as_str(),
                        "tbody" | "thead" | "tfoot"
                    )
                {
                    // 兼容 HTML5 解析自动为 table 插入 tbody 包装层
                    for grand_child in child_el.children().filter_map(ElementRef::wrap) {
                        if child.matches(&grand_child) {
                            if let Some(next_plan) = next.as_deref() {
                                eval_suffix_plan(grand_child, next_plan, out);
                            } else {
                                out.push(grand_child);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// 执行预编译 selector 计划，避免每个字段每行重复解析 CSS。
pub(super) fn select_site_elements_with_plan<'a>(
    root: ElementRef<'a>,
    plan: &SelectorPlan,
) -> Vec<ElementRef<'a>> {
    match plan {
        SelectorPlan::Direct(selector) => root.select(selector).collect(),
        SelectorPlan::Has {
            base,
            inner,
            suffix,
        } => {
            let bases = root
                .select(base)
                .filter(|element| element.select(inner).next().is_some());
            if let Some(suffix) = suffix {
                let mut values = Vec::new();
                for base in bases {
                    eval_suffix_plan(base, suffix, &mut values);
                }
                values
            } else {
                bases.collect()
            }
        }
    }
}

/// 将 PyQuery 扩展选择器转换为 scraper 可识别的 CSS selector 形式。
fn normalize_pyquery_selector(selector_text: &str) -> String {
    HAS_QUOTED_SELECTOR_RE
        .replace_all(selector_text, |captures: &regex::Captures<'_>| {
            let inner = captures
                .get(1)
                .or_else(|| captures.get(2))
                .map(|item| item.as_str())
                .unwrap_or_default();
            format!(":has({inner})")
        })
        .into_owned()
}

/// 为 table > tr 选择器追加 tbody 变体，适配 Rust HTML5 解析自动补 tbody 的行为。
fn expand_table_direct_tr_selector(selector_text: &str) -> String {
    let expanded = TABLE_DIRECT_TR_RE.replace_all(selector_text, "$1 > tbody > $2");
    if expanded == selector_text {
        return selector_text.to_string();
    }
    format!("{selector_text}, {expanded}")
}

/// 执行 selector 查询并返回第一个符合 index/contents 规则的文本。
pub(super) fn safe_query(row: ElementRef<'_>, query: Option<&QuerySpec>) -> Option<String> {
    let query = query?;
    let values = query_all_values(row, query);
    select_indexed_value(values, query)
}

/// 查询 selector 的全部文本或属性值。
pub(super) fn query_all_values(row: ElementRef<'_>, query: &QuerySpec) -> Vec<String> {
    let elements = select_site_elements_with_plan(row, &query.selector);
    let preserve_newlines = query.contents.is_some();
    let mut values = Vec::new();
    for element in elements {
        if let Some(attribute) = query.attribute.as_deref() {
            values.push(element.value().attr(attribute).unwrap_or("").to_string());
        } else {
            values.push(normalize_element_text(
                element,
                &query.remove_selectors,
                preserve_newlines,
            ));
        }
    }
    values
}

/// 对查询结果应用 contents/index 规则。
fn select_indexed_value(values: Vec<String>, query: &QuerySpec) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    if let Some(contents) = query.contents {
        if let Some(first) = values.first() {
            let lines: Vec<&str> = first.split('\n').collect();
            return pick_indexed_item(&lines, contents).map(|item| item.to_string());
        }
    }
    if let Some(index) = query.index {
        return pick_indexed_item(&values, index).cloned();
    }
    values.first().cloned()
}

/// 按 Python 列表语义读取正负索引。
pub(super) fn pick_indexed_item<T>(items: &[T], index: i64) -> Option<&T> {
    let len = items.len() as i64;
    let resolved = if index < 0 { len + index } else { index };
    if resolved < 0 {
        return None;
    }
    items.get(resolved as usize)
}

/// 规范化元素文本，对齐 PyQuery.text() 输出：在 `<br>` 及块级元素边界切分行，
/// `preserve_newlines` 为真时保留 `\n` 供 `contents` 按行索引读取。
fn normalize_element_text(
    element: ElementRef<'_>,
    remove_selectors: &[Selector],
    preserve_newlines: bool,
) -> String {
    let mut buffer = String::new();
    collect_element_text(element, element, remove_selectors, &mut buffer);
    let lines = buffer
        .split('\n')
        .map(normalize_whitespace)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if preserve_newlines {
        lines.join("\n")
    } else {
        lines.join(" ")
    }
}

/// 递归收集元素子树文本，跳过命中的 `remove_selectors` 子树，并在 `<br>` 与块级元素边界插入 `\n`。
fn collect_element_text(
    node: ElementRef<'_>,
    root: ElementRef<'_>,
    remove_selectors: &[Selector],
    out: &mut String,
) {
    for child in node.children() {
        if let Some(text) = child.value().as_text() {
            // 文本节点内部原有换行按 PyQuery.text() 语义折叠为空格，仅 HTML 换行/块标签切行
            for ch in text.chars() {
                if ch == '\n' || ch == '\r' {
                    out.push(' ');
                } else {
                    out.push(ch);
                }
            }
            continue;
        }
        let Some(child_el) = ElementRef::wrap(child) else {
            continue;
        };
        if child_el != root
            && remove_selectors
                .iter()
                .any(|selector| selector.matches(&child_el))
        {
            continue;
        }
        let tag = child_el.value().name();
        if tag.eq_ignore_ascii_case("br") || tag.eq_ignore_ascii_case("hr") {
            out.push('\n');
            continue;
        }
        let is_block = is_block_tag(tag);
        if is_block {
            out.push('\n');
        }
        collect_element_text(child_el, root, remove_selectors, out);
        if is_block {
            out.push('\n');
        }
    }
}

fn is_block_tag(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "div"
            | "p"
            | "li"
            | "tr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "blockquote"
            | "pre"
            | "ul"
            | "ol"
            | "table"
            | "dd"
            | "dt"
    )
}

/// 折叠 PyQuery.text() 中的连续空白，保留元素相邻文本节点的直接拼接效果。
fn normalize_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// 判断 row 内是否存在预编译 selector 计划匹配的元素。
pub(super) fn selector_exists_with_plan(row: ElementRef<'_>, selector: &SelectorPlan) -> bool {
    select_site_elements_with_plan(row, selector)
        .into_iter()
        .next()
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::{QuerySpec, SelectorPlan};

    /// remove 中无法编译的选择器必须使整个查询计划失效，不能静默保留应被移除的内容。
    #[test]
    fn unsupported_remove_selector_invalidates_query_plan() {
        assert!(QuerySpec::compile(
            "a".to_string(),
            None,
            vec!["span".to_string(), ":bogus-pseudo(".to_string()],
            None,
            None,
        )
        .is_none());
    }

    /// 合法的 field、remove 和 case selector 仍可编译。
    #[test]
    fn supported_selectors_compile() {
        assert!(
            QuerySpec::compile("a".to_string(), None, vec!["span".to_string()], None, None,)
                .is_some()
        );
        assert!(SelectorPlan::compile("img.free").is_some());
        assert!(SelectorPlan::compile("*").is_some());
        assert!(SelectorPlan::compile(":bogus-pseudo(").is_none());
    }
}
