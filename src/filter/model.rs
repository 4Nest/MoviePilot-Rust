use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct FilterGroup {
    pub(super) name: String,
    pub(super) rule_string: String,
    pub(super) levels: Vec<String>,
}

pub(crate) struct RuleMatcher {
    rules: HashMap<String, RuleSpec>,
    match_fields: HashSet<String>,
    tmdb_fields: HashSet<String>,
}

#[derive(Clone, Default)]
pub(crate) struct RuleBranch {
    pub(crate) include_all: Vec<String>,
    pub(crate) excludes: Vec<String>,
}

#[derive(Clone, Default)]
pub(crate) struct RuleSpec {
    pub(crate) tmdb: HashMap<String, String>,
    pub(crate) includes: Vec<String>,
    pub(crate) excludes: Vec<String>,
    pub(crate) any_of: Vec<RuleBranch>,
    pub(crate) size_range: Option<String>,
    pub(crate) seeders: Option<i64>,
    pub(crate) download_factor: Option<f64>,
    pub(crate) publish_time: Option<String>,
    pub(crate) match_fields: Vec<String>,
}

pub(crate) struct TorrentSnapshot {
    pub(super) site_name: String,
    pub(super) title: String,
    pub(super) description: String,
    labels: Vec<String>,
    fields: HashMap<String, Vec<String>>,
    pub(super) size: f64,
    pub(super) seeders: i64,
    pub(super) downloadvolumefactor: Option<f64>,
    pub(super) pub_minutes: f64,
    pub(super) pri_order: i64,
}

pub(crate) struct MediaSnapshot {
    pub(super) available: bool,
    values: HashMap<String, Vec<String>>,
    pub(super) is_tv: bool,
    pub(super) is_movie: bool,
    pub(super) default_season: Option<i64>,
    pub(super) season_episode_counts: HashMap<i64, i64>,
}

impl FilterGroup {
    /// 从组名和优先级规则字符串构建过滤组，空白规则字符串返回空；非空时保留空层级以对齐 Python 校验语义。
    pub(crate) fn new(name: String, rule_string: String) -> Option<Self> {
        let trimmed = rule_string.trim();
        if trimmed.is_empty() {
            return None;
        }
        let levels = trimmed
            .split('>')
            .map(|value| value.trim().to_string())
            .collect::<Vec<_>>();
        Some(Self {
            name,
            rule_string,
            levels,
        })
    }
}

impl RuleMatcher {
    /// 从已经完成边界转换的规则集合构建匹配器。
    pub(crate) fn new(rules: HashMap<String, RuleSpec>) -> Self {
        let mut match_fields = HashSet::new();
        let mut tmdb_fields = HashSet::new();
        for rule in rules.values() {
            for field in &rule.match_fields {
                match_fields.insert(field.clone());
            }
            for field in rule.tmdb.keys() {
                tmdb_fields.insert(field.clone());
            }
        }
        Self {
            rules,
            match_fields,
            tmdb_fields,
        }
    }

    /// 返回 Python 边界需要提前提取的动态种子字段集合。
    pub(crate) fn match_fields(&self) -> &HashSet<String> {
        &self.match_fields
    }

    /// 返回 Python 边界需要提取的 TMDB 媒体属性集合（含 `@property`）。
    pub(crate) fn tmdb_fields(&self) -> &HashSet<String> {
        &self.tmdb_fields
    }

    /// 根据规则名读取已经类型化的规则。
    pub(super) fn get(&self, name: &str) -> Option<&RuleSpec> {
        self.rules.get(name)
    }
}

impl TorrentSnapshot {
    /// 从绑定层已经抽取的值构建纯 Rust 种子快照。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        site_name: String,
        title: String,
        description: String,
        labels: Vec<String>,
        fields: HashMap<String, Vec<String>>,
        size: f64,
        seeders: i64,
        downloadvolumefactor: Option<f64>,
        pub_minutes: f64,
        pri_order: i64,
    ) -> Self {
        Self {
            site_name,
            title,
            description,
            labels,
            fields,
            size,
            seeders,
            downloadvolumefactor,
            pub_minutes,
            pri_order,
        }
    }

    /// 拼接默认匹配内容：标题、副标题和标签（空字段不拼入字面量 "None" 或多余空格）。
    pub(super) fn default_content(&self) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(2 + self.labels.len());
        if !self.title.trim().is_empty() {
            parts.push(self.title.as_str());
        }
        if !self.description.trim().is_empty() {
            parts.push(self.description.as_str());
        }
        for label in &self.labels {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
        parts.join(" ")
    }

    /// 读取任意 TorrentInfo 字段的匹配文本列表。
    pub(super) fn field_values(&self, field: &str) -> Option<&Vec<String>> {
        self.fields.get(field)
    }
}

impl MediaSnapshot {
    /// 从绑定层抽取的媒体字段创建纯 Rust 快照。
    pub(crate) fn new(available: bool, values: HashMap<String, Vec<String>>) -> Self {
        Self {
            available,
            values,
            is_tv: false,
            is_movie: false,
            default_season: None,
            season_episode_counts: HashMap::new(),
        }
    }

    /// 附加媒体类型与 TMDB 各季集数映射，供无显式集数整季/多季合集折算单集体积。
    pub(crate) fn with_episode_metadata(
        mut self,
        is_tv: bool,
        is_movie: bool,
        default_season: Option<i64>,
        season_episode_counts: HashMap<i64, i64>,
    ) -> Self {
        self.is_tv = is_tv;
        self.is_movie = is_movie;
        self.default_season = default_season;
        self.season_episode_counts = season_episode_counts;
        self
    }

    /// 判断 TMDB 字段是否包含任一目标值。
    pub(super) fn matches(&self, attr: &str, value: &str) -> bool {
        let Some(info_values) = self.values.get(attr) else {
            return false;
        };
        value
            .split(',')
            .filter(|item| !item.is_empty())
            .map(|item| item.to_uppercase())
            .any(|value| info_values.iter().any(|info_value| info_value == &value))
    }

    /// 在无显式集数时基于 TMDB 季集表兜底推算整季或多季合集总集数。
    pub(super) fn fallback_episode_count(
        &self,
        begin_season: Option<i64>,
        end_season: Option<i64>,
        has_complete_hint: bool,
    ) -> Option<i64> {
        if self.season_episode_counts.is_empty() {
            return None;
        }
        if let Some(begin) = begin_season {
            if let Some(end) = end_season {
                if end >= begin {
                    let multi_total: i64 = (begin..=end)
                        .filter_map(|season| self.season_episode_counts.get(&season).copied())
                        .filter(|count| *count > 0)
                        .sum();
                    if multi_total > 0 {
                        return Some(multi_total);
                    }
                }
            }
            if let Some(&single) = self.season_episode_counts.get(&begin) {
                if single > 0 {
                    return Some(single);
                }
            }
        }
        if let Some(default_season) = self.default_season {
            if let Some(&count) = self.season_episode_counts.get(&default_season) {
                if count > 0 {
                    return Some(count);
                }
            }
        }
        let regular: Vec<i64> = self
            .season_episode_counts
            .iter()
            .filter(|(&season, &count)| season > 0 && count > 0)
            .map(|(_, &count)| count)
            .collect();
        if regular.len() == 1 {
            return Some(regular[0]);
        }
        if has_complete_hint && !regular.is_empty() {
            let sum: i64 = regular.into_iter().sum();
            if sum > 0 {
                return Some(sum);
            }
        }
        None
    }
}
