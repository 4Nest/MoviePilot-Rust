use super::selector::{QuerySpec, SelectorPlan};
use std::collections::{BTreeMap, HashSet};

const RE_SEARCH_BACKTRACK_LIMIT: usize = 10_000;

/// Indexer `re_search` 预编译正则，优先使用线性时间 `regex::Regex`，含 lookaround 时回退带回溯上限的 `fancy_regex`。
pub(crate) enum CompiledRegex {
    Standard(regex::Regex),
    Fancy(Box<fancy_regex::Regex>),
}

impl CompiledRegex {
    /// 在构造期编译正则表达式，非法正则返回 None。
    pub(crate) fn compile(pattern: &str) -> Option<Self> {
        if let Ok(regex) = regex::Regex::new(pattern) {
            return Some(Self::Standard(regex));
        }
        fancy_regex::RegexBuilder::new(pattern)
            .backtrack_limit(RE_SEARCH_BACKTRACK_LIMIT)
            .build()
            .ok()
            .map(|regex| Self::Fancy(Box::new(regex)))
    }
}

pub(crate) struct FieldSpec {
    pub(super) name: String,
    pub(super) text_template: Option<String>,
    pub(super) default_value: Option<String>,
    pub(super) filters: Vec<TextFilter>,
    pub(super) query: Option<QuerySpec>,
    pub(super) case_selectors: Vec<(SelectorPlan, f64)>,
}

#[derive(Clone)]
pub(crate) enum OutputValue {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Strings(Vec<String>),
}

pub(crate) type ParsedRow = BTreeMap<String, OutputValue>;

pub(crate) enum TextFilter {
    ReSearch {
        regex: CompiledRegex,
        group_index: i64,
    },
    Split {
        delimiter: String,
        index: i64,
    },
    Replace {
        from: String,
        to: String,
    },
    DateParse {
        format: String,
    },
    DateEnglishElapsed,
    Strip,
    Lstrip {
        chars: String,
    },
    AppendLeft {
        value: String,
    },
    QueryString {
        key: String,
    },
}

impl TextFilter {
    /// 预编译 `re_search` 过滤器正则，无效正则返回 None。
    pub(crate) fn re_search(pattern: &str, group_index: i64) -> Option<Self> {
        Some(Self::ReSearch {
            regex: CompiledRegex::compile(pattern)?,
            group_index,
        })
    }
}

pub(crate) struct CategoryMap {
    pub(super) tv: HashSet<String>,
    pub(super) movie: HashSet<String>,
    pub(super) music: HashSet<String>,
}

impl FieldSpec {
    /// 创建已经完成 Python 边界转换的字段配置。
    pub(crate) fn new(
        name: String,
        text_template: Option<String>,
        default_value: Option<String>,
        filters: Vec<TextFilter>,
        query: Option<QuerySpec>,
        case_selectors: Vec<(SelectorPlan, f64)>,
    ) -> Self {
        Self {
            name,
            text_template,
            default_value,
            filters,
            query,
            case_selectors,
        }
    }
}

impl CategoryMap {
    /// 从电影、电视剧和音乐分类 ID 创建分类映射。
    pub(crate) fn new(tv: Vec<String>, movie: Vec<String>, music: Vec<String>) -> Self {
        Self {
            tv: tv.into_iter().collect(),
            movie: movie.into_iter().collect(),
            music: music.into_iter().collect(),
        }
    }
}
