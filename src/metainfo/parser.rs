use super::custom_words::prepare_words;
use super::model::{ExplicitMetaInfo, MediaSource, MetaResult, TokenCursor, VideoState};
use super::options::ParseOptions;
use super::patterns::*;
use super::regex::Regex;
use super::variant::match_content_variant;
use anitomy_pure::elements::Category;
use anitomy_pure::Parser;
use fancy_regex::Captures;
use golia_pinyin::is_valid_syllable;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const MEDIA_TYPE_MOVIE: &str = "电影";
const MEDIA_TYPE_TV: &str = "电视剧";
const MEDIA_TYPE_COLLECTION: &str = "合集";
const MEDIA_TYPE_UNKNOWN: &str = "未知";
const TITLE_NUM_PLACEHOLDER: &str = "Mpnumtitletoken";
const RESOLUTION_EPISODE_NUMS: &[i64] = &[480, 576, 720, 1080, 1440, 2160, 4320];

#[derive(Clone, Copy, Default)]
struct SubtitleSeasonGuard {
    offset_applied: bool,
    origin_season: Option<i64>,
}

/// 构建标题入口的完整元信息。
pub(crate) fn build_meta_info(
    title: &str,
    subtitle: Option<&str>,
    options: &ParseOptions,
    with_original_name: bool,
) -> MetaResult {
    let org_title = title.to_string();
    let (prepared_title, prepared_subtitle, apply_words) =
        prepare_words(title, subtitle, &options.custom_words);
    let subtitle_guard = if apply_words.is_empty() {
        SubtitleSeasonGuard::default()
    } else {
        SubtitleSeasonGuard {
            offset_applied: prepared_subtitle.as_deref() != subtitle,
            origin_season: (prepared_title != title)
                .then(|| extract_quick_title_season(title))
                .flatten(),
        }
    };
    let explicit = find_explicit_metainfo(&prepared_title);
    let mut parsed_title = explicit.title.trim().to_string();
    let mut isfile = false;
    if let Some((stem, suffix)) = split_suffix(&parsed_title) {
        if options.media_exts.contains(&suffix.to_lowercase()) {
            parsed_title = if matches!(
                suffix.to_lowercase().as_str(),
                ".ass" | ".srt" | ".ssa" | ".sup" | ".vtt" | ".sub"
            ) {
                SUBTITLE_LANGUAGE_SUFFIX_RE
                    .replace_all(&stem, "")
                    .to_string()
            } else {
                stem
            };
            isfile = true;
        }
    }

    let normalized_title =
        VERSIONED_ANIME_EPISODE_RE.replace_all(&parsed_title, |cap: &fancy_regex::Captures<'_>| {
            let episode = &cap["episode"];
            let close = &cap["close"];
            if cap.get(0).is_some_and(|m| m.start() == 0)
                && episode.chars().all(|ch| ch.is_ascii_digit())
                && close.is_empty()
            {
                format!("E{episode}")
            } else {
                format!("{episode}{close}")
            }
        });
    let parsing_title = super::anime_titles::strip_leading_labels(&normalized_title);
    let mut meta = if is_anime(&parsing_title) {
        parse_anime(
            &parsing_title,
            prepared_subtitle.as_deref(),
            isfile,
            options,
            subtitle_guard,
        )
    } else {
        parse_video(
            &parsing_title,
            prepared_subtitle.as_deref(),
            isfile,
            options,
            subtitle_guard,
        )
    };
    let team_before_restore = meta.resource_team.is_some();
    meta.anime_names_resolved = super::anime_titles::restore_names(&mut meta, &normalized_title);
    if !team_before_restore
        && meta
            .resource_team
            .as_deref()
            .is_some_and(is_invalid_anime_release_group)
    {
        meta.resource_team = None;
    }
    super::anime_titles::restore_explicit_episode(&mut meta, &normalized_title);
    if normalized_title != parsed_title
        && (parsed_title.trim_start().starts_with(['[', '【'])
            || !EXPLICIT_VIDEO_SE_RE.is_match(&parsed_title))
    {
        meta.kind = "anime".to_string();
    }
    if normalized_title != parsed_title || parsing_title != normalized_title {
        meta.org_string = Some(parsed_title);
    }

    meta.title = org_title.clone();
    meta.apply_words = apply_words;
    apply_explicit_metainfo(&mut meta, &explicit);
    if with_original_name {
        if !meta.apply_words.is_empty() {
            let original_meta = build_meta_info(
                title,
                subtitle,
                &ParseOptions {
                    custom_words: Default::default(),
                    media_exts: options.media_exts.clone(),
                    release_group_regex: options.release_group_regex.clone(),
                    customization_regex: options.customization_regex.clone(),
                    content_variant_rules: options.content_variant_rules.clone(),
                    streaming_platforms: options.streaming_platforms.clone(),
                },
                false,
            );
            meta.original_name = Some(
                meta_name(&original_meta).unwrap_or_else(|| meta_name(&meta).unwrap_or_default()),
            );
        } else {
            meta.original_name = meta_name(&meta);
        }
    }
    meta
}

/// 构建路径入口的完整元信息，并执行文件、父目录、祖父目录的合并。
pub(crate) fn build_meta_path(path: &str, options: &ParseOptions) -> MetaResult {
    let path = PathBuf::from(path);
    let file_name = path
        .file_name()
        .and_then(|item| item.to_str())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|item| item.to_str())
        .unwrap_or(file_name);
    let parent_name = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|item| item.to_str())
        .unwrap_or_default();
    let root_name = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|item| item.to_str())
        .unwrap_or_default();

    let mut file_meta = build_meta_info(file_name, None, options, true);
    let is_special_or_decimal_file = is_decimal_or_special_file_stem(stem);
    if should_use_parent_title_for_file_stem(stem, parent_name, &file_meta) {
        clear_parsed_title_for_parent_merge(&mut file_meta);
    }
    let dir_meta = if SPECIAL_SEASON_DIR_RE.is_match(parent_name.trim()) {
        MetaResult {
            kind: "video".to_string(),
            title: parent_name.to_string(),
            org_string: Some(parent_name.trim().to_string()),
            media_type: MEDIA_TYPE_TV.to_string(),
            begin_season: Some(0),
            total_season: 1,
            ..MetaResult::default()
        }
    } else {
        build_meta_info(parent_name, None, options, true)
    };
    if file_meta.media_type == MEDIA_TYPE_TV
        || dir_meta.media_type != MEDIA_TYPE_TV
        || is_special_or_decimal_file
    {
        merge_meta(&mut file_meta, &dir_meta);
    }
    let root_meta = build_meta_info(root_name, None, options, true);
    if file_meta.media_type == MEDIA_TYPE_TV
        || root_meta.media_type != MEDIA_TYPE_TV
        || is_special_or_decimal_file
    {
        merge_meta(&mut file_meta, &root_meta);
    }
    file_meta
}

/// 根据集数命名选择动漫解析器，分辨率方括号本身不构成集数证据；
/// 无动漫括号发布组前缀的标准 SxxExx 剧集优先走普通视频解析，避免被 `[2160p] [100]` 或单集名中的 " - 数字 " 劫持。
fn is_anime(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if EXPLICIT_VIDEO_SE_RE.is_match(name) && !name.trim_start().starts_with(['[', '【']) {
        return false;
    }
    if ANIME_BRACKET_RE.is_match(name) || ANIME_STANDALONE_EPISODE_BRACKET_RE.is_match(name) {
        return true;
    }
    if ANIME_DASH_EPISODE_RE.is_match(name) {
        return true;
    }
    if VIDEO_SEASON_EPISODE_RE.is_match(name) {
        return false;
    }
    ANIME_SQUARE_BRACKET_RE.is_match(name)
}

/// 提取显式媒体数据源ID、type、s/e等媒体标签。
pub(crate) fn find_explicit_metainfo(title: &str) -> ExplicitMetaInfo {
    let mut parsed_title = title.to_string();
    let mut info = ExplicitMetaInfo {
        title: parsed_title.clone(),
        tmdbid: None,
        doubanid: None,
        bangumiid: None,
        anilistid: None,
        media_source: None,
        media_id: None,
        media_type: None,
        episode_group: None,
        begin_season: None,
        end_season: None,
        total_season: None,
        begin_episode: None,
        end_episode: None,
        total_episode: None,
    };

    let captures = BRACED_METAINFO_RE
        .captures_iter(title)
        .filter_map(|cap| cap.get(1).map(|item| item.as_str().to_string()))
        .collect::<Vec<_>>();
    for result in captures {
        let tmdbid = BRACED_TMDBID_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let doubanid = BRACED_DOUBANID_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let bangumiid = BRACED_BANGUMIID_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let anilistid = BRACED_ANILISTID_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let mtype = BRACED_TYPE_RE.captures(&result).and_then(|cap| cap.get(1));
        let episode_group = BRACED_EPISODE_GROUP_RE
            .captures(&result)
            .and_then(|cap| cap.get(1).map(|item| item.as_str().to_string()));
        let begin_season = BRACED_BEGIN_SEASON_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let end_season = BRACED_END_SEASON_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let begin_episode = BRACED_BEGIN_EPISODE_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        let end_episode = BRACED_END_EPISODE_RE
            .captures(&result)
            .and_then(|cap| cap.get(1));
        if let Some(value) = tmdbid {
            if let Some(media_id) = normalize_legacy_media_id(value.as_str()) {
                info.tmdbid = Some(media_id);
            }
        }
        if let Some(value) = doubanid {
            if let Some(media_id) = normalize_legacy_media_id(value.as_str()) {
                info.doubanid = Some(media_id);
            }
        }
        if let Some(value) = bangumiid {
            if let Some(media_id) = normalize_legacy_media_id(value.as_str()) {
                info.bangumiid = Some(media_id);
            }
        }
        if let Some(value) = anilistid {
            if let Some(media_id) = normalize_legacy_media_id(value.as_str()) {
                info.anilistid = Some(media_id);
            }
        }
        if let Some(value) = mtype {
            match value.as_str() {
                "movie" | "movies" => info.media_type = Some(MEDIA_TYPE_MOVIE.to_string()),
                "tv" => info.media_type = Some(MEDIA_TYPE_TV.to_string()),
                _ => {}
            }
        }
        if let Some(value) = episode_group.as_ref() {
            info.episode_group = Some(value.clone());
        }
        if let Some(value) = begin_season {
            info.begin_season = value.as_str().parse::<i64>().ok();
        }
        if let Some(value) = end_season {
            info.end_season = value.as_str().parse::<i64>().ok();
        }
        if let Some(value) = begin_episode {
            info.begin_episode = value.as_str().parse::<i64>().ok();
        }
        if let Some(value) = end_episode {
            info.end_episode = value.as_str().parse::<i64>().ok();
        }
        if tmdbid.is_some()
            || doubanid.is_some()
            || bangumiid.is_some()
            || anilistid.is_some()
            || mtype.is_some()
            || episode_group.is_some()
            || begin_season.is_some()
            || end_season.is_some()
            || begin_episode.is_some()
            || end_episode.is_some()
        {
            parsed_title = parsed_title.replace(&format!("{{[{result}]}}"), "");
        }
    }

    info.doubanid = remove_explicit_media_id(
        &mut parsed_title,
        info.doubanid,
        DOUBAN_ID_RE_LIST.as_slice(),
    );
    info.bangumiid = remove_explicit_media_id(
        &mut parsed_title,
        info.bangumiid,
        BANGUMI_ID_RE_LIST.as_slice(),
    );
    info.anilistid = remove_explicit_media_id(
        &mut parsed_title,
        info.anilistid,
        ANILIST_ID_RE_LIST.as_slice(),
    );

    if EMBY_TMDB_RE_LIST[0].is_match(&parsed_title) {
        if let Some(media_id) = EMBY_TMDB_RE_LIST[0]
            .captures_iter(&parsed_title)
            .filter_map(|capture| capture.get(1))
            .filter_map(|item| normalize_legacy_media_id(item.as_str()))
            .last()
        {
            info.tmdbid = Some(media_id);
        }
        parsed_title = EMBY_TMDB_RE_LIST[0]
            .replace_all(&parsed_title, "")
            .trim()
            .to_string();
    }
    info.tmdbid = remove_explicit_media_id(&mut parsed_title, info.tmdbid, &EMBY_TMDB_RE_LIST[1..]);
    if parsed_title != title {
        parsed_title = SPACE_RE.replace_all(parsed_title.trim(), " ").to_string();
    }

    if info.media_source.is_none() {
        if let Some(value) = info.tmdbid.as_ref() {
            info.media_source = Some(MediaSource::TheMovieDb);
            info.media_id = Some(value.clone());
        } else if let Some(value) = info.doubanid.as_ref() {
            info.media_source = Some(MediaSource::Douban);
            info.media_id = Some(value.clone());
        } else if let Some(value) = info.bangumiid.as_ref() {
            info.media_source = Some(MediaSource::Bangumi);
            info.media_id = Some(value.clone());
        } else if let Some(value) = info.anilistid.as_ref() {
            info.media_source = Some(MediaSource::AniList);
            info.media_id = Some(value.clone());
        }
    }

    apply_range_total(
        &mut info.begin_season,
        &mut info.end_season,
        &mut info.total_season,
    );
    apply_range_total(
        &mut info.begin_episode,
        &mut info.end_episode,
        &mut info.total_episode,
    );
    info.title = parsed_title;
    info
}

/// 从标题移除扩展数据源ID标签；存在多个合法标签（如片名自带 {tmdb-99999} + 末尾真实 {tmdb-11111}）时取最靠右的合法 ID。
fn remove_explicit_media_id(
    title: &mut String,
    current: Option<String>,
    patterns: &[Regex],
) -> Option<String> {
    let mut media_id = current;
    if media_id.is_none() {
        let mut best: Option<(usize, String)> = None;
        for pattern in patterns {
            for capture in pattern.captures_iter(title) {
                if let (Some(full), Some(item)) = (capture.get(0), capture.get(1)) {
                    if let Some(normalized) = normalize_legacy_media_id(item.as_str()) {
                        let end = full.end();
                        if best.as_ref().is_none_or(|(best_end, _)| end >= *best_end) {
                            best = Some((end, normalized));
                        }
                    }
                }
            }
        }
        if let Some((_, id)) = best {
            media_id = Some(id);
        }
    }
    for pattern in patterns {
        *title = pattern.replace_all(title, "").trim().to_string();
    }
    media_id
}

/// 规范化旧版数字媒体ID，只保留大于0的纯数字值。
fn normalize_legacy_media_id(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && value.chars().all(|character| character.is_ascii_digit())
        && value.chars().any(|character| character != '0'))
    .then(|| value.to_string())
}

/// 计算显式季集范围总数，兼容倒序输入。
fn apply_range_total(begin: &mut Option<i64>, end: &mut Option<i64>, total: &mut Option<i64>) {
    match (*begin, *end) {
        (Some(begin_value), Some(end_value)) => {
            let (begin_value, end_value) = if begin_value > end_value {
                (end_value, begin_value)
            } else {
                (begin_value, end_value)
            };
            *begin = Some(begin_value);
            *end = Some(end_value);
            *total = Some(end_value - begin_value + 1);
        }
        (Some(_), None) => *total = Some(1),
        _ => {}
    }
}

/// 将显式标签覆盖到解析结果上。
fn apply_explicit_metainfo(meta: &mut MetaResult, explicit: &ExplicitMetaInfo) {
    if let Some(value) = explicit
        .tmdbid
        .as_deref()
        .and_then(|value| value.parse::<i64>().ok())
    {
        meta.tmdbid = Some(value);
    }
    if let Some(value) = explicit.doubanid.as_ref() {
        meta.doubanid = Some(value.clone());
    }
    if let Some(value) = explicit.media_source.as_ref() {
        meta.media_source = Some(*value);
    }
    if let Some(value) = explicit.media_id.as_ref() {
        meta.media_id = Some(value.clone());
    }
    if let Some(value) = explicit.episode_group.as_ref() {
        meta.episode_group = Some(value.clone());
    }
    if let Some(value) = explicit.media_type.as_ref() {
        meta.media_type = value.clone();
    }
    if let Some(value) = explicit.begin_season {
        meta.begin_season = Some(value);
    }
    if let Some(value) = explicit.end_season {
        meta.end_season = Some(value);
    }
    if let Some(value) = explicit.total_season {
        meta.total_season = value;
    }
    if let Some(value) = explicit.begin_episode {
        meta.begin_episode = Some(value);
    }
    if let Some(value) = explicit.end_episode {
        meta.end_episode = Some(value);
    }
    if let Some(value) = explicit.total_episode {
        meta.total_episode = value;
    }
}

/// 解析普通影视标题。
fn parse_video(
    title: &str,
    subtitle: Option<&str>,
    isfile: bool,
    options: &ParseOptions,
    subtitle_guard: SubtitleSeasonGuard,
) -> MetaResult {
    let mut meta = base_meta("video", title, subtitle, isfile);
    if title.is_empty() {
        return meta;
    }
    let original_title = title.to_string();
    let mut state = VideoState {
        continue_flag: true,
        ..VideoState::default()
    };

    if isfile && title.chars().all(|ch| ch.is_ascii_digit()) && title.len() < 5 {
        meta.begin_episode = title.parse::<i64>().ok();
        meta.total_episode = 1;
        meta.media_type = MEDIA_TYPE_TV.to_string();
        return meta;
    }
    if let Some(cap) = SEASON_FULL_RE.captures(title) {
        meta.media_type = MEDIA_TYPE_TV.to_string();
        meta.begin_season = cap
            .get(1)
            .and_then(|item| item.as_str().parse::<i64>().ok());
        if meta.begin_season.is_some() {
            meta.total_season = 1;
        }
        return meta;
    }

    let mut working_title = title.to_string();
    let mut stripped_first_bracket: Option<String> = None;
    if let Some(cap) = FIRST_BRACKET_RE.captures(&working_title) {
        if let Some(content) = cap.get(1) {
            let end = cap.get(0).map(|item| item.end()).unwrap_or(0);
            let bracket_trimmed = content.as_str().trim();
            let after_bracket = &working_title[end..];
            if BRACKET_DOT_TITLE_RE.is_match(content.as_str())
                && BRACKET_RESOURCE_RE.is_match(content.as_str())
            {
                working_title = format!("{}{}", content.as_str(), after_bracket);
            } else if !bracket_trimmed.is_empty()
                && LEADING_META_AFTER_BRACKET_RE.is_match(after_bracket.trim())
                && !bracket_trimmed.chars().all(|ch| ch.is_ascii_digit())
                && !BRACKET_RESOURCE_RE.is_match(bracket_trimmed)
                && match_release_group(
                    &format!("[{bracket_trimmed}]"),
                    options.release_group_regex.as_ref(),
                )
                .is_none()
            {
                working_title = format!("{bracket_trimmed} {}", after_bracket.trim())
                    .trim()
                    .to_string();
            } else {
                if !bracket_trimmed.is_empty() {
                    stripped_first_bracket = Some(bracket_trimmed.to_string());
                }
                working_title = after_bracket.to_string();
            }
        }
    }
    let mut leading_channel_pix: Option<String> = None;
    if let Some(cap) = LEADING_CHANNEL_PIX_RE.captures(&working_title) {
        if let Some(full) = cap.get(0) {
            if let Some(pix) = cap.get(1) {
                let lower = pix.as_str().to_ascii_lowercase();
                if matches!(lower.as_str(), "2k" | "4k" | "8k") {
                    leading_channel_pix = Some(lower);
                }
            }
            working_title = working_title[full.end()..].trim_start().to_string();
        }
    }
    let is_movie_collection = is_movie_year_range_collection(&working_title);
    if is_movie_collection {
        working_title = YEAR_RANGE_RE.replace_all(&working_title, "$1").to_string();
    } else {
        working_title = YEAR_RANGE_RE
            .replace_all(&working_title, "$1$2")
            .to_string();
    }
    working_title = SEASON_DISC_RE
        .replace_all(&working_title, |cap: &Captures<'_>| {
            let season = cap.name("season").map(|m| m.as_str()).unwrap_or("");
            let disc_num = cap
                .name("disc")
                .and_then(|m| m.as_str().parse::<i64>().ok())
                .unwrap_or(1);
            format!("S{season} Disc{disc_num}")
        })
        .to_string();
    working_title = PLUS_TILDE_EPISODE_RE
        .replace_all(&working_title, |cap: &Captures<'_>| {
            let season = cap.name("season").map(|m| m.as_str()).unwrap_or("");
            let ep1 = cap.name("ep1").map(|m| m.as_str()).unwrap_or("");
            let ep2 = cap.name("ep2").map(|m| m.as_str()).unwrap_or("");
            format!("{season}E{ep1}-E{ep2}")
        })
        .to_string();
    let bracket_episode_pack = extract_bracket_episode_pack(&working_title);
    if bracket_episode_pack.is_some() {
        working_title = BRACKET_EPISODE_PACK_RE
            .replace_all(&working_title, " ")
            .to_string();
        working_title = PLUS_BONUS_EPISODE_PACK_RE
            .replace_all(&working_title, " ")
            .to_string();
    }
    let decimal_episode_ints = extract_decimal_episode_ints(&original_title);
    if !decimal_episode_ints.is_empty() {
        working_title = DECIMAL_EPISODE_RE
            .replace_all(&working_title, |cap: &Captures<'_>| {
                cap.name("season_prefix")
                    .map(|m| format!(" {} ", m.as_str().trim()))
                    .unwrap_or_else(|| " ".to_string())
            })
            .to_string();
    }
    working_title = SPECIAL_EXTRA_TAG_RE
        .replace_all(&working_title, " ")
        .to_string();
    working_title = strip_file_size(&working_title);
    working_title = DATE_RE.replace_all(&working_title, "").to_string();
    working_title = strip_crc32_checksum(&working_title);
    working_title = CHANNEL_CODEC_GLUE_RE
        .replace_all(&working_title, " ")
        .to_string();

    let mut tokens = TokenCursor::new(&working_title);
    let mut token = tokens.get_next();
    while let Some(current) = token {
        state.index += 1;
        if is_crc32_token(&current) {
            state.stop_name_flag = true;
            token = tokens.get_next();
            state.continue_flag = true;
            continue;
        }
        let prev_last_type = state.last_token_type.clone();
        init_part(&mut meta, &mut state, &current, &mut tokens);
        if state.continue_flag {
            init_name(&mut meta, &mut state, &current, &tokens);
        }
        if state.continue_flag {
            init_year(&mut meta, &mut state, &current);
        }
        if state.continue_flag {
            init_resource_pix(&mut meta, &mut state, &current, &tokens);
        }
        if state.continue_flag {
            init_season(&mut meta, &mut state, &current, &tokens, isfile);
        }
        if state.continue_flag {
            init_episode(
                &mut meta,
                &mut state,
                &current,
                &tokens,
                &original_title,
                isfile,
            );
        }
        if state.continue_flag {
            init_resource_type(&mut meta, &mut state, &current);
        }
        if state.continue_flag {
            init_web_source(
                &mut meta,
                &mut state,
                &current,
                &mut tokens,
                &options.streaming_platforms,
            );
        }
        if state.continue_flag {
            init_video_encode(&mut meta, &mut state, &current, &tokens);
        }
        if state.continue_flag {
            init_video_bit(&mut meta, &mut state, &current);
        }
        if state.continue_flag {
            init_audio_encode(&mut meta, &mut state, &current);
        }
        if state.continue_flag {
            init_fps(&mut meta, &mut state, &current);
        }
        // 遇到未被任何解析器消费的普通单集标题词时清空 episode 延续态，防止跨词误吞数字作为结束集号。
        if state.continue_flag && state.last_token_type == "episode" && prev_last_type == "episode"
        {
            state.last_token_type.clear();
        }
        token = tokens.get_next();
        state.continue_flag = true;
    }

    if meta.resource_pix.is_none() && leading_channel_pix.is_some() {
        meta.resource_pix = leading_channel_pix;
    }
    if !state.effect.is_empty() {
        state.effect.sort_by_key(|item| effect_sort_key(item));
        meta.resource_effect = Some(state.effect.join(" "));
    }
    if !state.source.is_empty() {
        normalize_resource_sources(&mut state.source);
        meta.resource_type = Some(state.source.join(" "));
    }
    if meta
        .resource_type
        .as_deref()
        .map(|value| value.contains("BluRay"))
        .unwrap_or(false)
        && (subtitle.map(has_diy_description).unwrap_or(false)
            || DIY_TITLE_RE.is_match(&original_title))
    {
        meta.resource_type = meta.resource_type.map(|value| format!("{value} DIY"));
    }
    if let Some((ep1, ep2)) = bracket_episode_pack {
        if meta.begin_episode.is_none() {
            meta.begin_episode = Some(ep1);
            meta.end_episode = Some(ep2);
            meta.total_episode = ep2 - ep1 + 1;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
    }
    if !decimal_episode_ints.is_empty() {
        if meta.media_type == MEDIA_TYPE_UNKNOWN {
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
        sanitize_decimal_episode(&mut meta, &original_title, &decimal_episode_ints);
    }
    if is_movie_collection && meta.media_type != MEDIA_TYPE_TV {
        meta.media_type = MEDIA_TYPE_COLLECTION.to_string();
        meta.year = None;
    }
    let org_string = meta.org_string.clone().unwrap_or_default();
    init_subtitle(
        &mut meta,
        &org_string,
        SubtitleSeasonGuard::default(),
        None,
        false,
    );
    if let Some(subtitle) = subtitle {
        init_description(&mut meta, subtitle, subtitle_guard);
    }
    if !decimal_episode_ints.is_empty() {
        sanitize_decimal_episode(&mut meta, &original_title, &decimal_episode_ints);
    }
    let cn_name = meta.cn_name.clone();
    meta.cn_name = fix_video_name(&mut meta, cn_name);
    let en_name = meta.en_name.clone();
    meta.en_name = fix_video_name(&mut meta, en_name).map(|name| to_title_case(&name));
    if meta_name(&meta).is_none() {
        if let Some(bracket) = stripped_first_bracket.as_deref() {
            if !bracket.chars().all(|ch| ch.is_ascii_digit())
                && !BRACKET_RESOURCE_RE.is_match(bracket)
                && match_release_group(
                    &format!("[{bracket}]"),
                    options.release_group_regex.as_ref(),
                )
                .is_none()
            {
                if is_chinese(bracket) {
                    meta.cn_name = fix_video_name(&mut meta, Some(bracket.to_string()));
                } else {
                    meta.en_name = fix_video_name(&mut meta, Some(bracket.to_string()))
                        .map(|name| to_title_case(&name));
                }
            }
        }
    }
    if meta
        .part
        .as_deref()
        .map(|value| value.eq_ignore_ascii_case("PART"))
        .unwrap_or(false)
    {
        meta.part = None;
    }
    if meta.cn_name.is_none() && meta.en_name.is_some() {
        if let Some(subtitle) = subtitle {
            if is_pinyin_like(meta.en_name.as_deref().unwrap_or_default()) {
                if let Some(cn_name) = get_title_from_description(subtitle) {
                    if cn_name.chars().count()
                        == meta
                            .en_name
                            .as_ref()
                            .map(|value| value.split_whitespace().count())
                            .unwrap_or(0)
                    {
                        meta.cn_name = Some(cn_name);
                    }
                }
            }
        }
    }
    meta.resource_team = match_release_group(&original_title, options.release_group_regex.as_ref());
    meta.customization = match_customization(&original_title, options.customization_regex.as_ref());
    meta.content_variant =
        match_content_variant(&original_title, options.content_variant_rules.as_ref());
    if meta.video_bit.is_none() {
        meta.video_bit = extract_video_bit(meta.video_encode.as_deref().unwrap_or_default());
    }
    meta
}

/// 解析动漫标题。
fn parse_anime(
    title: &str,
    subtitle: Option<&str>,
    isfile: bool,
    options: &ParseOptions,
    subtitle_guard: SubtitleSeasonGuard,
) -> MetaResult {
    let mut meta = base_meta("anime", title, subtitle, isfile);
    if title.is_empty() {
        return meta;
    }
    let original_title = title.to_string();
    let (protected_title, leading_num_token) = protect_leading_numeric_anime_title(title);
    let prepared = prepare_anime_title(&protected_title);
    let parsed = Parser::new(&prepared).parse().ok();
    // 未改变原文时复用同一次 anitomy 结果，常见英文文件名无需重复扫描。
    let parsed_origin = (prepared != protected_title)
        .then(|| Parser::new(&protected_title).parse().ok())
        .flatten();
    let origin_elements = if prepared == protected_title {
        parsed.as_ref()
    } else {
        parsed_origin.as_ref()
    };
    let origin_name =
        origin_elements.and_then(|elements| first_element(elements, Category::AnimeTitle));
    let origin_release_group =
        origin_elements.and_then(|elements| first_element(elements, Category::ReleaseGroup));
    let matched_release_group =
        match_release_group(&original_title, options.release_group_regex.as_ref());

    if let Some(elements) = parsed.as_ref() {
        let mut name = first_element(elements, Category::AnimeTitle);
        let valid_initial_name = name.clone().filter(|candidate| {
            is_valid_anime_title_candidate(
                candidate,
                origin_release_group.as_deref(),
                matched_release_group.as_deref(),
            )
        });
        if should_replace_anime_name(
            name.as_deref(),
            origin_release_group.as_deref(),
            matched_release_group.as_deref(),
        ) {
            if let Some(candidate) = origin_name.as_ref().filter(|value| {
                !should_retry_anime_name(Some(value.as_str()))
                    && is_valid_anime_title_candidate(
                        value,
                        origin_release_group.as_deref(),
                        matched_release_group.as_deref(),
                    )
            }) {
                name = Some(candidate.clone());
            }
        }
        if should_replace_anime_name(
            name.as_deref(),
            origin_release_group.as_deref(),
            matched_release_group.as_deref(),
        ) {
            if let Some(candidate) = prepared_release_group_title(&prepared, &matched_release_group)
            {
                name = Some(candidate);
            }
        }
        if should_replace_anime_name(
            name.as_deref(),
            origin_release_group.as_deref(),
            matched_release_group.as_deref(),
        ) {
            if let Some(candidate) = preferred_anime_name_from_brackets(
                &original_title,
                origin_release_group.as_deref(),
                matched_release_group.as_deref(),
            ) {
                name = Some(candidate);
            }
        }
        if should_replace_anime_name(
            name.as_deref(),
            origin_release_group.as_deref(),
            matched_release_group.as_deref(),
        ) {
            if let Some(retry_name) = Parser::new(&format!("[ANIME]{prepared}"))
                .parse()
                .ok()
                .as_ref()
                .and_then(|elements| first_element(elements, Category::AnimeTitle))
                .filter(|candidate| {
                    is_valid_anime_title_candidate(
                        candidate,
                        origin_release_group.as_deref(),
                        matched_release_group.as_deref(),
                    )
                })
            {
                name = Some(retry_name);
            }
        }
        if should_replace_anime_name(
            name.as_deref(),
            origin_release_group.as_deref(),
            matched_release_group.as_deref(),
        ) {
            let bracket_candidate = FIRST_BRACKET_RE
                .captures(&prepared)
                .and_then(|cap| cap.get(1).map(|item| item.as_str().trim().to_string()))
                .filter(|candidate| {
                    is_valid_anime_title_candidate(
                        candidate,
                        origin_release_group.as_deref(),
                        matched_release_group.as_deref(),
                    )
                });
            if bracket_candidate.is_some() {
                name = bracket_candidate;
            } else if valid_initial_name.is_some() {
                name = valid_initial_name;
            }
        }
        // 修复 anitomy 将紧贴在片名后、方括号集号前的片名数字（如 Mob Psycho 100 [01]）误归为集号。
        let mut overridden_bracket_ep: Option<i64> = None;
        if let Some(ref mut current_name) = name {
            if let Some((restored_name, bracket_ep)) =
                restore_trailing_number_before_bracket_ep(current_name, &original_title)
            {
                *current_name = restored_name;
                overridden_bracket_ep = Some(bracket_ep);
            }
        }
        if let Some(name) = name {
            split_anime_name(&mut meta, &name, &original_title, &prepared);
            restore_anime_slash_en_name(&mut meta, &original_title);
        }
        if let Some(cn_name) = meta.cn_name.clone() {
            let cleaned = clean_anime_cn_name(&cn_name);
            let restored = restore_leading_numeric_token(&cleaned, leading_num_token.as_deref());
            meta.cn_name = (!restored.is_empty()).then_some(restored);
        }
        if let Some(en_name) = meta.en_name.clone() {
            let fixed = clean_anime_en_name(&en_name);
            if fixed.is_empty() {
                meta.en_name = None;
            } else {
                let titled = to_title_case(&fixed);
                let restored = restore_leading_numeric_token(&titled, leading_num_token.as_deref());
                meta.en_name = (!restored.is_empty()).then_some(restored);
            }
        }
        if let Some(year) = first_element(elements, Category::AnimeYear)
            .filter(|value| value.chars().all(|ch| ch.is_ascii_digit()))
        {
            meta.year = Some(year);
        }
        let seasons = all_elements(elements, Category::AnimeSeason);
        if let Some((begin, end)) = range_from_values(&seasons) {
            meta.begin_season = Some(begin);
            if end != begin {
                meta.end_season = Some(end);
                meta.total_season = end - begin + 1;
            } else {
                meta.total_season = 1;
            }
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
        let episodes = all_elements(elements, Category::EpisodeNumber);
        if let Some(bracket_ep) = overridden_bracket_ep {
            meta.begin_episode = Some(bracket_ep);
            meta.end_episode = None;
            meta.total_episode = 1;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        } else if let Some((begin, end)) = range_from_values(&episodes) {
            meta.begin_episode = Some(begin);
            if end != begin {
                meta.end_episode = Some(end);
                meta.total_episode = end - begin + 1;
            } else {
                meta.total_episode = 1;
            }
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
        if let Some(episode) = tv_episode_hint(&original_title) {
            meta.begin_episode = Some(episode);
            meta.end_episode = None;
            meta.total_episode = 1;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
        if let Some((begin, end)) = tv_episode_range_hint(&original_title) {
            meta.begin_episode = Some(begin);
            meta.end_episode = Some(end);
            meta.total_episode = end - begin + 1;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
        if meta.media_type == MEDIA_TYPE_UNKNOWN {
            let anime_type = first_element(elements, Category::AnimeType);
            if anime_type
                .as_deref()
                .map(|value| value.eq_ignore_ascii_case("TV"))
                .unwrap_or(false)
            {
                meta.media_type = MEDIA_TYPE_TV.to_string();
            } else if !first_element(elements, Category::Source)
                .as_deref()
                .map(|value| value.eq_ignore_ascii_case("WEBRip"))
                .unwrap_or(false)
            {
                meta.media_type = MEDIA_TYPE_MOVIE.to_string();
            }
        }
        meta.resource_pix =
            first_element(elements, Category::VideoResolution).and_then(normalize_resource_pix);
        let preferred_leading =
            preferred_leading_anime_release_group(&original_title).filter(|group| {
                if is_invalid_anime_release_group(group) {
                    return false;
                }
                !(meta.cn_name.is_none()
                    && meta
                        .en_name
                        .as_deref()
                        .is_some_and(|en| normalize_ascii_key(en) == normalize_ascii_key(group)))
            });
        let matched_team = matched_release_group.map(|matched| {
            expand_leading_bracket_at_group(&original_title, &matched).unwrap_or(matched)
        });
        let filtered_origin_group = origin_release_group
            .map(|group| group.trim().to_string())
            .filter(|group| !group.is_empty() && !is_invalid_anime_release_group(group));
        meta.resource_team = matched_team
            .or(preferred_leading)
            .or(filtered_origin_group)
            .map(|group| group.trim().to_string())
            .filter(|group| !group.is_empty());
        meta.customization =
            match_customization(&original_title, options.customization_regex.as_ref());
        meta.content_variant =
            match_content_variant(&original_title, options.content_variant_rules.as_ref());
        let mut sources = VideoState::default();
        for source in all_elements(elements, Category::Source) {
            append_resource_source(&mut sources, &source);
        }
        if !sources.source.is_empty() {
            meta.resource_type = Some(sources.source.join(" "));
        }
        if meta.resource_type.is_none() {
            meta.resource_type = extract_anime_resource_type(&original_title);
        }
        meta.video_encode = first_element(elements, Category::VideoTerm);
        if meta
            .video_encode
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("HEVC"))
        {
            meta.video_encode = Some("HEVC".to_string());
        }
        meta.video_bit = extract_video_bit(&original_title)
            .or_else(|| extract_video_bit(meta.video_encode.as_deref().unwrap_or_default()));
        meta.audio_encode = first_element(elements, Category::AudioTerm);
        if meta
            .audio_encode
            .as_deref()
            .is_some_and(|value| value.contains('_'))
        {
            meta.audio_encode = meta
                .audio_encode
                .as_deref()
                .and_then(|value| value.split('_').next())
                .map(str::to_string);
        }
        if meta.audio_encode.is_none() {
            meta.audio_encode = extract_channel_audio(&original_title);
        }
        init_anime_fps(&mut meta, &original_title);
        let org_string = meta.org_string.clone().unwrap_or_default();
        init_subtitle(
            &mut meta,
            &org_string,
            SubtitleSeasonGuard::default(),
            None,
            false,
        );
        if let Some(subtitle) = subtitle {
            init_description(&mut meta, subtitle, subtitle_guard);
        }
        let decimal_ints = extract_decimal_episode_ints(&original_title);
        if !decimal_ints.is_empty() {
            sanitize_decimal_episode(&mut meta, &original_title, &decimal_ints);
        }
    }
    if meta.media_type == MEDIA_TYPE_UNKNOWN && meta_name(&meta).is_none() {
        meta.media_type = MEDIA_TYPE_TV.to_string();
    }
    meta
}

/// 从原始方括号内容中挑一个更像动漫标题的候选项。
fn preferred_anime_name_from_brackets(
    title: &str,
    origin_release_group: Option<&str>,
    matched_release_group: Option<&str>,
) -> Option<String> {
    let mut best: Option<(i32, String)> = None;
    for captures in BRACKET_CONTENT_RE.captures_iter(title) {
        let Some(content) = captures.get(1).map(|item| item.as_str().trim()) else {
            continue;
        };
        if content.is_empty() || should_retry_anime_name(Some(content)) {
            continue;
        }
        let normalized_content = content.trim_matches(['[', ']']);
        if normalized_content
            .split_whitespace()
            .any(|part| VIDEO_ENCODE_PATTERN.is_match(part) || extract_video_bit(part).is_some())
        {
            continue;
        }
        let is_origin_release_group = origin_release_group
            .is_some_and(|value| normalized_content.eq_ignore_ascii_case(value));
        let is_matched_release_group = matched_release_group
            .is_some_and(|value| normalized_content.eq_ignore_ascii_case(value));
        if (is_origin_release_group || is_matched_release_group)
            && !is_likely_release_group_title(normalized_content)
        {
            continue;
        }
        if normalized_content.chars().all(|ch| ch.is_ascii_digit())
            || normalized_content
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | ' '))
                && (RESOURCES_PIX_PATTERN.is_match(normalized_content)
                    || RESOURCES_PIX_PATTERN2.is_match(normalized_content)
                    || BRACKET_RESOURCE_RE.is_match(normalized_content)
                    || SEASON_PATTERN.is_match(normalized_content)
                    || EPISODE_PATTERN.is_match(normalized_content))
        {
            continue;
        }
        if is_likely_subtitle_label(normalized_content)
            || ANIME_CATEGORY_LABEL_RE.is_match(normalized_content)
        {
            continue;
        }
        let mut score = 0;
        if normalized_content
            .chars()
            .any(|ch| ch.is_ascii_alphabetic())
        {
            score += 3;
        }
        if is_chinese(normalized_content) {
            score += 2;
        }
        if normalized_content.contains('/') {
            score += 4;
        }
        if normalized_content.contains('/')
            && normalized_content
                .split('/')
                .any(|part| part.chars().any(|ch| ch.is_ascii_alphabetic()))
        {
            score += 4;
        }
        if normalized_content.split_whitespace().count() > 1 {
            score += 1;
        }
        if normalized_content.len() >= 4 {
            score += 1;
        }
        if let Some((current_score, current_value)) = best.as_ref() {
            if score > *current_score
                || (score == *current_score && normalized_content.len() > current_value.len())
            {
                best = Some((score, normalized_content.to_string()));
            }
        } else {
            best = Some((score, normalized_content.to_string()));
        }
    }
    best.map(|(_, value)| value)
}

/// 当 anitomy 将唯一标题误归为发布组时，从预处理后的第一个方括号恢复标题。
fn prepared_release_group_title(
    prepared: &str,
    matched_release_group: &Option<String>,
) -> Option<String> {
    let candidate = FIRST_BRACKET_RE
        .captures(prepared)
        .and_then(|cap| cap.get(1).map(|item| item.as_str().trim().to_string()))?;
    if candidate.is_empty()
        || matched_release_group
            .as_deref()
            .is_some_and(|group| candidate.eq_ignore_ascii_case(group))
        || !is_likely_release_group_title(&candidate)
    {
        return None;
    }
    Some(candidate)
}

/// 创建基础元信息结构。
fn base_meta(kind: &str, title: &str, subtitle: Option<&str>, isfile: bool) -> MetaResult {
    MetaResult {
        kind: kind.to_string(),
        title: String::new(),
        org_string: (!title.is_empty()).then(|| title.trim().to_string()),
        subtitle: subtitle
            .filter(|value| !value.is_empty())
            .map(|value| value.trim().to_string()),
        isfile,
        media_type: MEDIA_TYPE_UNKNOWN.to_string(),
        ..MetaResult::default()
    }
}

/// 判断前导零词元是否为片名组成部分。
///
/// 仅当词元是单个 "0"、前一个词元不是纯数字、且后面紧跟季、集或年份标记时成立，
/// 用于保留 "Show 0" 这类编号续作，同时继续过滤 "2.0" 这类音轨分数。
fn is_zero_title_token(token: &str, tokens: &TokenCursor) -> bool {
    if token != "0" {
        return false;
    }
    if tokens
        .prev()
        .is_some_and(|previous| previous.chars().all(|ch| ch.is_ascii_digit()))
    {
        return false;
    }
    tokens.cur().is_some_and(|next| {
        SEASON_PATTERN.is_match(&next)
            || EPISODE_PATTERN.is_match(&next)
            || (next.len() == 4 && next.chars().all(|ch| ch.is_ascii_digit()))
    })
}

/// 处理普通影视标题名称字段；已识别的文件后缀由完整入口在分词前统一剥离。
fn init_name(meta: &mut MetaResult, state: &mut VideoState, token: &str, tokens: &TokenCursor) {
    if token.is_empty() {
        return;
    }
    if !state.unknown_name_str.is_empty() {
        if meta.cn_name.is_none() {
            if meta.en_name.is_none() {
                meta.en_name = Some(state.unknown_name_str.clone());
            } else if Some(state.unknown_name_str.as_str()) != meta.year.as_deref() {
                meta.en_name = Some(format!(
                    "{} {}",
                    meta.en_name.clone().unwrap_or_default(),
                    state.unknown_name_str
                ));
            }
            state.last_token_type = "enname".to_string();
        }
        state.unknown_name_str.clear();
    }
    if state.stop_name_flag {
        return;
    }
    if token.eq_ignore_ascii_case("AKA") {
        state.continue_flag = false;
        state.stop_name_flag = true;
        return;
    }
    if ["共", "第", "季", "集", "话", "話", "期"].contains(&token) {
        state.last_token_type = "name_se_words".to_string();
        return;
    }
    if is_chinese(token) {
        state.last_token_type = "cnname".to_string();
        if meta.cn_name.is_none() {
            meta.cn_name = Some(token.to_string());
        } else if !state.stop_cnname_flag {
            if NAME_MOVIE_WORDS_PATTERN.is_match(token)
                || (!NAME_NO_CHINESE_PATTERN.is_match(token)
                    && !["共", "第", "季", "集", "话", "話", "期"]
                        .iter()
                        .any(|word| token.contains(word)))
            {
                meta.cn_name = Some(format!(
                    "{} {}",
                    meta.cn_name.clone().unwrap_or_default(),
                    token
                ));
            }
            state.stop_cnname_flag = true;
        }
        return;
    }
    let is_roman_digit =
        token.chars().any(|ch| "MDCLXVI".contains(ch)) && ROMAN_NUMERALS_PATTERN.is_match(token);
    if token.chars().all(|ch| ch.is_ascii_digit()) || is_roman_digit {
        if state.last_token_type == "name_se_words"
            || (token.chars().all(|ch| ch.is_ascii_digit())
                && matches!(state.last_token_type.as_str(), "SEASON" | "EPISODE"))
        {
            return;
        }
        if meta_name(meta).is_some() {
            // 单个 "0" 后接季、集或年份标记时属于片名，其余前导零词元仍按噪声丢弃
            if token.starts_with('0') && !is_zero_title_token(token, tokens) {
                return;
            }
            if token.chars().all(|ch| ch.is_ascii_digit())
                && state.last_token_type == "cnname"
                && token
                    .parse::<i64>()
                    .ok()
                    .filter(|value| *value < 1900)
                    .is_some()
            {
                return;
            }
            if (token.chars().all(|ch| ch.is_ascii_digit()) && token.len() < 4) || is_roman_digit {
                if state.last_token_type == "cnname" {
                    meta.cn_name = Some(format!(
                        "{} {}",
                        meta.cn_name.clone().unwrap_or_default(),
                        token
                    ));
                } else if state.last_token_type == "enname"
                    || (is_roman_digit
                        && state.last_token_type == "EPISODE"
                        && meta.en_name.is_some())
                {
                    meta.en_name = Some(format!(
                        "{} {}",
                        meta.en_name.clone().unwrap_or_default(),
                        token
                    ));
                    state.last_token_type = "enname".to_string();
                }
                state.continue_flag = false;
            } else if token.len() == 4 && state.unknown_name_str.is_empty() {
                state.unknown_name_str = token.to_string();
            }
        } else if state.unknown_name_str.is_empty() {
            state.unknown_name_str = token.to_string();
        }
    } else if SEASON_PATTERN.is_match(token) {
        if meta
            .en_name
            .as_deref()
            .map(|value| SEASON_SUFFIX_RE.is_match(value))
            .unwrap_or(false)
        {
            meta.en_name = Some(format!("{} ", meta.en_name.clone().unwrap_or_default()));
        }
        state.stop_name_flag = true;
    } else if EPISODE_PATTERN.is_match(token)
        || RESOURCES_TYPE_PATTERN.is_match(token)
        || RESOURCES_PIX_PATTERN.is_match(token)
    {
        state.stop_name_flag = true;
    } else {
        if let Some(name) = meta.en_name.as_mut() {
            *name = format!("{name} {token}");
        } else {
            meta.en_name = Some(token.to_string());
        }
        state.last_token_type = "enname".to_string();
    }
}

/// 识别 Part/Cd/Dvd 等分段；拒绝无编号的孤立 DISC/DISK/CD/DVD/PART，避免劫持 Discovery Channel 等流媒体源。
fn init_part(meta: &mut MetaResult, state: &mut VideoState, token: &str, tokens: &mut TokenCursor) {
    if meta_name(meta).is_none() {
        return;
    }
    if meta.year.is_none()
        && meta.begin_season.is_none()
        && meta.begin_episode.is_none()
        && meta.resource_pix.is_none()
        && meta.resource_type.is_none()
    {
        return;
    }
    if let Some(cap) = PART_PATTERN.captures(token) {
        let Some(matched) = cap.get(1).map(|item| item.as_str()) else {
            return;
        };
        let next_value = tokens.cur();
        let has_next_index = next_value.as_deref().is_some_and(|next| {
            let next_upper = next.to_uppercase();
            (next.chars().all(|ch| ch.is_ascii_digit())
                && (next.len() == 1 || next.len() == 2 && next.starts_with('0')))
                || ["A", "B", "C", "I", "II", "III"].contains(&next_upper.as_str())
        });
        let is_bare_label = matches!(
            matched.to_ascii_uppercase().as_str(),
            "PART" | "CD" | "DVD" | "DISK" | "DISC"
        );
        if is_bare_label && !has_next_index {
            return;
        }
        if meta.part.is_none() {
            meta.part = Some(matched.to_string());
        }
        if has_next_index {
            if let Some(next_value) = next_value {
                meta.part = Some(format!(
                    "{}{}",
                    meta.part.clone().unwrap_or_default(),
                    next_value
                ));
                tokens.get_next();
            }
        }
        state.last_token_type = "part".to_string();
        state.continue_flag = false;
    }
}

/// 识别年份。
fn init_year(meta: &mut MetaResult, state: &mut VideoState, token: &str) {
    if meta_name(meta).is_none() || !token.chars().all(|ch| ch.is_ascii_digit()) || token.len() != 4
    {
        return;
    }
    let Some(year) = token
        .parse::<i64>()
        .ok()
        .filter(|value| *value > 1900 && *value < 2050)
    else {
        return;
    };
    if let Some(existing) = meta.year.clone() {
        if let Some(en_name) = meta.en_name.as_mut() {
            *en_name = format!("{} {}", en_name.trim(), existing);
        } else if let Some(cn_name) = meta.cn_name.as_mut() {
            *cn_name = format!("{cn_name} {existing}");
        }
    } else if meta
        .en_name
        .as_deref()
        .map(|value| SEASON_SUFFIX_RE.is_match(value))
        .unwrap_or(false)
    {
        meta.en_name = Some(format!("{} ", meta.en_name.clone().unwrap_or_default()));
    }
    meta.year = Some(year.to_string());
    state.last_token_type = "year".to_string();
    state.continue_flag = false;
    state.stop_name_flag = true;
}

/// 识别分辨率；跳过 4K Remastered 等母带修复说明，并允许显式像素行高覆盖模糊 4k/2k/8k。
fn init_resource_pix(
    meta: &mut MetaResult,
    state: &mut VideoState,
    token: &str,
    tokens: &TokenCursor,
) {
    if meta_name(meta).is_none() {
        return;
    }
    if let Some(cap) = RESOURCES_PIX_PATTERN.captures(token) {
        state.last_token_type = "pix".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        if meta.resource_pix.is_none()
            || meta
                .resource_pix
                .as_deref()
                .is_some_and(|cur| matches!(cur, "2k" | "4k" | "8k"))
        {
            let value = cap
                .get(1)
                .or_else(|| cap.get(2))
                .map(|item| item.as_str().to_lowercase());
            meta.resource_pix = value.map(|mut item| {
                if item.chars().all(|ch| ch.is_ascii_digit()) && !item.ends_with(['k', 'p', 'i']) {
                    item.push('p');
                }
                item
            });
        }
    } else if let Some(cap) = RESOURCES_PIX_PATTERN2.captures(token) {
        let next_is_remaster = tokens.cur().is_some_and(|next| {
            matches!(
                next.to_ascii_lowercase().as_str(),
                "remastered" | "remaster" | "restoration" | "restored" | "scan" | "master"
            )
        });
        if next_is_remaster {
            return;
        }
        state.last_token_type = "pix".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        if meta.resource_pix.is_none() {
            meta.resource_pix = cap.get(1).map(|item| item.as_str().to_lowercase());
        }
    }
}

/// 识别季。
fn init_season(
    meta: &mut MetaResult,
    state: &mut VideoState,
    token: &str,
    tokens: &TokenCursor,
    isfile: bool,
) {
    let mut captures = SEASON_PATTERN.captures_iter(token).peekable();
    if captures.peek().is_some() {
        state.last_token_type = "season".to_string();
        meta.media_type = MEDIA_TYPE_TV.to_string();
        state.stop_name_flag = true;
        state.continue_flag = true;
        for cap in captures {
            let value = (1..=3).find_map(|index| {
                cap.get(index)
                    .and_then(|item| item.as_str().parse::<i64>().ok())
            });
            if let Some(season) = value {
                if meta.begin_season.is_none() {
                    meta.begin_season = Some(season);
                    meta.total_season = 1;
                } else if season > meta.begin_season.unwrap_or_default() {
                    meta.end_season = Some(season);
                    meta.total_season = meta.end_season.unwrap_or_default()
                        - meta.begin_season.unwrap_or_default()
                        + 1;
                    if isfile && meta.total_season > 1 {
                        meta.end_season = None;
                        meta.total_season = 1;
                    }
                }
            }
        }
    } else if token.chars().all(|ch| ch.is_ascii_digit()) {
        if state.last_token_type == "SEASON" && meta.begin_season.is_none() && token.len() < 3 {
            let next_is_bit = tokens.cur().is_some_and(|next| {
                next.eq_ignore_ascii_case("bit") || next.eq_ignore_ascii_case("bits")
            });
            if !next_is_bit {
                meta.begin_season = token.parse::<i64>().ok();
                meta.total_season = 1;
                // "Season N" 已被消费为季号时，移除 en_name 末尾孤立残留的 "Season"。
                if let Some(en_name) = meta.en_name.as_deref() {
                    let trimmed = SEASON_SUFFIX_RE
                        .replace_all(en_name.trim_end(), "")
                        .trim_end()
                        .to_string();
                    meta.en_name = (!trimmed.is_empty()).then_some(trimmed);
                }
                state.last_token_type = "season".to_string();
                state.stop_name_flag = true;
                state.continue_flag = false;
                meta.media_type = MEDIA_TYPE_TV.to_string();
            }
        }
    } else if token.eq_ignore_ascii_case("SEASON") && meta.begin_season.is_none() {
        state.last_token_type = "SEASON".to_string();
    } else if meta.media_type == MEDIA_TYPE_TV && meta.begin_season.is_none() {
        meta.begin_season = Some(1);
    }
}

/// 识别集。
fn init_episode(
    meta: &mut MetaResult,
    state: &mut VideoState,
    token: &str,
    tokens: &TokenCursor,
    original_title: &str,
    isfile: bool,
) {
    if is_crc32_token(token) {
        return;
    }
    let mut captures = EPISODE_PATTERN.captures_iter(token).peekable();
    if captures.peek().is_some() {
        state.last_token_type = "episode".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        meta.media_type = MEDIA_TYPE_TV.to_string();
        // 仅当后续词元完整匹配显式季集格式时，才覆盖此前由片名裸数字启发式暂猜的集号。
        if state.bare_digit_episode && EXPLICIT_EPISODE_OVERRIDE_RE.is_match(token) {
            meta.begin_episode = None;
            meta.end_episode = None;
            meta.total_episode = 0;
            meta.episode_list = None;
            state.bare_digit_episode = false;
        }
        let mut extracted = Vec::new();
        if DISCRETE_MULTI_EP_TOKEN_RE.is_match(token) {
            for cap in SINGLE_EP_ITEM_RE.captures_iter(token) {
                if let Some(ep) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
                    extracted.push(ep);
                }
            }
        } else {
            for cap in captures {
                let value = (1..=4).find_map(|index| {
                    cap.get(index)
                        .and_then(|item| item.as_str().parse::<i64>().ok())
                });
                if let Some(episode) = value {
                    extracted.push(episode);
                }
            }
        }
        // 单词元无连字符离散多集列举（如 S01E01E03E05）保留真实离散集号并按实际集数计数。
        let has_range_dash = token
            .chars()
            .any(|ch| matches!(ch, '-' | '~' | '～' | '–' | '—'));
        if meta.begin_episode.is_none() && extracted.len() >= 2 && !has_range_dash {
            let mut unique_eps = extracted.clone();
            unique_eps.sort_unstable();
            unique_eps.dedup();
            if unique_eps.len() >= 2
                && (unique_eps[unique_eps.len() - 1] - unique_eps[0] + 1) != unique_eps.len() as i64
                && !(isfile && unique_eps.len() > 2)
            {
                meta.begin_episode = Some(unique_eps[0]);
                meta.end_episode = Some(unique_eps[unique_eps.len() - 1]);
                meta.total_episode = unique_eps.len() as i64;
                meta.episode_list = Some(unique_eps);
                return;
            }
        }
        for episode in extracted {
            if meta.begin_episode.is_none() {
                meta.begin_episode = Some(episode);
                meta.total_episode = 1;
            } else if episode > meta.begin_episode.unwrap_or_default() {
                let begin = meta.begin_episode.unwrap_or_default();
                meta.end_episode = Some(episode);
                meta.total_episode = episode - begin + 1;
                if isfile
                    && meta.total_episode > 2
                    && !has_explicit_episode_range(original_title, begin, episode)
                {
                    meta.end_episode = None;
                    meta.total_episode = 1;
                }
            }
        }
    } else if token.chars().all(|ch| ch.is_ascii_digit()) {
        let value = token.parse::<i64>().ok();
        let next_token = tokens.cur();
        if is_audio_channel_digit(token, next_token.as_deref(), original_title) {
            return;
        }
        if let Some(ep_val) = value {
            if RESOLUTION_EPISODE_NUMS.contains(&ep_val)
                && (next_token.as_deref().is_some_and(|next| {
                    next.eq_ignore_ascii_case("p") || next.eq_ignore_ascii_case("i")
                }) || is_resolution_token_in_title(original_title, ep_val))
            {
                return;
            }
        }
        if meta.begin_episode.is_some()
            && meta.end_episode.is_none()
            && token.len() < 5
            && value.unwrap_or_default() > meta.begin_episode.unwrap_or_default()
            && state.last_token_type == "episode"
        {
            let begin = meta.begin_episode.unwrap_or_default();
            let end = value.unwrap_or_default();
            let explicit_range = has_explicit_episode_range(original_title, begin, end);
            let bare_dash_range = !state.bare_digit_episode && explicit_range;
            let adjacent_pair = end == begin + 1 && token.len() <= 2;
            if state.bare_digit_episode || bare_dash_range || adjacent_pair {
                meta.end_episode = value;
                meta.total_episode = end - begin + 1;
                if isfile && meta.total_episode > 2 && !explicit_range {
                    meta.end_episode = None;
                    meta.total_episode = 1;
                }
                state.continue_flag = false;
                meta.media_type = MEDIA_TYPE_TV.to_string();
            }
        } else if meta.begin_episode.is_none()
            && token.len() > 1
            && token.len() < 4
            && !matches!(
                state.last_token_type.as_str(),
                "year"
                    | "videoencode"
                    | "audioencode"
                    | "videobit"
                    | "pix"
                    | "source"
                    | "effect"
                    | "part"
                    | "fps"
            )
            && !(meta.media_type != MEDIA_TYPE_TV
                && meta.begin_season.is_none()
                && (meta.resource_pix.is_some()
                    || !state.source.is_empty()
                    || meta.audio_encode.is_some()
                    || meta.video_encode.is_some()))
            && !(matches!(token, "264" | "265")
                && (meta.resource_pix.is_some()
                    || !state.source.is_empty()
                    || meta.audio_encode.is_some()
                    || meta.video_encode.is_some()))
            && token != state.unknown_name_str
        {
            meta.begin_episode = value;
            meta.total_episode = 1;
            // 记录该起始集号来自无前导标记的裸数字猜测，允许被后续显式 SxxEyy 覆盖。
            state.bare_digit_episode = true;
            state.last_token_type = "episode".to_string();
            state.continue_flag = false;
            state.stop_name_flag = true;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        } else if state.last_token_type == "EPISODE"
            && meta.begin_episode.is_none()
            && token.len() < 5
        {
            meta.begin_episode = value;
            meta.total_episode = 1;
            // 紧随 EPISODE 标记词的数字属于显式声明集号，不应被视为启发式猜测。
            state.bare_digit_episode = false;
            state.last_token_type = "episode".to_string();
            state.continue_flag = false;
            state.stop_name_flag = true;
            meta.media_type = MEDIA_TYPE_TV.to_string();
        }
    } else if token.eq_ignore_ascii_case("EPISODE") {
        state.last_token_type = "EPISODE".to_string();
    }
}

/// 规范化片源组合词序：保证 UHD 位于 BluRay 之前、REMUX 位于 BluRay 之后（统一 UHD BluRay REMUX）。
fn normalize_resource_sources(sources: &mut Vec<String>) {
    if let (Some(uhd_pos), Some(bluray_pos)) = (
        sources.iter().position(|s| s == "UHD"),
        sources.iter().position(|s| s == "BluRay"),
    ) {
        if uhd_pos > bluray_pos {
            let item = sources.remove(uhd_pos);
            sources.insert(bluray_pos, item);
        }
    }
    if let (Some(remux_pos), Some(bluray_pos)) = (
        sources.iter().position(|s| s == "REMUX"),
        sources.iter().position(|s| s == "BluRay"),
    ) {
        if remux_pos < bluray_pos {
            let item = sources.remove(remux_pos);
            let new_bluray_pos = sources
                .iter()
                .position(|s| s == "BluRay")
                .unwrap_or(sources.len().saturating_sub(1));
            sources.insert(new_bluray_pos + 1, item);
        }
    }
}

/// 按出现顺序追加片源标记并忽略重复项。
fn append_resource_source(state: &mut VideoState, source: &str) {
    let source_name = match source.to_uppercase().as_str() {
        "BLURAY" => "BluRay",
        "HDTV" => "HDTV",
        "UHDTV" => "UHDTV",
        "HDDVD" => "HDDVD",
        "WEBRIP" => "WEBRip",
        "DVDRIP" => "DVDRip",
        "BDRIP" => "BDRIP",
        "BLU" => "BLU",
        "WEB" => "WEB",
        "BD" => "BD",
        "HDRIP" => "HDRip",
        "REMUX" => "REMUX",
        "UHD" => "UHD",
        "WEBDL" | "WEB-DL" => "WEB-DL",
        _ => source,
    };
    if !state
        .source
        .iter()
        .any(|item| item.eq_ignore_ascii_case(source_name))
    {
        state.source.push(source_name.to_string());
    }
}

/// 将拆分的片源前缀替换为完整规范名称。
fn replace_last_resource_source(state: &mut VideoState, source: &str, replacement: &str) {
    if state
        .source
        .last()
        .map(|item| item.eq_ignore_ascii_case(source))
        .unwrap_or(false)
    {
        state.source.pop();
    }
    append_resource_source(state, replacement);
}

/// 识别片源和特效。
fn init_resource_type(meta: &mut MetaResult, state: &mut VideoState, token: &str) {
    if meta_name(meta).is_none() {
        return;
    }
    let upper = token.to_uppercase();
    if upper == "DL" && state.last_token_type == "source" && state.last_token == "WEB" {
        replace_last_resource_source(state, "WEB", "WEB-DL");
        state.continue_flag = false;
        return;
    }
    if upper == "RAY" && state.last_token_type == "source" && state.last_token == "BLU" {
        replace_last_resource_source(state, "BLU", "BluRay");
        state.continue_flag = false;
        return;
    }
    if upper == "WEBDL" {
        append_resource_source(state, "WEB-DL");
        state.continue_flag = false;
        return;
    }
    if matches!(upper.as_str(), "DVHDR10+" | "DVHDR10P" | "DVHDR10PLUS") {
        // 先入 DV 再入 HDR10+，经末尾 reverse() 后输出 "HDR10+ DV"，与空格写法 "DV HDR10+" 一致。
        for item in ["DV", "HDR10+"] {
            if !state
                .effect
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(item))
            {
                state.effect.push(item.to_string());
            }
        }
        state.last_token_type = "effect".to_string();
        state.last_token = "HDR10+".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        return;
    }
    if matches!(upper.as_str(), "2D+3D" | "3D+2D") {
        if !state
            .effect
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case("3D"))
        {
            state.effect.push("3D".to_string());
        }
        state.last_token_type = "effect".to_string();
        state.last_token = "3D".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        return;
    }
    if upper == "VISION" && state.last_token_type == "effect" && state.last_token == "DOLBY" {
        if state
            .effect
            .last()
            .is_some_and(|item| item.eq_ignore_ascii_case("DOLBY"))
        {
            state.effect.pop();
        }
        if !state
            .effect
            .iter()
            .any(|item| item.eq_ignore_ascii_case("Dolby Vision"))
        {
            state.effect.push("Dolby Vision".to_string());
        }
        state.last_token = "DOLBY VISION".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        return;
    }
    if upper == "VIVID" && state.last_token_type == "effect" && state.last_token == "HDR" {
        if state
            .effect
            .last()
            .is_some_and(|item| item.eq_ignore_ascii_case("HDR"))
        {
            state.effect.pop();
        }
        if !state
            .effect
            .iter()
            .any(|item| item.eq_ignore_ascii_case("HDRVivid"))
        {
            state.effect.push("HDRVivid".to_string());
        }
        state.last_token = "HDRVIVID".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        return;
    }
    if let Some(cap) = SOURCE_PATTERN.captures(token) {
        state.last_token_type = "source".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        if let Some(source) = cap.get(1).map(|item| item.as_str()) {
            append_resource_source(state, source);
            state.last_token = source.to_uppercase();
        }
    } else if let Some(cap) = EFFECT_PATTERN.captures(token) {
        state.last_token_type = "effect".to_string();
        state.continue_flag = false;
        state.stop_name_flag = true;
        if let Some(raw_effect) = cap.get(1).map(|item| item.as_str()) {
            let effect = if raw_effect.eq_ignore_ascii_case("DOLBYVISION") {
                "Dolby Vision".to_string()
            } else if raw_effect.eq_ignore_ascii_case("HDRVIVID") {
                "HDRVivid".to_string()
            } else {
                raw_effect.to_string()
            };
            if !state
                .effect
                .iter()
                .any(|item| item.eq_ignore_ascii_case(&effect))
            {
                state.effect.push(effect.clone());
            }
            state.last_token = effect.to_uppercase();
        }
    }
}

/// 校验单个流媒体平台候选词，避免普通英文词（It/Free/Play）或音频词（MA 5.1）误匹配。
fn is_valid_single_platform_token(
    token: &str,
    prev_token: Option<&str>,
    next_token: Option<&str>,
) -> bool {
    let upper = token.to_ascii_uppercase();
    if upper == "IT" && token != "iT" {
        return false;
    }
    if matches!(
        upper.as_str(),
        "AS" | "MA"
            | "CC"
            | "SE"
            | "AO"
            | "FREE"
            | "PLAY"
            | "NOW"
            | "LIFE"
            | "FOOD"
            | "STAN"
            | "TEN"
    ) && token != upper
    {
        return false;
    }
    if upper == "MA" {
        if prev_token.is_some_and(|prev| {
            matches!(prev.to_ascii_uppercase().as_str(), "HD" | "DTS" | "DTSHD")
        }) {
            return false;
        }
        if next_token
            .is_some_and(|next| !next.is_empty() && next.chars().all(|ch| ch.is_ascii_digit()))
        {
            return false;
        }
    }
    true
}

/// 识别流媒体平台（仅在进入元数据区且紧邻 WEB-DL/WEBRip 之前触发）。
fn init_web_source(
    meta: &mut MetaResult,
    state: &mut VideoState,
    token: &str,
    tokens: &mut TokenCursor,
    streaming_platforms: &HashMap<String, String>,
) {
    if meta_name(meta).is_none() || meta.web_source.is_some() {
        return;
    }
    if !state.stop_name_flag
        && meta.year.is_none()
        && meta.resource_pix.is_none()
        && meta.resource_type.is_none()
        && state.source.is_empty()
        && meta.begin_season.is_none()
        && meta.begin_episode.is_none()
    {
        return;
    }

    let current_idx = tokens.index.saturating_sub(1);
    let prev_token = tokens.prev();
    let next_token = tokens.cur();
    let is_followed_by_web = |after_idx: usize| -> bool {
        tokens.tokens.get(after_idx).is_some_and(|item| {
            matches!(
                item.to_ascii_uppercase().as_str(),
                "WEB" | "WEBDL" | "WEBRIP"
            )
        })
    };

    if is_valid_single_platform_token(token, prev_token.as_deref(), next_token.as_deref())
        && is_followed_by_web(current_idx + 1)
    {
        if let Some(name) = streaming_platforms.get(&token.to_uppercase()) {
            meta.web_source = Some(name.clone());
            state.continue_flag = false;
            return;
        }
    }

    for (adjacent, is_next) in [(prev_token, false), (next_token, true)] {
        let Some(adjacent) = adjacent else {
            continue;
        };
        let after_idx = if is_next {
            current_idx + 2
        } else {
            current_idx + 1
        };
        if !is_followed_by_web(after_idx) {
            continue;
        }
        for separator in [" ", "-"] {
            let combined = if is_next {
                format!("{token}{separator}{adjacent}")
            } else {
                format!("{adjacent}{separator}{token}")
            };
            if let Some(name) = streaming_platforms.get(&combined.to_uppercase()) {
                meta.web_source = Some(name.clone());
                if is_next {
                    tokens.get_next();
                }
                state.continue_flag = false;
                return;
            }
        }
    }
}

/// 识别视频编码。
fn init_video_encode(
    meta: &mut MetaResult,
    state: &mut VideoState,
    token: &str,
    tokens: &TokenCursor,
) {
    if meta_name(meta).is_none()
        || (meta.year.is_none()
            && meta.resource_pix.is_none()
            && meta.resource_type.is_none()
            && meta.begin_season.is_none()
            && meta.begin_episode.is_none())
    {
        return;
    }
    if let Some(cap) = VIDEO_ENCODE_PATTERN.captures(token) {
        state.continue_flag = false;
        state.stop_name_flag = true;
        state.last_token_type = "videoencode".to_string();
        if meta.video_encode.is_none() {
            let value = cap
                .get(2)
                .map(|item| item.as_str().to_uppercase())
                .or_else(|| cap.get(3).map(|item| item.as_str().to_lowercase()))
                .or_else(|| cap.get(1).map(|item| item.as_str().to_uppercase()));
            meta.video_encode = value;
            state.last_token = meta.video_encode.clone().unwrap_or_default();
        } else if meta.video_encode.as_deref() == Some("10bit") {
            let value = cap
                .get(2)
                .map(|item| item.as_str().to_uppercase())
                .or_else(|| cap.get(3).map(|item| item.as_str().to_lowercase()))
                .or_else(|| cap.get(1).map(|item| item.as_str().to_uppercase()));
            if let Some(value) = value {
                meta.video_encode = Some(format!("{value} 10bit"));
                state.last_token = value;
            }
        }
    } else if ["H", "X"].contains(&token.to_uppercase().as_str())
        && tokens
            .cur()
            .as_deref()
            .is_some_and(|next| matches!(next, "264" | "265"))
    {
        state.continue_flag = false;
        state.stop_name_flag = true;
        state.last_token_type = "videoencode".to_string();
        state.last_token = if token.eq_ignore_ascii_case("H") {
            token.to_uppercase()
        } else {
            token.to_lowercase()
        };
    } else if state.last_token_type == "videoencode"
        && ((["264", "265"].contains(&token)
            && (state.last_token.eq_ignore_ascii_case("H")
                || state.last_token.eq_ignore_ascii_case("X")))
            || (token.chars().all(|ch| ch.is_ascii_digit())
                && ["VC", "MPEG"].contains(&state.last_token.as_str())))
    {
        let codec = format!("{}{}", state.last_token, token);
        meta.video_encode = Some(if meta.video_encode.as_deref() == Some("10bit") {
            format!("{codec} 10bit")
        } else {
            codec.clone()
        });
        state.continue_flag = false;
        state.last_token = codec;
    } else if token.eq_ignore_ascii_case("10BIT") {
        state.last_token_type = "videoencode".to_string();
        meta.video_encode = Some(if let Some(existing) = meta.video_encode.as_ref() {
            if existing.to_ascii_lowercase().contains("10bit") {
                existing.clone()
            } else {
                format!("{existing} 10bit")
            }
        } else {
            "10bit".to_string()
        });
    }
}

/// 识别视频位深。
fn init_video_bit(meta: &mut MetaResult, state: &mut VideoState, token: &str) {
    if meta_name(meta).is_none()
        || (meta.year.is_none()
            && meta.resource_pix.is_none()
            && meta.resource_type.is_none()
            && meta.begin_season.is_none()
            && meta.begin_episode.is_none())
    {
        return;
    }
    if let Some(bit) = extract_video_bit(token) {
        state.continue_flag = false;
        state.stop_name_flag = true;
        state.last_token_type = "videobit".to_string();
        if meta.video_bit.is_none() {
            meta.video_bit = Some(bit);
        }
    }
}

/// 识别音频编码。
fn init_audio_encode(meta: &mut MetaResult, state: &mut VideoState, token: &str) {
    if meta_name(meta).is_none()
        || (meta.year.is_none()
            && meta.resource_pix.is_none()
            && meta.resource_type.is_none()
            && meta.begin_season.is_none()
            && meta.begin_episode.is_none())
    {
        return;
    }
    if let Some(cap) = AUDIO_ENCODE_PATTERN.captures(token) {
        state.continue_flag = false;
        state.stop_name_flag = true;
        state.last_token_type = "audioencode".to_string();
        state.last_token = cap
            .get(1)
            .map(|item| item.as_str().to_uppercase())
            .unwrap_or_default();
        if meta.audio_encode.is_none() {
            meta.audio_encode = cap.get(1).map(|item| item.as_str().to_string());
        } else if meta.audio_encode.as_ref().map(|item| item.to_uppercase())
            == Some("DTS".to_string())
        {
            meta.audio_encode = Some(format!(
                "{}-{}",
                meta.audio_encode.clone().unwrap_or_default(),
                cap.get(1).unwrap().as_str()
            ));
        } else {
            meta.audio_encode = Some(format!(
                "{} {}",
                meta.audio_encode.clone().unwrap_or_default(),
                cap.get(1).unwrap().as_str()
            ));
        }
    } else if token.eq_ignore_ascii_case("X")
        && state.last_token_type == "audioencode"
        && meta
            .audio_encode
            .as_deref()
            .is_some_and(|audio| audio.eq_ignore_ascii_case("DTS"))
    {
        state.continue_flag = false;
        state.stop_name_flag = true;
        meta.audio_encode = Some(format!(
            "{}-{}",
            meta.audio_encode.as_deref().unwrap_or("DTS"),
            token.to_uppercase()
        ));
        state.last_token = "DTS-X".to_string();
    } else if token.chars().all(|ch| ch.is_ascii_digit()) && state.last_token_type == "audioencode"
    {
        if let Some(audio) = meta.audio_encode.clone() {
            meta.audio_encode = Some(if state.last_token.chars().all(|ch| ch.is_ascii_digit()) {
                format!("{audio}.{token}")
            } else if !state.last_token.ends_with("AC3")
                && !state.last_token.ends_with("MP2")
                && !state.last_token.ends_with("MP3")
                && audio
                    .chars()
                    .last()
                    .map(|ch| ch.is_ascii_digit())
                    .unwrap_or(false)
            {
                let (prefix, suffix) = audio.split_at(audio.len() - 1);
                format!("{prefix} {suffix}.{token}")
            } else {
                format!("{audio} {token}")
            });
        }
        state.last_token = token.to_string();
    } else if token == "7³" && state.last_token_type == "audioencode" {
        if let Some(audio) = meta.audio_encode.clone() {
            meta.audio_encode = Some(format!("{audio} {token}"));
        }
        state.last_token = token.to_string();
    }
}

/// 从整段标题中提取独立声道数，补齐 Anime 分支的 5.1/7.1 音频识别。
fn extract_channel_audio(title: &str) -> Option<String> {
    CHANNEL_AUDIO_RE
        .captures(title)
        .and_then(|cap| cap.name("channel").map(|item| item.as_str().to_string()))
}

/// 从 TV xx 片段提取动漫集号，避免分辨率数字被 anitomy 当作集号。
fn tv_episode_hint(title: &str) -> Option<i64> {
    TV_EPISODE_HINT_RE
        .captures(title)
        .and_then(|cap| cap.get(1))
        .and_then(|item| item.as_str().parse::<i64>().ok())
}

/// 从 TV xx-yy 片段提取动漫集范围。
fn tv_episode_range_hint(title: &str) -> Option<(i64, i64)> {
    TV_EPISODE_RANGE_HINT_RE.captures(title).and_then(|cap| {
        let begin = cap.get(1)?.as_str().parse::<i64>().ok()?;
        let end = cap.get(2)?.as_str().parse::<i64>().ok()?;
        (end >= begin).then_some((begin, end))
    })
}

/// 识别帧率。
fn init_fps(meta: &mut MetaResult, state: &mut VideoState, token: &str) {
    if meta_name(meta).is_none() {
        return;
    }
    if let Some(cap) = FPS_PATTERN.captures(token) {
        state.continue_flag = false;
        state.stop_name_flag = true;
        state.last_token_type = "fps".to_string();
        if let Some(value) = cap
            .get(1)
            .and_then(|item| item.as_str().parse::<i64>().ok())
        {
            meta.fps = Some(value);
            state.last_token = format!("{value}FPS");
        }
    }
}

/// 在自定义识别词改写标题前快速提取原季号，用于判断副标题季描述是否本就对应原标题。
fn extract_quick_title_season(title: &str) -> Option<i64> {
    for token in TOKEN_SPLIT_RE
        .split(title)
        .filter(|item| !item.is_empty())
        .flat_map(split_dot_token)
    {
        if let Some(cap) = SEASON_PATTERN.captures(&token) {
            if let Some(season) = (1..=3).find_map(|index| {
                cap.get(index)
                    .and_then(|item| item.as_str().parse::<i64>().ok())
            }) {
                return Some(season);
            }
        }
    }
    let padded = format!(" {title} ");
    SUBTITLE_SEASON_RE
        .captures(&padded)
        .and_then(|cap| cap.get(1))
        .and_then(|item| cn_number_to_i64(item.as_str()))
}

/// 判断副标题别名片段中的「第N期」是否代表番剧季号而非综艺单期集数。
fn is_japanese_season_period(
    alias_text: &str,
    period_begin: Option<i64>,
    header_seasons: Option<&std::collections::HashSet<i64>>,
) -> bool {
    let Some(begin) = period_begin else {
        return false;
    };
    if !(0..=100).contains(&begin) {
        return false;
    }
    if JAPANESE_KANA_RE.is_match(alias_text) {
        return true;
    }
    if header_seasons.is_some_and(|seasons| seasons.contains(&begin))
        && !SUBTITLE_SEASON_RE.is_match(alias_text)
    {
        return true;
    }
    false
}

/// 判断同一副标题平行片段组内是否包含明确集/话/幕或显式集数范围（排除仅含「期」的片段）。
fn header_has_explicit_episode_without_period(aliases: &[&str]) -> bool {
    for alias in aliases {
        let padded = format!(" {alias} ");
        for cap in SUBTITLE_EPISODE_RE.captures_iter(&padded) {
            if cap.get(3).is_some_and(|m| m.as_str() != "期") {
                return true;
            }
        }
        if TITLE_EPISODE_RE.is_match(&padded)
            || SUBTITLE_EPISODE_RANGE_FIN_RE.is_match(&padded)
            || SUBTITLE_BRACKET_EPISODE_RANGE_RE.is_match(&padded)
        {
            return true;
        }
    }
    false
}

/// 只读取副标题中的资源信息，剧情、计划和关联资源不参与季集识别。
fn init_description(meta: &mut MetaResult, description: &str, guard: SubtitleSeasonGuard) {
    for section in description.split(['|', '｜', '\n']) {
        let header = DESCRIPTION_INFO_RE
            .split(section)
            .next()
            .unwrap_or_default();
        let valid_aliases = header
            .split('/')
            .filter(|alias| !DESCRIPTION_NOISE_RE.is_match(alias))
            .collect::<Vec<_>>();
        let mut header_seasons = std::collections::HashSet::new();
        for alias in &valid_aliases {
            let padded = format!(" {alias} ");
            if let Some(cap) = SUBTITLE_SEASON_RE.captures(&padded) {
                if let Some(season_num) = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str())) {
                    if (0..=100).contains(&season_num) {
                        header_seasons.insert(season_num);
                    }
                }
            }
        }
        let defer_period_episode =
            valid_aliases.len() > 1 && header_has_explicit_episode_without_period(&valid_aliases);
        for alias in valid_aliases {
            init_subtitle(
                meta,
                alias,
                guard,
                Some(&header_seasons),
                defer_period_episode,
            );
        }
    }
}

/// 副标题只能补充缺失字段，不能把标题的单集扩展为整季范围。
fn init_subtitle(
    meta: &mut MetaResult,
    title_text: &str,
    guard: SubtitleSeasonGuard,
    header_seasons: Option<&std::collections::HashSet<i64>>,
    defer_period_episode: bool,
) {
    if title_text.is_empty() {
        return;
    }
    let title_text = format!(" {title_text} ");
    if let Some(cap) = SUBTITLE_SEASON_RE.captures(&title_text) {
        let begin = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str()));
        let end = cap.get(2).and_then(|m| cn_number_to_i64(m.as_str()));
        let Some(begin) = begin else { return };
        if !(0..=100).contains(&begin) || end.is_some_and(|end| end < begin || end > 100) {
            return;
        }
        // 指向其他季度的说明不能给当前季补集号；自定义识别词已偏移副标题或改写原同季季号时保留补集能力。
        if meta.begin_season.is_some_and(|season| {
            season != begin && !guard.offset_applied && guard.origin_season != Some(begin)
        }) {
            return;
        }
        if meta.begin_season.is_none() {
            meta.begin_season = Some(begin);
            meta.end_season = end;
            meta.total_season = end.map_or(1, |end| end - begin + 1);
            meta.media_type = MEDIA_TYPE_TV.to_string();
            meta.subtitle_flag = true;
        }
    } else if let Some(cap) = SUBTITLE_JP_SEASON_PERIOD_RE.captures(&title_text) {
        let jp_begin = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str()));
        let jp_end = cap.get(2).and_then(|m| cn_number_to_i64(m.as_str()));
        if is_japanese_season_period(&title_text, jp_begin, header_seasons) {
            let Some(begin) = jp_begin else { return };
            if jp_end.is_some_and(|end| end < begin || end > 100) {
                return;
            }
            if meta.begin_season.is_some_and(|season| {
                season != begin && !guard.offset_applied && guard.origin_season != Some(begin)
            }) {
                return;
            }
            if meta.begin_season.is_none() {
                meta.begin_season = Some(begin);
                meta.end_season = jp_end;
                meta.total_season = jp_end.map_or(1, |end| end - begin + 1);
                meta.media_type = MEDIA_TYPE_TV.to_string();
                meta.subtitle_flag = true;
            }
        } else if let Some(cap) = SUBTITLE_SEASON_ALL_RE.captures(&title_text) {
            if let Some(total) = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str())) {
                if (1..=100).contains(&total)
                    && meta.begin_season.is_none()
                    && meta.begin_episode.is_none()
                {
                    meta.begin_season = Some(1);
                    meta.end_season = Some(total);
                    meta.total_season = total;
                    meta.media_type = MEDIA_TYPE_TV.to_string();
                    meta.subtitle_flag = true;
                }
            }
        }
    } else if let Some(cap) = SUBTITLE_SEASON_ALL_RE.captures(&title_text) {
        if let Some(total) = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str())) {
            if (1..=100).contains(&total)
                && meta.begin_season.is_none()
                && meta.begin_episode.is_none()
            {
                meta.begin_season = Some(1);
                meta.end_season = Some(total);
                meta.total_season = total;
                meta.media_type = MEDIA_TYPE_TV.to_string();
                meta.subtitle_flag = true;
            }
        }
    } else if SUBTITLE_FINAL_SEASON_RE.is_match(&title_text)
        && meta.media_type == MEDIA_TYPE_UNKNOWN
    {
        meta.media_type = MEDIA_TYPE_TV.to_string();
        meta.subtitle_flag = true;
    }
    if meta.part.is_none() {
        if let Some(cap) = CN_EPISODE_PART_RE.captures(&title_text) {
            let part_char = cap
                .name("br")
                .or_else(|| cap.name("bare"))
                .map(|m| m.as_str());
            meta.part = match part_char {
                Some("上") => Some("Part1".to_string()),
                Some("中") => Some("PartB".to_string()),
                Some("下") => Some("Part2".to_string()),
                _ => None,
            };
        }
    }
    if meta.begin_episode.is_some() || meta.total_episode > 0 {
        return;
    }

    // 明确的“集/话”优先于日文别名中的“第2期”；同类标记按出现顺序取值。
    let has_all_episodes = SUBTITLE_EPISODE_ALL_RE.is_match(&title_text);
    let mut candidates = Vec::new();
    for cap in SUBTITLE_EPISODE_RE.captures_iter(&title_text) {
        let Some(full_match) = cap.get(0) else {
            continue;
        };
        let begin = cap.get(1).and_then(|m| cn_number_to_i64(m.as_str()));
        let end = cap.get(2).and_then(|m| cn_number_to_i64(m.as_str()));
        if let Some(begin) = begin {
            if !(0..10000).contains(&begin)
                || end.is_some_and(|end| begin < 1 || end < begin || end >= 10000)
            {
                continue;
            }
            let unit = cap.get(3).map(|m| m.as_str()).unwrap_or_default();
            // 电影系列中文译名「星球大战第四集：新希望」不转 TV：主标题无季集且「第」紧贴汉字、「集」后接冒号。
            if end.is_none()
                && unit == "集"
                && meta.begin_season.is_none()
                && meta.begin_episode.is_none()
                && meta.media_type != MEDIA_TYPE_TV
                && full_match.as_str().starts_with('第')
                && title_text[..full_match.start()]
                    .chars()
                    .next_back()
                    .is_some_and(is_chinese_char)
                && title_text[full_match.end()..]
                    .trim_start()
                    .starts_with([':', '：'])
            {
                continue;
            }
            // 全季包副标题已含「全N期/集」时，忽略 *第25集为1080p* 等星号备注中的单集说明。
            if has_all_episodes
                && is_inside_asterisk_note(&title_text, full_match.start(), full_match.end())
            {
                continue;
            }
            let is_period = unit == "期";
            if is_period {
                if defer_period_episode {
                    continue;
                }
                if end.is_none()
                    && is_japanese_season_period(&title_text, Some(begin), header_seasons)
                {
                    continue;
                }
            }
            let priority = i32::from(is_period);
            candidates.push((
                priority,
                full_match.start(),
                Some(begin),
                end,
                end.map_or(1, |end| end - begin + 1),
            ));
        }
    }
    for cap in TITLE_EPISODE_RE.captures_iter(&title_text) {
        if let Some(begin) = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok()) {
            candidates.push((0, cap.get(0).unwrap().start(), Some(begin), None, 1));
        }
    }
    for cap in SUBTITLE_EPISODE_RANGE_FIN_RE.captures_iter(&title_text) {
        if cap
            .get(0)
            .is_some_and(|m| SUBTITLE_VOLUME_PREFIX_RE.is_match(&title_text[..m.start()]))
        {
            continue;
        }
        let begin = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
        let end = cap.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
        if let (Some(begin), Some(end)) = (begin, end) {
            if begin >= 1 && end >= begin && end < 10000 && !(begin >= 1900 && end <= 2155) {
                candidates.push((
                    0,
                    cap.get(0).unwrap().start(),
                    Some(begin),
                    Some(end),
                    end - begin + 1,
                ));
            }
        }
    }
    for cap in SUBTITLE_BRACKET_EPISODE_RANGE_RE.captures_iter(&title_text) {
        if cap
            .get(0)
            .is_some_and(|m| SUBTITLE_VOLUME_PREFIX_RE.is_match(&title_text[..m.start()]))
        {
            continue;
        }
        let begin = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
        let end = cap.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
        if let (Some(begin), Some(end)) = (begin, end) {
            if begin >= 1 && end > begin && end < 10000 && !(begin >= 1900 && end <= 2155) {
                candidates.push((
                    0,
                    cap.get(0).unwrap().start(),
                    Some(begin),
                    Some(end),
                    end - begin + 1,
                ));
            }
        }
    }
    for cap in SUBTITLE_EPISODE_ALL_RE.captures_iter(&title_text) {
        if let Some(total) = cap
            .get(1)
            .or_else(|| cap.get(2))
            .and_then(|m| cn_number_to_i64(m.as_str()))
        {
            if (1..10000).contains(&total) {
                candidates.push((2, cap.get(0).unwrap().start(), None, None, total));
            }
        }
    }
    if let Some((_, _, begin, end, total)) =
        candidates.into_iter().min_by_key(|item| (item.0, item.1))
    {
        meta.begin_episode = begin;
        meta.end_episode = end;
        meta.total_episode = total;
        meta.media_type = MEDIA_TYPE_TV.to_string();
        meta.subtitle_flag = true;
    }
}

/// 判断位置 `[start, end)` 是否位于副标题的 `*...*` 或 `※...※` 备注片段内。
fn is_inside_asterisk_note(text: &str, start: usize, end: usize) -> bool {
    let before = &text[..start];
    let after = &text[end..];
    for marker in ['*', '※'] {
        let open_count = before.chars().filter(|&ch| ch == marker).count();
        if open_count % 2 == 1 && after.contains(marker) {
            return true;
        }
    }
    false
}

/// DIY 必须是独立的肯定标记，不能把“非 DIY”或简介中的词当成原盘属性。
fn has_diy_description(description: &str) -> bool {
    let header = DESCRIPTION_INFO_RE
        .split(description)
        .next()
        .unwrap_or_default();
    DIY_RE.find(header).is_some()
        && DIY_RE.captures_iter(header).any(|cap| {
            let found = cap.get(0).unwrap();
            !DIY_NEGATION_RE.is_match(&header[..found.start()])
        })
}

/// 特效词确定性规范排序键（HDR/色域 < 杜比视界 < 3D < HQ/修订），确保二次整理幂等收敛不倒序震荡。
fn effect_sort_key(effect: &str) -> (u8, String) {
    let upper = effect.to_ascii_uppercase();
    let rank =
        if upper.starts_with("HDR") || matches!(upper.as_str(), "HLG" | "SDR" | "EDR" | "VIVID") {
            0
        } else if matches!(upper.as_str(), "DV" | "DOVI" | "DOLBY VISION" | "DOLBY") {
            1
        } else if matches!(upper.as_str(), "3D" | "2D+3D" | "3D+2D") {
            2
        } else {
            3
        };
    (rank, upper)
}

/// 恢复紧跟在片名后、方括号集号前的片名数字（如 `Mob Psycho 100 [01][1080p]`）。
fn restore_trailing_number_before_bracket_ep(
    anime_name: &str,
    original_title: &str,
) -> Option<(String, i64)> {
    let trimmed = anime_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let escaped = regex::escape(trimmed);
    let pattern =
        format!(r"(?i){escaped}\s+([1-9]\d{{0,2}})\s*[\[【]\s*(\d{{1,4}})(?:v\d+)?\s*[\]】]");
    let re = Regex::new(&pattern).ok()?;
    let cap = re.captures(original_title)?;
    let title_num = cap.get(1)?.as_str();
    let ep_num = cap.get(2)?.as_str().parse::<i64>().ok()?;
    if (1900..=2099).contains(&ep_num) {
        return None;
    }
    Some((format!("{trimmed} {title_num}"), ep_num))
}

/// 规范化普通影视名称。
fn fix_video_name(meta: &mut MetaResult, name: Option<String>) -> Option<String> {
    let name = name?;
    let name = NAME_NOSTRING_PATTERN.replace_all(&name, "");
    let name = SPACE_RE.replace_all(name.trim(), " ").to_string();
    if name.is_empty() {
        return None;
    }
    if name.chars().all(|ch| ch.is_ascii_digit())
        && name
            .parse::<i64>()
            .ok()
            .filter(|value| *value < 1800)
            .is_some()
        && meta.year.is_none()
        && meta.begin_season.is_none()
        && meta.resource_pix.is_none()
        && meta.resource_type.is_none()
        && meta.audio_encode.is_none()
        && meta.video_encode.is_none()
    {
        let episode = name.parse::<i64>().ok();
        if meta.begin_episode.is_none() {
            meta.begin_episode = episode;
            return None;
        }
        if episode
            .map(|value| is_in_episode(meta, value))
            .unwrap_or(false)
            && meta.begin_season.is_none()
        {
            return None;
        }
    }
    Some(name)
}

/// 判断某集是否落在当前元信息集范围内。
fn is_in_episode(meta: &MetaResult, episode: i64) -> bool {
    if let Some(end) = meta.end_episode {
        meta.begin_episode
            .map(|begin| begin <= episode && episode <= end)
            .unwrap_or(false)
    } else {
        meta.begin_episode == Some(episode)
    }
}

/// 从描述里提取中文标题，跳过 `[连载]`/`韩综`/`金鹰纪实` 等前置分类与频道标签。
fn get_title_from_description(description: &str) -> Option<String> {
    for raw in DESCRIPTION_SPLIT_RE.split(description) {
        let value = raw.trim();
        if value.is_empty() {
            continue;
        }
        let inner = value.trim_matches(['[', ']', '【', '】', '(', ')', '（', '）']);
        if inner.is_empty()
            || super::anime_titles::is_label(inner)
            || DESCRIPTION_TITLE_PREFIX_NOISE_RE.is_match(inner)
        {
            continue;
        }
        if is_chinese(value)
            && !AUXILIARY_CN_STEM_FULLMATCH_RE.is_match(value)
            && !SEASON_EPISODE_CN_RE.is_match(value)
            && !SUBTITLE_EPISODE_ALL_RE.is_match(value)
            && !DESCRIPTION_INFO_RE.is_match(value)
            && !DESCRIPTION_NOISE_RE.is_match(value)
        {
            return Some(value.to_string());
        }
        return None;
    }
    None
}

/// 判断英文名是否为逐音节拼音：禁止丢弃数字词，且每个空白分词必须严格为单个标准拼音音节（不拆英文实词）。
fn is_pinyin_like(name: &str) -> bool {
    let mut count = 0usize;
    for word in name.split_whitespace() {
        count += 1;
        if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_alphabetic()) {
            return false;
        }
        if !is_valid_syllable(&word.to_ascii_lowercase()) {
            return false;
        }
    }
    count > 0
}

/// 动漫标题预处理，移植原 MetaAnime 的清洗规则。
fn prepare_anime_title(title: &str) -> String {
    if title.is_empty() {
        return title.to_string();
    }
    let mut title = title
        .replace('【', "[")
        .replace('】', "]")
        .trim()
        .to_string();
    if let Some(mat) = ANIME_PREPARE_CUT_RE.find(&title) {
        if mat.end() < title.len().saturating_sub(1) {
            title = ANIME_PREPARE_CUT_REPLACE_RE
                .replace_all(&title, "")
                .to_string();
        } else if let Some(index) = title.rfind('[') {
            title = title[..index].to_string();
        }
    }
    if let Some(rest) = title.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let first_item = &rest[..end];
            if !first_item.is_empty() && ANIME_CATEGORY_RE.is_match(first_item) {
                title = ANIME_PREPARE_CATEGORY_PREFIX_RE
                    .replace_all(&title, "")
                    .trim()
                    .to_string();
            }
        }
    }
    title = strip_file_size(&title);
    title = ANIME_PREPARE_TV_RE.replace_all(&title, "[$1").to_string();
    title = ANIME_PREPARE_4K_RE.replace_all(&title, "2160p").to_string();
    let names = title.split(']').collect::<Vec<_>>();
    if names.len() > 1 && !title.contains("- ") {
        let mut titles = Vec::new();
        for mut name in names {
            if name.is_empty() {
                continue;
            }
            let mut left = "";
            if name.starts_with('[') {
                left = "[";
                name = &name[1..];
            }
            if name.contains('/') {
                let parts = name.split('/').collect::<Vec<_>>();
                let picked = parts
                    .last()
                    .filter(|item| !item.trim().is_empty())
                    .unwrap_or(&parts[0])
                    .trim();
                titles.push(format!("{left}{picked}"));
            } else if !name.is_empty() {
                let mut cleaned = name.trim().to_string();
                if is_chinese(&cleaned)
                    && !is_all_chinese(&cleaned)
                    && !is_all_chinese_title(&cleaned)
                    && !ANIME_PREPARE_BRACKET_DIGIT_RE.is_match(&cleaned)
                {
                    cleaned = ANIME_PREPARE_MIXED_CHINESE_RE
                        .replace_all(&cleaned, "")
                        .trim()
                        .to_string();
                    if cleaned.is_empty() || cleaned.chars().all(|ch| ch.is_ascii_digit()) {
                        continue;
                    }
                }
                if cleaned == "[" {
                    titles.push(String::new());
                } else {
                    titles.push(format!("{left}{cleaned}"));
                }
            }
        }
        let mut prepared = titles.join("]");
        // split 会丢弃末尾空项，须恢复闭括号，防止语言标签变成裸片名。
        if title.ends_with(']') {
            prepared.push(']');
        }
        return prepared;
    }
    title
}

/// 保护句首小数片名（如 2.5 Dimensional Seduction）或带横杠纯数字片名（如 86 - Eighty Six）。
fn protect_leading_numeric_anime_title(title: &str) -> (String, Option<String>) {
    for pattern in [&*LEADING_DECIMAL_TITLE_RE, &*LEADING_DASH_NUM_TITLE_RE] {
        if let Some(cap) = pattern.captures(title) {
            if let (Some(full), Some(prefix), Some(num)) =
                (cap.get(0), cap.name("prefix"), cap.name("num"))
            {
                let protected = format!(
                    "{}{}{}",
                    prefix.as_str(),
                    TITLE_NUM_PLACEHOLDER,
                    &title[full.end()..]
                );
                return (protected, Some(num.as_str().to_string()));
            }
        }
    }
    (title.to_string(), None)
}

/// 还原临时替换的句首数字/小数片名占位符（大小写不敏感）。
fn restore_leading_numeric_token(value: &str, num_token: Option<&str>) -> String {
    let Some(num_token) = num_token else {
        return value.to_string();
    };
    let lower_val = value.to_ascii_lowercase();
    let needle = TITLE_NUM_PLACEHOLDER.to_ascii_lowercase();
    if let Some(pos) = lower_val.find(&needle) {
        let mut out = String::with_capacity(value.len());
        out.push_str(&value[..pos]);
        out.push_str(num_token);
        out.push_str(&value[pos + needle.len()..]);
        out
    } else {
        value.to_string()
    }
}

/// 判断候选动漫片名是否有效（排除空串、纯数字、集数区间、字幕/分类/技术标签与已识别发布组）。
fn is_valid_anime_title_candidate(
    candidate: &str,
    origin_release_group: Option<&str>,
    matched_release_group: Option<&str>,
) -> bool {
    let text = candidate.trim();
    if text.is_empty()
        || ["CHS&CHT", "MP4", "GB MP4", "WEB-DL"].contains(&text)
        || text.chars().all(|ch| ch.is_ascii_digit())
        || BRACKET_EPISODE_ONLY_RE.is_match(text)
        || is_likely_subtitle_label(text)
        || is_invalid_anime_release_group(text)
    {
        return false;
    }
    if origin_release_group.is_some_and(|rg| text.eq_ignore_ascii_case(rg)) {
        return false;
    }
    if matched_release_group.is_some_and(|rg| {
        rg.split(['@', '&'])
            .map(str::trim)
            .any(|member| !member.is_empty() && text.eq_ignore_ascii_case(member))
    }) {
        return false;
    }
    true
}

/// 判断原标题中是否存在显式连字符/波浪号集数区间（如 S01E01-E03、S01E01-03）。
fn has_explicit_episode_range(title: &str, begin: i64, end: i64) -> bool {
    for cap in EXPLICIT_EPISODE_RANGE_RE.captures_iter(title) {
        let ep1 = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
        let ep2 = cap.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
        if ep1 == Some(begin) && ep2 == Some(end) {
            return true;
        }
    }
    false
}

/// 判断数字是否为 5.1/7.1/2.0 等声道标记而非集号。
fn is_audio_channel_digit(token: &str, next_token: Option<&str>, original_title: &str) -> bool {
    if !matches!(token, "2" | "5" | "6" | "7") {
        return false;
    }
    let Some(next) = next_token else {
        return false;
    };
    if !matches!(next, "0" | "1") {
        return false;
    }
    let needle = format!("{token}.{next}");
    for (idx, _) in original_title.match_indices(&needle) {
        let prev_ok = idx == 0
            || !original_title[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_digit());
        let after_idx = idx + needle.len();
        let next_ok = after_idx >= original_title.len()
            || !original_title[after_idx..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_digit());
        if prev_ok && next_ok {
            return true;
        }
    }
    false
}

/// 判断数值是否来源于标题中的分辨率标记（如 2160p/1080p）而非真实集号。
fn is_resolution_token_in_title(title: &str, value: i64) -> bool {
    if !RESOLUTION_EPISODE_NUMS.contains(&value) {
        return false;
    }
    let num_str = value.to_string();
    let lower = title.to_ascii_lowercase();
    for suffix in ['p', 'i'] {
        let needle = format!("{num_str}{suffix}");
        for (idx, _) in lower.match_indices(&needle) {
            let prev_ok = idx == 0
                || !lower[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric());
            let after_idx = idx + needle.len();
            let next_ok = after_idx >= lower.len()
                || !lower[after_idx..]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric());
            if prev_ok && next_ok {
                return true;
            }
        }
    }
    false
}

/// 提取标题中所有小数集/总集篇标记的整数部分集合。
fn extract_decimal_episode_ints(title: &str) -> Vec<i64> {
    let mut values = Vec::new();
    for cap in DECIMAL_EPISODE_RE.captures_iter(title) {
        let ep_text = cap
            .name("ep_explicit")
            .or_else(|| cap.name("ep_dash"))
            .or_else(|| cap.name("ep_cn"))
            .map(|m| m.as_str());
        if let Some(num) = ep_text.and_then(|s| s.parse::<i64>().ok()) {
            if !values.contains(&num) {
                values.push(num);
            }
        }
    }
    values
}

/// 剥离小数集标记后，判断标题是否仍存在对应的正片整数集号。
fn has_integer_episode_outside_decimal(title: &str, episode: i64) -> bool {
    let stripped = DECIMAL_EPISODE_RE.replace_all(title, " ");
    let pattern = format!(
        r"(?i)(?:(?<![A-Za-z0-9])(?:S(?:\d{{1,2}}|(?:19|20)\d{{2}}|2100)\s*)?EP?|(?<=[\s])-\s*|(?<=[\[【])|第\s*)0*{episode}(?=$|[\s._\-\]】)）集话話期vV])"
    );
    Regex::new(&pattern)
        .map(|re| re.is_match(&stripped))
        .unwrap_or(false)
}

/// 拦截小数集被截断冒充正片整数集。
fn sanitize_decimal_episode(meta: &mut MetaResult, original_title: &str, decimal_ints: &[i64]) {
    if let Some(begin_ep) = meta.begin_episode {
        if decimal_ints.contains(&begin_ep)
            && meta.end_episode.is_none()
            && !has_integer_episode_outside_decimal(original_title, begin_ep)
        {
            meta.begin_episode = None;
            meta.end_episode = None;
            meta.total_episode = 0;
        }
    }
}

/// 提取方括号集数范围（[1001-1150]、[1-12合集+OVA]）及无括号加号特典合集范围（01-28+SPx11）。
fn extract_bracket_episode_pack(title: &str) -> Option<(i64, i64)> {
    for pattern in [&*BRACKET_EPISODE_PACK_RE, &*PLUS_BONUS_EPISODE_PACK_RE] {
        for cap in pattern.captures_iter(title) {
            let begin_ep = cap.get(1).and_then(|m| m.as_str().parse::<i64>().ok());
            let end_ep = cap.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
            if let (Some(begin_ep), Some(end_ep)) = (begin_ep, end_ep) {
                if begin_ep >= 1
                    && end_ep > begin_ep
                    && end_ep < 10000
                    && !(begin_ep >= 1900 && end_ep <= 2155)
                {
                    return Some((begin_ep, end_ep));
                }
            }
        }
    }
    None
}

/// 判断标题是否为带跨年份区间与三部曲/合集关键词的电影合集。
fn is_movie_year_range_collection(title: &str) -> bool {
    if EXPLICIT_TV_MARKER_RE.is_match(title) || !MOVIE_COLLECTION_WORD_RE.is_match(title) {
        return false;
    }
    for cap in YEAR_RANGE_RE.captures_iter(title) {
        let start_year = cap.get(2).and_then(|m| m.as_str().parse::<i64>().ok());
        let end_year = cap.get(3).and_then(|m| m.as_str().parse::<i64>().ok());
        if let (Some(start), Some(end)) = (start_year, end_year) {
            if (1900..=2099).contains(&start) && start < end && end <= 2099 {
                return true;
            }
        }
    }
    false
}

/// 判断动漫名是否需要二次解析。
fn should_retry_anime_name(name: Option<&str>) -> bool {
    let Some(name) = name else {
        return true;
    };
    ["CHS&CHT", "MP4", "GB MP4", "WEB-DL"].contains(&name) || (name.len() < 5 && !is_chinese(name))
}

/// 判断候选动漫名是否明显是字幕、招募或语言标签。
fn is_likely_subtitle_label(name: &str) -> bool {
    if name.is_empty() {
        return true;
    }
    let trimmed = name.trim();
    SUBTITLE_KEYWORD_RE.is_match(trimmed)
        || ANIME_CATEGORY_LABEL_RE.is_match(trimmed)
        || super::anime_titles::is_label(trimmed)
}

/// 判断发布组字段是否实际更像标题，避免误把真实片名当字幕组排除。
fn is_likely_release_group_title(name: &str) -> bool {
    name.split_whitespace().count() > 1
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch.is_whitespace())
        && name.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// 判断当前动漫名是否命中了发布组或无效短词，需要换一个候选项。
fn should_replace_anime_name(
    name: Option<&str>,
    origin_release_group: Option<&str>,
    matched_release_group: Option<&str>,
) -> bool {
    if should_retry_anime_name(name) {
        return true;
    }
    let Some(name) = name else {
        return true;
    };
    if is_likely_subtitle_label(name) {
        return true;
    }
    [origin_release_group, matched_release_group]
        .into_iter()
        .flatten()
        .any(|release_group| name.eq_ignore_ascii_case(release_group))
}

/// 拆分动漫中英文名。
fn split_anime_name(meta: &mut MetaResult, name: &str, original_title: &str, prepared: &str) {
    let mut name = name.to_string();
    let mut split_flag = true;
    if name.contains('/') {
        let names = name.split('/').collect::<Vec<_>>();
        if is_chinese(names[0]) {
            let cn_name = names[0].trim();
            meta.cn_name = Some(cn_name.to_string());
            if names.len() > 1 {
                let en_name = names[1].trim();
                if should_keep_anime_cn_name(cn_name, en_name, original_title, prepared) {
                    meta.en_name = Some(en_name.to_string());
                } else {
                    meta.cn_name = None;
                    meta.en_name = Some(en_name.to_string());
                }
            }
            split_flag = false;
        } else if names.last().map(|item| is_chinese(item)).unwrap_or(false) {
            let cn_name = names.last().map(|item| item.trim()).unwrap_or_default();
            meta.cn_name = Some(cn_name.to_string());
            if names.len() > 1 {
                let en_name = names[0].trim();
                if should_keep_anime_cn_name(cn_name, en_name, original_title, prepared) {
                    meta.en_name = Some(en_name.to_string());
                } else {
                    meta.cn_name = None;
                    meta.en_name = Some(en_name.to_string());
                }
            }
            split_flag = false;
        } else if let Some(last) = names.last() {
            name = last.to_string();
        }
    }
    if split_flag {
        let mut lastword_type = "";
        let words = name
            .split_whitespace()
            .filter(|w| !w.is_empty())
            .map(|w| w.strip_suffix(']').unwrap_or(w).to_string())
            .collect::<Vec<_>>();
        for (index, word) in words.iter().enumerate() {
            if word.chars().all(|ch| ch.is_ascii_digit()) {
                if index == words.len() - 1
                    && words.len() > 1
                    && word.len() == 4
                    && word
                        .parse::<i64>()
                        .is_ok_and(|val| (1900..=2099).contains(&val))
                    && meta.year.is_none()
                {
                    meta.year = Some(word.clone());
                } else if lastword_type == "cn" {
                    meta.cn_name = Some(format!(
                        "{} {}",
                        meta.cn_name.clone().unwrap_or_default(),
                        word
                    ));
                } else if lastword_type == "en" {
                    meta.en_name = Some(format!(
                        "{} {}",
                        meta.en_name.clone().unwrap_or_default(),
                        word
                    ));
                } else {
                    // 片名首词纯数字（如 91 Days、86 - Eighty Six）按后续词语言归入片名
                    let next_non_digit = words[index + 1..]
                        .iter()
                        .find(|w| !w.chars().all(|ch| ch.is_ascii_digit()) && w.as_str() != "-");
                    if next_non_digit.is_some_and(|w| is_chinese(w)) {
                        meta.cn_name = Some(format!(
                            "{} {}",
                            meta.cn_name.clone().unwrap_or_default(),
                            word
                        ));
                        lastword_type = "cn";
                    } else {
                        meta.en_name = Some(format!(
                            "{} {}",
                            meta.en_name.clone().unwrap_or_default(),
                            word
                        ));
                        lastword_type = "en";
                    }
                }
            } else if is_chinese(word) {
                meta.cn_name = Some(format!(
                    "{} {}",
                    meta.cn_name.clone().unwrap_or_default(),
                    word
                ));
                lastword_type = "cn";
            } else {
                meta.en_name = Some(format!(
                    "{} {}",
                    meta.en_name.clone().unwrap_or_default(),
                    word
                ));
                lastword_type = "en";
            }
        }
    }
    meta.cn_name = meta
        .cn_name
        .as_ref()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    meta.en_name = meta
        .en_name
        .as_ref()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
}

/// 判断斜杠分隔的动漫标题是否应保留中文名。
fn should_keep_anime_cn_name(
    cn_name: &str,
    en_name: &str,
    original_title: &str,
    prepared: &str,
) -> bool {
    let cleaned_cn = clean_anime_cn_name(cn_name);
    !cn_name.is_empty()
        && !en_name.is_empty()
        && !cleaned_cn.is_empty()
        && is_all_chinese_title(&cleaned_cn)
        && en_name.chars().any(|ch| ch.is_ascii_alphabetic())
        && !contains_episode_or_release_label(&cleaned_cn)
        && !prepared_from_bracket_slash_title(original_title, prepared)
}

/// 判断预处理是否已经从方括号斜杠标题中取出了右侧标题。
fn prepared_from_bracket_slash_title(original_title: &str, prepared: &str) -> bool {
    original_title.contains("[")
        && original_title.contains("/")
        && !prepared.contains("/")
        && BRACKET_CONTENT_RE
            .captures_iter(original_title)
            .filter_map(|cap| cap.get(1).map(|item| item.as_str()))
            .any(|content| content.contains('/'))
}

/// 从原始标题恢复斜杠英文片名，弥补 anitomy 会丢掉连字符的行为。
fn restore_anime_slash_en_name(meta: &mut MetaResult, original_title: &str) {
    let Some(candidate) = slash_en_title_from_original(original_title) else {
        return;
    };
    let candidate_key = normalize_ascii_key(&candidate);
    if candidate_key.is_empty() {
        return;
    }
    let Some(en_name) = meta.en_name.as_deref() else {
        return;
    };
    if normalize_ascii_key(en_name) == candidate_key {
        meta.en_name = Some(candidate);
    }
}

/// 从含斜杠的发布名里截取斜杠后的拉丁标题片段。
fn slash_en_title_from_original(original_title: &str) -> Option<String> {
    let rest = original_title.split('/').nth(1)?.trim();
    if rest.is_empty() {
        return None;
    }
    let end = [" - ", " [", "[", "]", "("]
        .iter()
        .filter_map(|pattern| rest.find(pattern))
        .min()
        .unwrap_or(rest.len());
    let candidate = rest[..end].trim();
    if candidate.chars().any(|ch| ch.is_ascii_alphabetic()) {
        Some(candidate.to_string())
    } else {
        None
    }
}

/// 生成用于标题等价判断的 ASCII 键，忽略空格、标点和连字符差异。
fn normalize_ascii_key(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

/// 判断中文标题片段是否只包含中文和常见标题标点。
fn is_all_chinese_title(value: &str) -> bool {
    value.chars().all(|ch| {
        ch.is_whitespace()
            || is_chinese_char(ch)
            || matches!(
                ch,
                '：' | ':' | '！' | '!' | '？' | '?' | '·' | '・' | '《' | '》' | '「' | '」'
            )
    })
}

/// 判断片段是否含季集、字幕、招募等发布标签。
fn contains_episode_or_release_label(value: &str) -> bool {
    SEASON_EPISODE_CN_RE.is_match(value)
        || SUBTITLE_KEYWORD_RE.is_match(value)
        || ANIME_CATEGORY_LABEL_RE.is_match(value)
}

/// 清洗动漫英文名，去掉季集、特典后缀和中文片段等非英文标题噪声。
fn clean_anime_en_name(name: &str) -> String {
    let no_season = ANIME_EN_CN_SEASON_RE.replace_all(name, "").to_string();
    let no_cn = CHINESE_CHARS_RE.replace_all(&no_season, " ").to_string();
    let stripped = ANIME_NAME_NOSTRING_RE
        .replace_all(&no_cn, "")
        .trim()
        .to_string();
    let cleaned = ANIME_TRAILING_EXTRA_RE
        .replace_all(&stripped, "")
        .trim()
        .to_string();
    SPACE_RE.replace_all(&cleaned, " ").trim().to_string()
}

/// 清洗动漫中文名，保留标题主体并剥离季集和特典信息。
fn clean_anime_cn_name(name: &str) -> String {
    let Some(keyword) = keyword_from_cn_name(name) else {
        return String::new();
    };
    let stripped = ANIME_NAME_NOSTRING_RE
        .replace_all(&keyword, "")
        .trim()
        .to_string();
    let cleaned = ANIME_TRAILING_EXTRA_RE
        .replace_all(&stripped, "")
        .trim()
        .to_string();
    SPACE_RE.replace_all(&cleaned, " ").trim().to_string()
}

/// 从中文动漫名里提取搜索关键字。
fn keyword_from_cn_name(name: &str) -> Option<String> {
    let mut content = KEYWORD_MEDIA_PREFIX_RE
        .replace_all(name, "")
        .trim()
        .to_string();
    content = KEYWORD_META_SUFFIX_RE
        .replace_all(&content, "")
        .trim()
        .to_string();
    if content.is_empty() {
        None
    } else {
        Some(SPACE_RE.replace_all(&content, " ").trim().to_string())
    }
}

/// 标准化分辨率。
fn normalize_resource_pix(value: String) -> Option<String> {
    let mut value = value;
    if value.contains('x') || value.contains('X') {
        value = value
            .split(['x', 'X'])
            .next_back()
            .map(|item| format!("{item}p"))
            .unwrap_or_default();
    } else {
        value = value.to_lowercase();
    }
    if value.chars().all(|ch| ch.is_ascii_digit()) {
        value.push('p');
    }
    (!value.is_empty()).then_some(value)
}

/// 初始化动漫帧率。
fn init_anime_fps(meta: &mut MetaResult, original_title: &str) {
    if let Some(value) = FPS_PATTERN
        .captures(original_title)
        .and_then(|cap| cap.get(1))
        .and_then(|item| item.as_str().parse::<i64>().ok())
    {
        meta.fps = Some(value);
    }
}

/// 从 anitomy 结果取第一个字段。
fn first_element(
    elements: &anitomy_pure::elements::Elements,
    category: Category,
) -> Option<String> {
    elements.find(category).map(|item| item.value)
}

/// 从 anitomy 结果取字段数组。
fn all_elements(elements: &anitomy_pure::elements::Elements, category: Category) -> Vec<String> {
    elements
        .find_all(category)
        .unwrap_or_default()
        .into_iter()
        .map(|item| item.value)
        .collect()
}

/// 将多值字段转为起止范围。
fn range_from_values(values: &[String]) -> Option<(i64, i64)> {
    let nums = values
        .iter()
        .filter_map(|value| parse_episode_like_number(value))
        .collect::<Vec<_>>();
    match nums.as_slice() {
        [] => None,
        [one] => Some((*one, *one)),
        many => Some((*many.first().unwrap(), *many.last().unwrap())),
    }
}

/// 解析可能带 v2 后缀的集数。
fn parse_episode_like_number(value: &str) -> Option<i64> {
    let value = EPISODE_VERSION_SUFFIX_RE.replace_all(value, "").to_string();
    value.parse::<i64>().ok()
}

/// 判断无后缀文件名是否仅为小数集或 SP/OVA/OAD/NCOP 特典标识。
fn is_decimal_or_special_file_stem(stem: &str) -> bool {
    let cleaned = stem.trim();
    !cleaned.is_empty()
        && (DECIMAL_ONLY_STEM_RE.is_match(cleaned) || SPECIAL_ONLY_STEM_RE.is_match(cleaned))
}

/// 根据路径辅助文件名规则判断是否应清空文件名标题。
fn should_use_parent_title_for_file_stem(
    stem: &str,
    parent_dir_name: &str,
    file_meta: &MetaResult,
) -> bool {
    if !file_meta.isfile || stem.is_empty() || parent_dir_name.is_empty() {
        return false;
    }
    if file_meta.tmdbid.is_some() || file_meta.doubanid.is_some() || file_meta.media_id.is_some() {
        return false;
    }
    if is_decimal_or_special_file_stem(stem) {
        return true;
    }
    if !PARENT_LATIN_TITLE_RE.is_match(parent_dir_name) {
        return false;
    }
    if !is_all_chinese(stem) || stem.chars().count() > 16 {
        return false;
    }
    if !AUXILIARY_CN_STEM_FULLMATCH_RE.is_match(stem) {
        return false;
    }
    !SEASON_EPISODE_CN_RE.is_match(stem)
}

/// 清空文件标题，让后续父目录合并提供片名。
fn clear_parsed_title_for_parent_merge(meta: &mut MetaResult) {
    meta.cn_name = None;
    meta.en_name = None;
    meta.original_name = None;
}

/// 从动漫标题兜底提取 WEB-DL / WebRip / BDRIP 资源类型。
fn extract_anime_resource_type(title: &str) -> Option<String> {
    let cap = ANIME_RESOURCE_TYPE_RE.captures(title)?;
    let raw = cap.get(1)?.as_str();
    let compact: String = raw
        .chars()
        .filter(|ch| !matches!(ch, ' ' | '.' | '_' | '-'))
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    match compact.as_str() {
        "WEBDL" => Some("WEB-DL".to_string()),
        "WEBRIP" => Some("WebRip".to_string()),
        "BDRIP" => Some("BDRIP".to_string()),
        _ => None,
    }
}

/// 判断动漫兜底提取的制作组名称是否实为技术、分类、状态或字幕标签。
fn is_invalid_anime_release_group(candidate: &str) -> bool {
    let text = candidate.trim();
    if text.is_empty() || text.chars().all(|ch| ch.is_ascii_digit()) {
        return true;
    }
    if ANIME_INVALID_TEAM_CN_RE.is_match(text) || ANIME_INVALID_TEAM_TECH_TOKEN_RE.is_match(text) {
        return true;
    }
    let parts = text
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '/' | '&' | '+' | '_'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    !parts.is_empty()
        && parts.iter().all(|part| {
            part.chars().all(|ch| ch.is_ascii_digit())
                || ANIME_INVALID_TEAM_TECH_TOKEN_RE.is_match(part)
                || ANIME_INVALID_TEAM_CN_RE.is_match(part)
        })
}

/// 若首方括号本身为合法的 <encoder>@<matched_group> 形态，保留完整前缀避免截断悖论。
fn expand_leading_bracket_at_group(title: &str, matched_group: &str) -> Option<String> {
    let candidate = FIRST_BRACKET_RE
        .captures(title.trim())
        .and_then(|cap| cap.get(1))?
        .as_str()
        .trim();
    let (encoder, group) = candidate.split_once('@')?;
    let encoder = encoder.trim();
    let group = group.trim();
    if encoder.is_empty()
        || group.is_empty()
        || encoder.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '@', '&'])
        || encoder.chars().any(char::is_whitespace)
        || encoder.eq_ignore_ascii_case(group)
        || AT_ENCODER_TECH_RE.is_match(encoder)
    {
        return None;
    }
    let group_matches = matched_group
        .split(['@', '&'])
        .map(str::trim)
        .any(|member| !member.is_empty() && member.eq_ignore_ascii_case(group));
    group_matches.then(|| format!("{encoder}@{group}"))
}

/// anitomy-pure 对连续分类方括号可能把第二段识别为发布组；带连接符的首段更接近字幕组命名。
fn preferred_leading_anime_release_group(title: &str) -> Option<String> {
    let candidate = FIRST_BRACKET_RE
        .captures(title)
        .and_then(|captures| captures.get(1))?
        .as_str()
        .trim();
    if !candidate.contains(['-', '@'])
        || !candidate.chars().any(|ch| ch.is_ascii_alphabetic())
        || !candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '@'))
        || super::anime_titles::is_label(candidate)
        || BRACKET_RESOURCE_RE.is_match(candidate)
        || RESOURCES_PIX_PATTERN.is_match(candidate)
        || VIDEO_ENCODE_PATTERN.is_match(candidate)
        || AUDIO_ENCODE_PATTERN.is_match(candidate)
        || SEASON_PATTERN.is_match(candidate)
        || EPISODE_PATTERN.is_match(candidate)
        || extract_video_bit(candidate).is_some()
    {
        return None;
    }
    Some(candidate.to_string())
}

/// 合并父目录元信息。
fn merge_meta(target: &mut MetaResult, source: &MetaResult) {
    if target.media_type == MEDIA_TYPE_UNKNOWN && source.media_type != MEDIA_TYPE_UNKNOWN {
        target.media_type = source.media_type.clone();
    }
    if meta_name(target).is_none() {
        target.cn_name = source.cn_name.clone();
        target.en_name = source.en_name.clone();
    }
    if target.original_name.is_none() {
        target.original_name = source.original_name.clone();
    }
    if target.year.is_none() {
        target.year = source.year.clone();
    }
    if target.media_type == MEDIA_TYPE_TV && target.begin_season.is_none() {
        target.begin_season = source.begin_season;
        target.end_season = source.end_season;
        target.total_season = source.total_season;
    }
    if target.media_type == MEDIA_TYPE_TV && target.begin_episode.is_none() {
        target.begin_episode = source.begin_episode;
        target.end_episode = source.end_episode;
        target.total_episode = source.total_episode;
        target.episode_list = source.episode_list.clone();
    }
    fill_option(&mut target.resource_type, &source.resource_type);
    fill_option(&mut target.resource_pix, &source.resource_pix);
    fill_option(&mut target.resource_team, &source.resource_team);
    fill_option(&mut target.customization, &source.customization);
    fill_option(&mut target.content_variant, &source.content_variant);
    fill_option(&mut target.resource_effect, &source.resource_effect);
    fill_option(&mut target.web_source, &source.web_source);
    fill_option(&mut target.video_encode, &source.video_encode);
    fill_option(&mut target.video_bit, &source.video_bit);
    fill_option(&mut target.audio_encode, &source.audio_encode);
    if target.fps.is_none() {
        target.fps = source.fps;
    }
    fill_option(&mut target.part, &source.part);
    if target.tmdbid.is_none() {
        target.tmdbid = source.tmdbid;
    }
    if target.doubanid.is_none() {
        target.doubanid = source.doubanid.clone();
    }
    // 来源与 ID 是同一个身份，不能从不同目录层级分别补值后拼成无效组合。
    if (target.media_source.is_none() || target.media_id.is_none())
        && source.media_source.is_some()
        && source.media_id.is_some()
    {
        target.media_source = source.media_source;
        target.media_id = source.media_id.clone();
    }
    fill_option(&mut target.episode_group, &source.episode_group);
    for word in &source.apply_words {
        if !target.apply_words.contains(word) {
            target.apply_words.push(word.clone());
        }
    }
}

/// 若目标字段为空则使用来源字段。
fn fill_option(target: &mut Option<String>, source: &Option<String>) {
    if target.is_none() {
        *target = source.clone();
    }
}

impl TokenCursor {
    /// 按 MoviePilot 旧 Token 规则拆分字符串。
    fn new(text: &str) -> Self {
        let tokens = TOKEN_SPLIT_RE
            .split(text)
            .filter(|item| !item.is_empty())
            .flat_map(split_dot_token)
            .collect();
        Self { tokens, index: 0 }
    }

    /// 返回当前 token。
    fn cur(&self) -> Option<String> {
        self.tokens.get(self.index).cloned()
    }

    /// 预读上一个已处理词元。
    fn prev(&self) -> Option<String> {
        self.index
            .checked_sub(2)
            .and_then(|index| self.tokens.get(index))
            .cloned()
    }

    /// 取出当前 token 并前进。
    fn get_next(&mut self) -> Option<String> {
        let token = self.cur();
        if token.is_some() {
            self.index += 1;
        }
        token
    }
}

/// 拆分点号 token，但保留 5.1、7.1 这类音频声道格式。
fn split_dot_token(token: &str) -> Vec<String> {
    if AUDIO_ENCODE_PATTERN.is_match(token) {
        return vec![token.to_string()];
    }
    if token.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        && token.contains('.')
        && token
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
    {
        return token
            .split('.')
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect();
    }
    token
        .split('.')
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 获取 meta 的首选名称。
fn meta_name(meta: &MetaResult) -> Option<String> {
    if meta.cn_name.as_deref().map(is_all_chinese).unwrap_or(false) {
        meta.cn_name.clone()
    } else if meta.en_name.is_some() {
        meta.en_name.clone()
    } else {
        meta.cn_name.clone()
    }
    .filter(|value| !value.is_empty())
}

/// 提取文件后缀。
fn split_suffix(value: &str) -> Option<(String, String)> {
    let path = Path::new(value);
    let suffix = path.extension()?.to_str()?;
    // 标题入口允许斜杠别名；这里只去掉后缀，路径入口已单独取 file_name。
    let stem = value.strip_suffix(suffix)?.strip_suffix('.')?;
    Some((stem.to_string(), format!(".{suffix}")))
}

/// 删除文件大小片段，并保留 Python 负向前瞻避免吞掉后续大写字母的语义。
fn strip_file_size(value: &str) -> String {
    FILE_SIZE_RE.replace_all(value, "").to_string()
}

/// 判断词元是否为同时包含数字与十六进制字母的 8 位 CRC32 校验码。
fn is_crc32_token(token: &str) -> bool {
    token.len() == 8
        && token.chars().all(|ch| ch.is_ascii_hexdigit())
        && token.chars().any(|ch| ch.is_ascii_digit())
        && token.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// 剥离括号内的 8 位十六进制 CRC32 校验码，保留纯数字日期与正常片名。
fn strip_crc32_checksum(value: &str) -> String {
    CRC32_BRACKET_RE
        .replace_all(value, |caps: &Captures<'_>| {
            let checksum = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|item| item.as_str())
                .unwrap_or_default();
            if is_crc32_token(checksum) {
                String::new()
            } else {
                caps.get(0)
                    .map(|item| item.as_str().to_string())
                    .unwrap_or_default()
            }
        })
        .to_string()
}

/// 提取视频位深（兼容 10bit 与动漫 Ma10p/Hi10p profile 写法）。
fn extract_video_bit(value: &str) -> Option<String> {
    VIDEO_BIT_RE
        .captures(value)
        .and_then(|cap| cap.name("bit").or_else(|| cap.name("profile_bit")))
        .map(|item| format!("{}bit", item.as_str()))
}

/// 判断字符串是否含中文。
fn is_chinese(value: &str) -> bool {
    value.chars().any(is_chinese_char)
}

/// 判断字符串是否全部为中文或空格。
fn is_all_chinese(value: &str) -> bool {
    value.chars().all(|ch| ch == ' ' || is_chinese_char(ch))
}

/// 判断字符是否为中文统一表意文字。
pub(super) fn is_chinese_char(ch: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&ch)
}

/// 标题大小写处理，匹配 Python str.title 的主要行为。
pub(super) fn to_title_case(value: &str) -> String {
    let mut result = String::new();
    let mut new_word = true;
    for ch in value.chars() {
        if ch.is_alphanumeric() {
            if new_word {
                result.extend(ch.to_uppercase());
            } else {
                result.extend(ch.to_lowercase());
            }
            new_word = false;
        } else {
            result.push(ch);
            new_word = true;
        }
    }
    result
}

/// 中文数字转整数，覆盖季集解析常用范围；发生整数溢出时返回 None。
pub(crate) fn cn_number_to_i64(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if let Ok(num) = value.parse::<i64>() {
        return Some(num);
    }
    let mut result = 0i64;
    let mut current = 0i64;
    for ch in value.chars() {
        let digit = match ch {
            '零' | '〇' => Some(0),
            '一' => Some(1),
            '二' | '两' | '兩' | '弐' => Some(2),
            '三' | '参' => Some(3),
            '四' => Some(4),
            '五' => Some(5),
            '六' => Some(6),
            '七' => Some(7),
            '八' => Some(8),
            '九' => Some(9),
            '十' => {
                let delta = if current == 0 {
                    10
                } else {
                    current.checked_mul(10)?
                };
                result = result.checked_add(delta)?;
                current = 0;
                None
            }
            '百' => {
                let delta = if current == 0 {
                    100
                } else {
                    current.checked_mul(100)?
                };
                result = result.checked_add(delta)?;
                current = 0;
                None
            }
            _ => return None,
        };
        if let Some(digit) = digit {
            current = current.checked_mul(10)?.checked_add(digit)?;
        }
    }
    result.checked_add(current)
}

/// 小整数转中文数字，供自定义识别词偏移还原中文集数。
pub(super) fn i64_to_cn_number(value: i64) -> String {
    if value < 0 {
        return value.to_string();
    }
    let digits = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if value < 10 {
        return digits[value as usize].to_string();
    }
    if value == 10 {
        return "十".to_string();
    }
    if value < 20 {
        return format!("十{}", digits[(value % 10) as usize]);
    }
    if value < 100 {
        let ones = value % 10;
        return if ones == 0 {
            format!("{}十", digits[(value / 10) as usize])
        } else {
            format!(
                "{}十{}",
                digits[(value / 10) as usize],
                digits[ones as usize]
            )
        };
    }
    value.to_string()
}

/// 匹配发布组或字幕组。
fn match_release_group(title: &str, regex: Option<&Regex>) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let regex = regex?;
    let title = format!("{title} ");
    let mut unique = Vec::new();
    let mut unique_keys = Vec::new();
    let mut search_start = 0;
    while search_start < title.len() {
        let remainder = &title[search_start..];
        let Some(cap) = regex.captures(remainder) else {
            break;
        };
        let Some(matched) = cap.get(0) else {
            search_start += remainder.chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let matched_start = search_start + matched.start();
        let matched_end = search_start + matched.end();
        if let Some(item) = cap.get(2) {
            let value = item.as_str().to_string();
            let key = value.to_lowercase();
            if !unique_keys.contains(&key) {
                unique_keys.push(key);
                unique.push(value);
            }
            search_start += item.end();
        } else {
            search_start = matched_end;
        }
        if search_start <= matched_start {
            search_start = if matched_end > matched_start {
                matched_end
            } else {
                matched_start
                    + title[matched_start..]
                        .chars()
                        .next()
                        .map_or(1, char::len_utf8)
            };
        }
    }
    (!unique.is_empty()).then(|| unique.join("@"))
}

/// 仅按顶层 `|` 拆分正则分支，保留合法分组与字符类，同时避免未闭合括号吞掉后续分支。
fn split_top_level_alternation(pattern: &str) -> Vec<&str> {
    let bytes = pattern.as_bytes();
    let len = bytes.len();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut paren_depth = 0usize;

    while i < len {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => {
                // 仅当存在对应闭合 `]` 时才跳过字符类；未闭合 `[` 视为坏字面量，不吞后续 `|`。
                let mut j = i + 1;
                let mut closed = false;
                while j < len {
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b']' {
                        closed = true;
                        break;
                    }
                    j += 1;
                }
                if closed {
                    i = j + 1;
                    continue;
                }
            }
            b'(' => {
                // 仅当后续存在匹配的 `)` 时才计入分组深度。
                let mut j = i + 1;
                let mut depth = 1usize;
                let mut in_class = false;
                while j < len && depth > 0 {
                    if bytes[j] == b'\\' {
                        j += 2;
                        continue;
                    }
                    if in_class {
                        if bytes[j] == b']' {
                            in_class = false;
                        }
                    } else {
                        match bytes[j] {
                            b'[' => in_class = true,
                            b'(' => depth += 1,
                            b')' => depth -= 1,
                            _ => {}
                        }
                    }
                    j += 1;
                }
                if depth == 0 {
                    paren_depth += 1;
                }
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
            }
            b'|' if paren_depth == 0 => {
                parts.push(&pattern[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&pattern[start..]);
    parts
}

/// 编译发布组匹配正则，随 ParseOptions 缓存复用；非法条目自动降级为字面量避免连坐。
pub(super) fn build_release_group_regex(groups: &str) -> Option<Regex> {
    if groups.is_empty() {
        return None;
    }
    let pattern = format!(
        r"(?i)([-@\[￡【&])((?:{}))($|[@.\s\]\[】&]|-(?:Part|CD|Disc|DVD)(?:\d+|[ABC]|I{{1,3}})(?![A-Za-z0-9]))",
        groups
    );
    if let Ok(compiled) = Regex::new(&pattern) {
        return Some(compiled);
    }
    let sanitized = split_top_level_alternation(groups)
        .into_iter()
        .filter(|item| !item.is_empty())
        .map(|item| {
            let probe = format!(r"(?i)(?:{item})");
            if Regex::new(&probe).is_ok() {
                item.to_string()
            } else {
                regex::escape(item)
            }
        })
        .collect::<Vec<_>>();
    if sanitized.is_empty() {
        return None;
    }
    let fallback = format!(
        r"(?i)([-@\[￡【&])((?:{}))($|[@.\s\]\[】&]|-(?:Part|CD|Disc|DVD)(?:\d+|[ABC]|I{{1,3}})(?![A-Za-z0-9]))",
        sanitized.join("|")
    );
    Regex::new(&fallback).ok()
}

/// 编译自定义占位符匹配正则，随 ParseOptions 缓存复用；非法条目自动降级为字面量。
pub(super) fn build_customization_regex(patterns: &[String]) -> Option<Regex> {
    if patterns.is_empty() {
        return None;
    }
    let sanitized = patterns
        .iter()
        .filter(|item| !item.is_empty())
        .map(|item| {
            let probe = format!("({item})");
            if Regex::new(&probe).is_ok() {
                probe
            } else {
                format!("({})", regex::escape(item))
            }
        })
        .collect::<Vec<_>>();
    if sanitized.is_empty() {
        return None;
    }
    Regex::new(&sanitized.join("|")).ok()
}

/// 匹配自定义占位符。
fn match_customization(title: &str, regex: Option<&Regex>) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let regex = regex?;
    let mut unique: BTreeMap<usize, String> = BTreeMap::new();
    for cap in regex.captures_iter(title) {
        for index in 1..cap.len() {
            if let Some(item) = cap.get(index) {
                if !item.as_str().is_empty() && !unique.values().any(|value| value == item.as_str())
                {
                    unique.insert(index, item.as_str().to_string());
                }
            }
        }
    }
    (!unique.is_empty()).then(|| unique.into_values().collect::<Vec<_>>().join("@"))
}

#[cfg(test)]
mod tests {
    use super::{
        build_meta_info, build_meta_path, build_release_group_regex, find_explicit_metainfo,
        is_anime, is_likely_subtitle_label, match_release_group, merge_meta,
    };
    use crate::metainfo::model::{MediaSource, MetaResult};
    use crate::metainfo::ParseOptions;
    use std::collections::HashMap;

    /// 通用媒体身份字段不是自定义识别词语法，不能形成媒体身份。
    #[test]
    fn ignores_generic_media_identity_parameters() {
        for title in [
            "Title {[media_source=tmdb;media_id=123;type=movie]}",
            "Title {[media_source=tmdb;media_id=0;type=movie]}",
            "Title {[media_source=tmdb;media_id=   ]}",
            "Title {[media_source=   ;media_id=123]}",
        ] {
            let explicit = find_explicit_metainfo(title);

            assert_eq!(explicit.media_source, None, "title: {title}");
            assert_eq!(explicit.media_id, None, "title: {title}");
        }
    }

    /// 旧版来源专用标签的0和空白值不得形成身份，但标签仍须从标题移除。
    #[test]
    fn rejects_empty_or_zero_legacy_media_identity() {
        for title in [
            "Title {[tmdbid=0;type=movie]}",
            "Title {[doubanid=   ;type=movie]}",
            "Title {[bangumiid=0;type=tv]}",
            "Title {[anilistid=   ;type=tv]}",
            "Title [tmdbid=0]",
            "Title [tmdbid=000]",
            "Title [bangumi=0]",
            "Title [anilist=   ]",
        ] {
            let explicit = find_explicit_metainfo(title);

            assert_eq!(explicit.tmdbid, None, "title: {title}");
            assert_eq!(explicit.doubanid, None, "title: {title}");
            assert_eq!(explicit.bangumiid, None, "title: {title}");
            assert_eq!(explicit.anilistid, None, "title: {title}");
            assert_eq!(explicit.media_source, None, "title: {title}");
            assert_eq!(explicit.media_id, None, "title: {title}");
            assert!(!explicit.title.contains("id="), "title: {title}");
            assert!(!explicit.title.contains("bangumi="), "title: {title}");
            assert!(!explicit.title.contains("anilist="), "title: {title}");
        }
    }

    /// 无效占位标签不能阻断同一标题中后续的有效媒体身份。
    #[test]
    fn keeps_valid_media_identity_after_zero_placeholder() {
        for title in ["Title [tmdbid=0] [tmdbid=123]", "Title [tmdb=0] [tmdb=123]"] {
            let explicit = find_explicit_metainfo(title);

            assert_eq!(explicit.tmdbid.as_deref(), Some("123"), "title: {title}");
            assert_eq!(
                explicit.media_source,
                Some(MediaSource::TheMovieDb),
                "title: {title}"
            );
            assert_eq!(explicit.media_id.as_deref(), Some("123"), "title: {title}");
            assert!(!explicit.title.contains("tmdb"), "title: {title}");
        }
    }

    /// 验证核心解析器无需 Python 运行时即可识别基础影视字段。
    #[test]
    fn parses_video_metadata_without_python_runtime() {
        let options = ParseOptions::empty();
        let parsed = build_meta_info(
            "Example.Movie.2026.2160p.WEB-DL.HDRVivid.H265.10bit",
            None,
            &options,
            true,
        );

        assert_eq!(parsed.year.as_deref(), Some("2026"));
        assert_eq!(parsed.resource_pix.as_deref(), Some("2160p"));
        assert_eq!(parsed.resource_effect.as_deref(), Some("HDRVivid"));
    }

    /// 混合大小写片名 xXx 不能被干扰词规则清空。
    #[test]
    fn preserves_mixed_case_xxx_movie_title() {
        let options = ParseOptions::empty();
        let parsed = build_meta_info(
            "xXx 2002 1080p AMZN WEB-DL H.264 DDP 5.1-FROGWeb",
            None,
            &options,
            true,
        );

        assert_eq!(parsed.en_name.as_deref(), Some("Xxx"));
        assert_eq!(parsed.year.as_deref(), Some("2002"));
        assert_eq!(parsed.resource_pix.as_deref(), Some("1080p"));
        assert_eq!(parsed.resource_type.as_deref(), Some("WEB-DL"));
        assert_eq!(parsed.audio_encode.as_deref(), Some("DDP 5.1"));
    }

    /// 片源标记应按出现顺序完整保留、规范化并去重。
    #[test]
    fn preserves_all_resource_sources() {
        let options = ParseOptions::empty();
        let cases = [
            (
                "They.Will.Kill.You.2026.2160p.UHD.BluRay.Remux.HEVC.DV.TrueHD.7.1.Atmos.mkv",
                "UHD BluRay REMUX",
            ),
            (
                "Movie.2026.2160p.UHD.Blu-ray.Remux.BDRip.HEVC.mkv",
                "UHD BluRay REMUX BDRIP",
            ),
            (
                "Movie.2026.2160p.UHD.BluRay.UHD.Remux.Remux.HEVC.mkv",
                "UHD BluRay REMUX",
            ),
            (
                "Movie.2026.1080p.WEB-DL.WEBRip.Remux.H264.mkv",
                "WEB-DL WEBRip REMUX",
            ),
        ];

        for (title, expected) in cases {
            let parsed = build_meta_info(title, None, &options, true);
            assert_eq!(parsed.resource_type.as_deref(), Some(expected), "{title}");
        }
    }

    /// 发布组只能在约定的分隔符后识别，标题首词不得参与发布组拼接。
    #[test]
    fn release_group_requires_leading_separator() {
        let regex = build_release_group_regex(r"D(?:ream|BTV)|AD(?:Audio|E(?:book|)|Music|Web)")
            .expect("release group regex");

        for title in [
            "Dream.to.You.S01.2026.1080p.friDay.WEB-DL.H264.AAC-ADWeb",
            "Dream to You S01E02 2026 1080p friDay WEB-DL H264 AAC-DramaS@ADWeb",
        ] {
            assert_eq!(
                match_release_group(title, Some(&regex)).as_deref(),
                Some("ADWeb"),
                "title: {title}"
            );
        }

        assert_eq!(
            match_release_group("Example-Dream@ADWeb", Some(&regex)).as_deref(),
            Some("Dream@ADWeb")
        );
    }

    /// 数字范围完结标记的集数按区间长度计算，不能使用结束集号。
    #[test]
    fn parses_finished_episode_range_from_subtitle() {
        let options = ParseOptions::empty();
        for (subtitle, begin, end) in [
            ("Some Show [01-01Fin]", 1, 1),
            ("Some Show 13-24 END", 13, 24),
            ("某剧 01-12完结", 1, 12),
        ] {
            let parsed = build_meta_info(
                "Some Show S01 2022 1080p WEB-DL H264-GRP",
                Some(subtitle),
                &options,
                true,
            );

            assert_eq!(parsed.begin_episode, Some(begin));
            assert_eq!(parsed.end_episode, Some(end));
            assert_eq!(parsed.total_episode, end - begin + 1);
            assert_eq!(parsed.media_type, "电视剧");
        }
    }

    /// 数字后缀、年份范围和不完整中文标记不得被截断识别为集数。
    #[test]
    fn rejects_invalid_finished_episode_ranges() {
        let options = ParseOptions::empty();
        for subtitle in [
            "Some Show [01-26Fin]2",
            "Some Show 01-26Fin 2",
            "Some Show 01-24完美版",
            "Some Show [2019-2020Fin]",
            "Some Show 10001-26Fin",
        ] {
            let parsed = build_meta_info(
                "Some Show S01 2022 1080p WEB-DL H264-GRP",
                Some(subtitle),
                &options,
                true,
            );

            assert_eq!(parsed.begin_episode, None, "subtitle: {subtitle}");
            assert_eq!(parsed.total_episode, 0, "subtitle: {subtitle}");
        }
    }

    /// 分辨率括号不参与动漫分类，同时保留数字、罗马数字和范围集号。
    #[test]
    fn distinguishes_resolution_brackets_from_episode_evidence() {
        for (left, right) in [("[", "]"), ("【", "】")] {
            for resolution in ["720p", "1080p", "1080i", "2160P", "1080I"] {
                assert!(!is_anime(&format!(
                    "某片名 2026-{left}{resolution}{right}{left}BDRIP{right}"
                )));
            }
            for episode in ["01", "01-12", "01v2", "I", "IV", "1080"] {
                assert!(is_anime(&format!(
                    "某番剧{left}{episode}{right}{left}1080p{right}"
                )));
            }
        }
    }

    /// 独立的数字或修订集号括号不依赖后面相邻的括号，分辨率括号和年份仍不算证据。
    #[test]
    fn standalone_episode_brackets_are_anime_evidence() {
        assert!(is_anime(
            "[丸子家族][樱桃小丸子第二期(Chibi Maruko-chan II)][1551]小丸子和奶奶去摘木通果&妈妈的秋假[2026.10.11][BIG5][1080P][MP4]"
        ));
        assert!(is_anime(
            "【字幕组】【某番剧】【01v2】标题文本【1080P】【MP4】"
        ));
        assert!(is_anime("[字幕组][某番剧][01-12]标题文本[1080P][MP4]"));
        assert!(!is_anime("某片名 [1080P][2022]文本[BDRIP]"));
        assert!(!is_anime("某片名 2026-[1080p]文本[BDRIP]"));
        assert!(!is_anime("某片名 [BDRIP][1080]文本[AV1]"));
    }

    /// 圆括号 TMDB 标签应提取为显式媒体身份并从标题移除。
    #[test]
    fn extracts_parenthesized_tmdb_id() {
        for (title, media_id) in [
            ("狩猎 (2022) (tmdb-727340)", "727340"),
            ("狩猎 (2022) (tmdbid=727340)", "727340"),
            ("狩猎 (2022) (TMDB=727340)", "727340"),
        ] {
            let explicit = find_explicit_metainfo(title);

            assert_eq!(explicit.tmdbid.as_deref(), Some(media_id), "title: {title}");
            assert_eq!(
                explicit.media_source,
                Some(MediaSource::TheMovieDb),
                "title: {title}"
            );
            assert_eq!(
                explicit.media_id.as_deref(),
                Some(media_id),
                "title: {title}"
            );
            assert_eq!(explicit.title, "狩猎 (2022)", "title: {title}");
        }
    }

    /// 副标题中被“不包含/不含/不包括”否定的季集号不得作为资源季集号。
    #[test]
    fn ignores_negated_season_and_episode_in_subtitle() {
        let options = ParseOptions::empty();
        for subtitle in [
            "【赛博朋克：边缘行者】 转载 不包含 第二季",
            "赛博朋克：边缘行者 不含第2季",
            "赛博朋克：边缘行者 不包括 第二季",
        ] {
            let parsed = build_meta_info(
                "[Nekomoe kissaten&VCB-Studio] Cyberpunk Edgerunners [Ma10p_1080p]",
                Some(subtitle),
                &options,
                false,
            );

            assert_eq!(parsed.begin_season, None, "subtitle: {subtitle}");
        }

        let affirmed = build_meta_info(
            "Cyberpunk Edgerunners 2022 1080p NF WEB-DL x264 DDP5.1-GRP",
            Some("赛博朋克：边缘行者 第一季 不包含第二季"),
            &options,
            false,
        );
        assert_eq!(affirmed.begin_season, Some(1));

        let episode = build_meta_info(
            "Some Show S01 2022 1080p WEB-DL H264-GRP",
            Some("某剧 不含第13集"),
            &options,
            false,
        );
        assert_eq!(episode.begin_episode, None);
    }

    /// 标题无集数时，自定义识别词集数偏移应作用于副标题，且保留季映射与原副标题季描述。
    #[test]
    fn applies_custom_word_episode_offset_to_subtitle() {
        let custom_words = vec![
            "BLEACH Thousand-Year Blood War S04 => BLEACH 2004 S02 && S02 <> 1080p >> EP+40"
                .to_string(),
        ];
        let options = ParseOptions::cached(
            custom_words.clone(),
            Vec::new(),
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let parsed = build_meta_info(
            "BLEACH Thousand-Year Blood War S04 1080p Disney+ WEB-DL AAC 2.0 H.264-CHDWEB",
            Some("死神 千年血战篇 -祸进谭- 第四季 第8集 ..."),
            &options,
            true,
        );

        assert_eq!(parsed.begin_season, Some(2));
        assert_eq!(parsed.begin_episode, Some(48));
        assert_eq!(
            parsed.subtitle.as_deref(),
            Some("死神 千年血战篇 -祸进谭- 第四季 第48集 ...")
        );
        assert_eq!(parsed.apply_words, custom_words);
    }

    /// 字幕扩展名与标题词元相同时，仍须保留片名中的词元，同时真实字幕后缀仍正常剥离。
    #[test]
    fn preserves_title_token_matching_subtitle_extension() {
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".ass".to_string(), ".srt".to_string(), ".mkv".to_string()],
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let title =
            "Kick-Ass.2010.PROPER.2160p.BluRay.REMUX.HEVC.DTS-HD.MA.TrueHD.7.1.Atmos-FGT.mkv";
        let parsed = build_meta_info(title, None, &options, true);
        let parsed_path = build_meta_path(&format!("/movies/{title}"), &options);
        let parsed_sub = build_meta_info(
            "Kick-Ass.2010.1080p.BluRay.x264.chs.ass",
            None,
            &options,
            true,
        );

        assert_eq!(parsed.en_name.as_deref(), Some("Kick Ass"));
        assert_eq!(parsed.year.as_deref(), Some("2010"));
        assert_eq!(parsed_path.en_name.as_deref(), Some("Kick Ass"));
        assert_eq!(parsed_path.year.as_deref(), Some("2010"));
        assert_eq!(parsed_sub.en_name.as_deref(), Some("Kick Ass"));
        assert_eq!(parsed_sub.year.as_deref(), Some("2010"));
        assert!(parsed_sub.isfile);
    }

    /// 连续动漫标签中带连接符的首段发布组应优先于分类标签，但不得把资源或语言标签误判为发布组。
    #[test]
    fn prefers_leading_anime_release_group() {
        let options = ParseOptions::empty();
        let parsed = build_meta_info(
            "[GM-Team][国漫][寻剑 第1季][Sword Quest Season 1][2002][02][AVC][GB][1080P]",
            None,
            &options,
            true,
        );
        assert_eq!(parsed.resource_team.as_deref(), Some("GM-Team"));

        let en_anime = build_meta_info(
            "[GM-Team][TV][Sword Quest][2002][AVC][1080P]",
            None,
            &options,
            true,
        );
        assert_eq!(en_anime.resource_team.as_deref(), Some("GM-Team"));

        assert_eq!(
            super::preferred_leading_anime_release_group("[WEB-DL][TV][Sword Quest][2002]"),
            None
        );
        assert_eq!(
            super::preferred_leading_anime_release_group("[CHS-CHT][TV][Sword Quest][2002]"),
            None
        );
    }

    /// 路径合并应补齐父目录平台与剧集组字段，并保持媒体身份来源和 ID 成对继承。
    #[test]
    fn merges_stable_path_contract_fields() {
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string()],
            String::new(),
            Vec::new(),
            HashMap::from([("AMZN".to_string(), "Amazon".to_string())]),
        );
        let parsed = build_meta_path(
            "/Show 2024 AMZN WEB-DL {[tmdbid=46195;type=tv;g=5ad0ec240e0a26303f00d84d;s=1]}/Show.S01E01.mkv",
            &options,
        );

        assert_eq!(parsed.web_source.as_deref(), Some("Amazon"));
        assert_eq!(
            parsed.episode_group.as_deref(),
            Some("5ad0ec240e0a26303f00d84d")
        );
        assert_eq!(parsed.media_source, Some(MediaSource::TheMovieDb));
        assert_eq!(parsed.media_id.as_deref(), Some("46195"));

        let mut half_target = MetaResult {
            media_source: Some(MediaSource::TheMovieDb),
            media_id: None,
            ..MetaResult::default()
        };
        let full_source = MetaResult {
            media_source: Some(MediaSource::Bangumi),
            media_id: Some("400602".to_string()),
            episode_group: Some("group".to_string()),
            ..MetaResult::default()
        };
        merge_meta(&mut half_target, &full_source);

        assert_eq!(half_target.media_source, Some(MediaSource::Bangumi));
        assert_eq!(half_target.media_id.as_deref(), Some("400602"));
        assert_eq!(half_target.episode_group.as_deref(), Some("group"));

        let mut incomplete_source_target = MetaResult::default();
        let half_source = MetaResult {
            media_source: Some(MediaSource::AniList),
            media_id: None,
            ..MetaResult::default()
        };
        merge_meta(&mut incomplete_source_target, &half_source);
        assert_eq!(incomplete_source_target.media_source, None);
        assert_eq!(incomplete_source_target.media_id, None);
    }

    /// 空数字圆括号 TMDB 标签不得被当作合法标签剥离或生成媒体身份。
    #[test]
    fn rejects_empty_parenthesized_tmdb_tag() {
        for title in ["狩猎 (2022) (tmdb-)", "狩猎 (2022) (tmdbid=   )"] {
            let explicit = find_explicit_metainfo(title);

            assert_eq!(explicit.tmdbid, None, "title: {title}");
            assert_eq!(explicit.media_source, None, "title: {title}");
            assert_eq!(explicit.media_id, None, "title: {title}");
            assert_eq!(explicit.title, title, "title: {title}");
        }
    }

    /// 真实标题中的 Movie 等词不是独立分类标签，且独立分类标签仍须被过滤。
    #[test]
    fn distinguishes_category_labels_from_title_words() {
        for label in [
            "Movie",
            "TV",
            "TV Series",
            "TV 01-26 Fin",
            "Animation",
            "Animations",
            "Animations(动画片)",
            "Anime",
            "7月新番",
            "月番",
            "★7月新番",
            "★04月新番★",
            "2022年7月番",
            "22年日剧",
            "美剧",
            "动画",
            "动画片",
        ] {
            assert!(is_likely_subtitle_label(label), "{label}");
        }
        for title in [
            "Boku no Kokoro no Yabai Yatsu Movie",
            "Starry Sky Movie",
            "The Movie Club",
            "Persona 4 The Animation",
            "TV Animation Club",
            "My Anime Story",
            "动画之旅",
        ] {
            assert!(!is_likely_subtitle_label(title), "{title}");
            assert!(!crate::metainfo::anime_titles::is_label(title), "{title}");
        }

        let options = ParseOptions::cached(
            Vec::new(),
            Vec::new(),
            "测试字幕组|黑白字幕组".to_string(),
            Vec::new(),
            HashMap::new(),
        );
        let movie = build_meta_info(
            "[黑白字幕组]我心里危险的东西剧场版 / Boku no Kokoro no Yabai Yatsu Movie [2026] [WEB-DL 1080p AVC-8bit AAC][CHS](检索用：我内心的糟糕念头 剧场版)",
            None,
            &options,
            true,
        );
        assert_eq!(movie.cn_name.as_deref(), Some("我心里危险的东西剧场版"));
        assert_eq!(
            movie.en_name.as_deref(),
            Some("Boku No Kokoro No Yabai Yatsu Movie")
        );
        assert_eq!(movie.year.as_deref(), Some("2026"));
        assert_eq!(movie.media_type, "电影");
        assert_eq!(movie.resource_team.as_deref(), Some("黑白字幕组"));

        let starry = build_meta_info(
            "[测试字幕组][Starry Sky Movie][2026][1080p][AVC][AAC][CHS]",
            None,
            &options,
            true,
        );
        assert_eq!(starry.en_name.as_deref(), Some("Starry Sky Movie"));
        assert_eq!(starry.original_name.as_deref(), Some("Starry Sky Movie"));
        assert_eq!(starry.year.as_deref(), Some("2026"));
        assert_eq!(starry.media_type, "电影");
        assert_eq!(starry.resource_team.as_deref(), Some("测试字幕组"));

        let with_category = build_meta_info(
            "[测试字幕组][TV Series][动画之旅 / Animation Journey][2026][01][1080p][AVC][AAC][CHS]",
            None,
            &options,
            true,
        );
        assert_eq!(with_category.cn_name.as_deref(), Some("动画之旅"));
        assert_eq!(with_category.en_name.as_deref(), Some("Animation Journey"));
        assert_eq!(with_category.year.as_deref(), Some("2026"));
        assert_eq!(with_category.begin_episode, Some(1));
        assert_eq!(with_category.media_type, "电视剧");
        assert_eq!(with_category.resource_team.as_deref(), Some("测试字幕组"));
    }

    /// 片名结尾紧跟季、集或年份的单个 "0" 应保留，音轨分数中的前导零仍需过滤。
    #[test]
    fn preserves_single_zero_title_token_before_markers() {
        let options = ParseOptions::empty();
        for title in [
            "Example.Show.0.S01E15.2018.1080p.BluRay.x265.10bit.FLAC.2.0.2Audio-GROUP",
            "Example.Show 0 S01E01",
            "Example.Show.0.2018.1080p.BluRay-GROUP",
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(
                parsed.en_name.as_deref(),
                Some("Example Show 0"),
                "title: {title}"
            );
        }

        for (title, expected) in [
            (
                "Example.Movie.2.0.2021.1080p.BluRay.x265-GROUP",
                "Example Movie 2",
            ),
            ("Example.Show.NCED.01.mkv", "Example Show Nced"),
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(parsed.en_name.as_deref(), Some(expected), "title: {title}");
        }

        let sequel = build_meta_info(
            "ID.0.S01E01.2017.1080p.BluRay.x265.10bit.FLAC.2.0-GROUP",
            None,
            &options,
            false,
        );
        assert_eq!(sequel.en_name.as_deref(), Some("Id 0"));
        assert_eq!(sequel.year.as_deref(), Some("2017"));
        assert_eq!(sequel.begin_season, Some(1));
        assert_eq!(sequel.begin_episode, Some(1));
    }

    /// 8 位十六进制 CRC32 校验码不得误触发集数识别，同时保留真实集数与纯数字日期。
    #[test]
    fn ignores_crc32_checksum_without_dropping_real_episodes() {
        use super::MEDIA_TYPE_TV;

        let options = ParseOptions::empty();
        for title in [
            "[AI-Raws] 機動戦士ガンダム 第08MS小隊 ノンクレジットOP (BD HEVC 1440x1080 FLAC)[B7858E21].mkv",
            "[AI-Raws] 機動戦士ガンダム 第08MS小隊 ノンクレジットOP (BD HEVC 1440x1080 FLAC)(B7858E21).mkv",
            "[AI-Raws] 機動戦士ガンダム 第08MS小隊 ノンクレジットOP (BD HEVC 1440x1080 FLAC)【B7858E21】.mkv",
            "Show.2026.1080p.BD.FLAC.B7858E21.mkv",
            "Another.Show.2026.1080p.WEB-DL.[A1F2E005].mkv",
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(parsed.begin_episode, None, "title: {title}");
            assert_eq!(parsed.begin_season, None, "title: {title}");
        }

        let ep = build_meta_info("Show S01E21 [B7858E21].mkv", None, &options, false);
        assert_eq!(ep.media_type, MEDIA_TYPE_TV);
        assert_eq!(ep.begin_season, Some(1));
        assert_eq!(ep.begin_episode, Some(21));

        let dated = build_meta_info(
            "Movie 2026 (20260101) [A1B2C3D4].mkv",
            None,
            &options,
            false,
        );
        assert_eq!(dated.year.as_deref(), Some("2026"));
        assert_eq!(dated.begin_episode, None);
    }

    /// 片名中的裸数字被猜测为集号后，后续显式 SxxEyy 必须覆盖前置猜测。
    #[test]
    fn explicit_episode_overrides_bare_digit_guess() {
        let options = ParseOptions::empty();
        for (title, season, ep, ep_end) in [
            (
                "Mobile.Suit.Gundam.00.S01E01.2007.1080p.BluRay.x265.FLAC.2.0-FROGE.mkv",
                Some(1),
                Some(1),
                None,
            ),
            (
                "Mobile.Suit.Gundam.00.S01E25.2007.1080p.BluRay.x265.FLAC.2.0-FROGE.mkv",
                Some(1),
                Some(25),
                None,
            ),
            (
                "Mobile.Suit.Gundam.00.S02E24.2007.1080p.BluRay.x265.FLAC.2.0-FROGE.mkv",
                Some(2),
                Some(24),
                None,
            ),
            (
                "Mobile.Suit.Gundam.00.S01E25.[7CFEE642].mkv",
                Some(1),
                Some(25),
                None,
            ),
            (
                "The.100.S02E05.1080p.WEB-DL.H264.mkv",
                Some(2),
                Some(5),
                None,
            ),
            (
                "Brooklyn.99.S05E12.1080p.WEB-DL.H264.mkv",
                Some(5),
                Some(12),
                None,
            ),
            (
                "地球百子.100.S02E05.1080p.WEB-DL.H264.mkv",
                Some(2),
                Some(5),
                None,
            ),
            (
                "神烦警探.99.S05E12.1080p.WEB-DL.H264.mkv",
                Some(5),
                Some(12),
                None,
            ),
            ("Show.00.01.S01E25.1080p.mkv", Some(1), Some(25), None),
            ("Show.00.S01E01.S01E02.1080p.mkv", Some(1), Some(1), Some(2)),
            ("Show.01.1080p.WEB-DL.mkv", Some(1), Some(1), None),
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(parsed.begin_season, season, "title: {title}");
            assert_eq!(parsed.begin_episode, ep, "title: {title}");
            assert_eq!(parsed.end_episode, ep_end, "title: {title}");
        }
    }

    /// AnimeF@ADE / AnimeS@ADWeb 不得触发分类标签整串抹空，首括号压制者@官组不截断且排除 DIY。
    #[test]
    fn animef_and_animes_do_not_trigger_category_wipe_and_preserve_leading_at_group() {
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string()],
            r"AD(?:Audio|E(?:book|)|Music|Web)".to_string(),
            Vec::new(),
            HashMap::new(),
        );

        let bracket_tail = build_meta_info(
            "Witch Hat Atelier - 01 [AnimeF@ADE].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(bracket_tail.en_name.as_deref(), Some("Witch Hat Atelier"));
        assert_eq!(bracket_tail.begin_episode, Some(1));
        assert_eq!(bracket_tail.resource_team.as_deref(), Some("ADE"));

        let dash_animef = build_meta_info(
            "Witch Hat Atelier - 01 - AnimeF@ADE [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dash_animef.en_name.as_deref(), Some("Witch Hat Atelier"));
        assert_eq!(dash_animef.begin_episode, Some(1));
        assert_eq!(dash_animef.resource_pix.as_deref(), Some("1080p"));
        assert_eq!(dash_animef.resource_team.as_deref(), Some("ADE"));

        let dash_animes = build_meta_info(
            "Shuiro no Kamen - 09 - AnimeS@ADWeb [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dash_animes.en_name.as_deref(), Some("Shuiro No Kamen"));
        assert_eq!(dash_animes.begin_episode, Some(9));
        assert_eq!(dash_animes.resource_team.as_deref(), Some("ADWeb"));

        let versioned = build_meta_info(
            "Witch Hat Atelier - 01v2 1080p WEB-DL-AnimeF@ADE [CHS].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(versioned.en_name.as_deref(), Some("Witch Hat Atelier"));
        assert_eq!(versioned.begin_episode, Some(1));
        assert_eq!(versioned.resource_pix.as_deref(), Some("1080p"));
        assert_eq!(versioned.resource_team.as_deref(), Some("ADE"));

        let leading = build_meta_info(
            "[AnimeF@ADE] Witch Hat Atelier - 01 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(leading.en_name.as_deref(), Some("Witch Hat Atelier"));
        assert_eq!(leading.begin_episode, Some(1));
        assert_eq!(leading.resource_team.as_deref(), Some("AnimeF@ADE"));

        let leading_diy = build_meta_info(
            "[DIY@ADE] Witch Hat Atelier - 01 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(leading_diy.resource_team.as_deref(), Some("ADE"));
    }

    /// 动漫解析应提取 WEB-DL/BDRIP 且不得把技术/分类/字幕/状态标签误填为制作组。
    #[test]
    fn anime_extracts_resource_type_and_filters_invalid_fallback_teams() {
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string(), ".mp4".to_string()],
            String::new(),
            Vec::new(),
            HashMap::new(),
        );

        for (title, expected_type, expected_team) in [
            (
                "[2026] 某番剧 - 01 [1080P][WEB-DL].mkv",
                Some("WEB-DL"),
                None,
            ),
            (
                "[1080P] 某番剧 - 01 [WEB-DL][CHS&CHT].mkv",
                Some("WEB-DL"),
                None,
            ),
            (
                "[Team(1)] Special Show - 01 [1080p][WEB-DL][H265].mkv",
                Some("WEB-DL"),
                Some("Team(1)"),
            ),
            (
                "[国创连载] 凡人修仙传 第01集 [2160p][WEB-DL][H265].mp4",
                Some("WEB-DL"),
                None,
            ),
            (
                "[7月新番] 某番剧 - 01 [1080p][WEB-DL].mkv",
                Some("WEB-DL"),
                None,
            ),
            (
                "[完结] 某番剧 - 01 [1080p][WEB-DL].mkv",
                Some("WEB-DL"),
                None,
            ),
            (
                "[简繁内封] 某番剧 - 01 [1080p][WEB-DL].mkv",
                Some("WEB-DL"),
                None,
            ),
            ("[BDRip] 某番剧 - 01 [1080p].mkv", Some("BDRIP"), None),
        ] {
            let parsed = build_meta_info(title, None, &options, true);
            assert_eq!(
                parsed.resource_type.as_deref(),
                expected_type,
                "title: {title}"
            );
            assert_eq!(
                parsed.resource_team.as_deref(),
                expected_team,
                "title: {title}"
            );
        }
    }

    /// Dolby Vision 与 HDR Vivid 的所有常见分隔/连写变体应准确归一化。
    #[test]
    fn normalizes_dolby_vision_and_hdr_vivid_variants() {
        let options = ParseOptions::empty();
        for title in [
            "Movie.2026.2160p.WEB-DL.Dolby.Vision.H265-ADWeb",
            "Movie 2026 2160p WEB-DL Dolby Vision H265-ADWeb",
            "Movie.2026.2160p.WEB-DL.Dolby-Vision.H265-ADWeb",
            "Movie.2026.2160p.WEB-DL.DolbyVision.H265-ADWeb",
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(
                parsed.resource_effect.as_deref(),
                Some("Dolby Vision"),
                "title: {title}"
            );
        }
        for title in [
            "Show.S01E01.2026.2160p.WEB-DL.HDR.Vivid.H265-ADWeb",
            "Show S01E01 2026 2160p WEB-DL HDR Vivid H265-ADWeb",
            "Show.S01E01.2026.2160p.WEB-DL.HDR-Vivid.H265-ADWeb",
            "Show.S01E01.2026.2160p.WEB-DL.HDRVivid.H265-ADWeb",
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(
                parsed.resource_effect.as_deref(),
                Some("HDRVivid"),
                "title: {title}"
            );
        }
    }

    /// web_source 仅在元数据区紧邻 WEB-DL/WEBRip 前生效，杜绝普通词与音轨/后置标签误匹配。
    #[test]
    fn tightens_web_source_matching_against_false_positives() {
        let platforms = HashMap::from([
            ("IT".to_string(), "iTunes".to_string()),
            ("ITUNES".to_string(), "iTunes".to_string()),
            ("MA".to_string(), "Movies Anywhere".to_string()),
            ("CC".to_string(), "Comedy Central".to_string()),
            ("SE".to_string(), "SE".to_string()),
            ("FREE".to_string(), "Freeform".to_string()),
            ("PLAY".to_string(), "Google Play".to_string()),
            ("CORE".to_string(), "Bravia Core".to_string()),
            ("BRAVIA CORE".to_string(), "Bravia Core".to_string()),
            ("AO".to_string(), "AnimeOnegai".to_string()),
            ("NF".to_string(), "Netflix".to_string()),
        ]);
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string()],
            String::new(),
            Vec::new(),
            platforms,
        );

        for false_positive in [
            "As.We.See.It.WEB-DL.1080p.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.MA.5.1.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.CC.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.SE.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.Free.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.Play.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.Core.H264-ADWeb",
            "Show.S01E01.2026.1080p.WEB-DL.AO.H264-ADWeb",
        ] {
            let parsed = build_meta_info(false_positive, None, &options, false);
            assert_eq!(parsed.web_source, None, "title: {false_positive}");
        }

        for (title, expected) in [
            ("Show.2026.2160p.CORE.WEB-DL.H265-ADWeb", "Bravia Core"),
            ("Show.2026.2160p.core.WEB-DL.H265-ADWeb", "Bravia Core"),
            (
                "Show.2026.2160p.Bravia.Core.WEB-DL.H265-ADWeb",
                "Bravia Core",
            ),
            ("Show.2026.1080p.iT.WEB-DL.H264-ADWeb", "iTunes"),
            ("Show.2026.1080p.MA.WEB-DL.H264-ADWeb", "Movies Anywhere"),
            ("Show.2026.1080p.NF.WEB-DL.H264-ADWeb", "Netflix"),
        ] {
            let parsed = build_meta_info(title, None, &options, false);
            assert_eq!(
                parsed.web_source.as_deref(),
                Some(expected),
                "title: {title}"
            );
        }
    }

    /// 制作组去重应忽略大小写消除 ade@ADE，且非法自定义正则自动降级不导致整体失效。
    #[test]
    fn release_group_dedup_is_case_insensitive_and_sanitizes_invalid_regex() {
        let regex = build_release_group_regex(r"AD(?:Audio|E(?:book|)|Music|Web)|Team[Unclosed")
            .expect("sanitized release group regex");
        assert_eq!(
            match_release_group("Foo.Bar-ade.2026.1080p.WEB-DL-AnimeF@ADE", Some(&regex))
                .as_deref(),
            Some("ade")
        );
        assert_eq!(
            match_release_group("Movie.2026.1080p.WEB-DL-Team[Unclosed", Some(&regex)).as_deref(),
            Some("Team[Unclosed")
        );
    }

    /// 回归覆盖 P0-2、#6、#12、#13、#17 全部高频缺陷与双端一致性断言。
    #[test]
    fn fixes_decimal_numeric_titles_audio_channels_source_ids_specials_and_cn_numbers() {
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string(), ".mp4".to_string()],
            r"LoliHouse|AD(?:Audio|E(?:book|)|Music|Web)".to_string(),
            Vec::new(),
            HashMap::from([("NF".to_string(), "Netflix".to_string())]),
        );

        // P0-2：副标题偏移仅执行一次，绝不翻倍
        let offset_options = ParseOptions::cached(
            vec!["第 <> 集 >> EP+10".to_string()],
            vec![".mkv".to_string()],
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let p02 = build_meta_info(
            "Show 2024 1080p WEB-DL",
            Some("某剧 第1集"),
            &offset_options,
            true,
        );
        assert_eq!(p02.subtitle.as_deref(), Some("某剧 第11集"));
        assert_eq!(p02.begin_episode, Some(11));

        // #6a：小数片名 2.5 Dimensional Seduction
        let dec_title = build_meta_info(
            "2.5 Dimensional Seduction - 01 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dec_title.media_type, "电视剧");
        assert_eq!(
            dec_title.en_name.as_deref(),
            Some("2.5 Dimensional Seduction")
        );
        assert_eq!(dec_title.begin_episode, Some(1));

        // #6b：5.1 声道不吞正片集号，同时保留真正的小数集拦截
        let audio51 = build_meta_info(
            "Show.S01E01.5.1.1080p.WEB-DL.DDP5.1.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(audio51.begin_season, Some(1));
        assert_eq!(audio51.begin_episode, Some(1));
        assert_eq!(audio51.end_episode, None);

        let decimal_recap =
            build_meta_info("Show.Name.S01E13.5.1080p.WEB-DL.mkv", None, &options, true);
        assert_eq!(decimal_recap.begin_season, Some(1));
        assert_eq!(decimal_recap.begin_episode, None);

        // #6c：数字片名 86 与 91
        let eighty_six = build_meta_info("86 - Eighty Six - 01 [1080p].mkv", None, &options, true);
        assert_eq!(eighty_six.en_name.as_deref(), Some("86 - Eighty Six"));
        assert_eq!(eighty_six.begin_episode, Some(1));

        let ninety_one = build_meta_info("91 Days - 01 [1080p].mkv", None, &options, true);
        assert_eq!(ninety_one.en_name.as_deref(), Some("91 Days"));
        assert_eq!(ninety_one.begin_episode, Some(1));

        // #6d：方括号源 ID 不毁短动漫片名 + [doubanid=...] 支持
        for (title, expected_tmdb, expected_source) in [
            (
                "Show [tmdbid=12345] - 01 [1080p].mkv",
                Some(12345),
                Some(MediaSource::TheMovieDb),
            ),
            (
                "Show [bangumi=12345] - 01 [1080p].mkv",
                None,
                Some(MediaSource::Bangumi),
            ),
            (
                "Show [anilist=12345] - 01 [1080p].mkv",
                None,
                Some(MediaSource::AniList),
            ),
        ] {
            let m = build_meta_info(title, None, &options, true);
            assert_eq!(m.en_name.as_deref(), Some("Show"), "title: {title}");
            assert_eq!(m.begin_episode, Some(1), "title: {title}");
            assert_eq!(m.tmdbid, expected_tmdb, "title: {title}");
            assert_eq!(m.media_source, expected_source, "title: {title}");
            assert_eq!(m.media_id.as_deref(), Some("12345"), "title: {title}");
        }

        let douban_title = build_meta_info("Show [doubanid=3541415] S01E01", None, &options, true);
        assert_eq!(douban_title.en_name.as_deref(), Some("Show"));
        assert_eq!(douban_title.doubanid.as_deref(), Some("3541415"));
        assert_eq!(douban_title.media_source, Some(MediaSource::Douban));
        assert_eq!(douban_title.begin_season, Some(1));
        assert_eq!(douban_title.begin_episode, Some(1));

        let douban_path = build_meta_path(
            "/media/Show [doubanid=3541415]/Season 1/S01E01.mkv",
            &options,
        );
        assert_eq!(douban_path.en_name.as_deref(), Some("Show"));
        assert_eq!(douban_path.doubanid.as_deref(), Some("3541415"));

        // #6e：Specials 目录识别为第 0 季且不覆写剧名
        let specials = build_meta_path("/media/Frieren (2023)/Specials/01.mkv", &options);
        assert_eq!(specials.en_name.as_deref(), Some("Frieren"));
        assert_eq!(specials.year.as_deref(), Some("2023"));
        assert_eq!(specials.begin_season, Some(0));
        assert_eq!(specials.begin_episode, Some(1));

        // #12：小数集/SP 文件不覆写父目录片名 + apply_words/web_source 合并
        let dec_file = build_meta_path(
            "/downloads/[LoliHouse] Frieren [BDRip 1080p]/12.5.mkv",
            &options,
        );
        assert_eq!(dec_file.en_name.as_deref(), Some("Frieren"));
        assert_eq!(dec_file.begin_episode, None);

        let sp_file = build_meta_path(
            "/downloads/[LoliHouse] Frieren [BDRip 1080p]/SP01.mkv",
            &options,
        );
        assert_eq!(sp_file.en_name.as_deref(), Some("Frieren"));
        assert_eq!(sp_file.begin_episode, None);

        let nf_dir = build_meta_path(
            "/downloads/Show.S01.2025.2160p.NF.WEB-DL.H265-AnimeF@ADWeb/01.mkv",
            &options,
        );
        assert_eq!(nf_dir.web_source.as_deref(), Some("Netflix"));
        assert_eq!(nf_dir.resource_team.as_deref(), Some("ADWeb"));
        assert_eq!(nf_dir.begin_season, Some(1));
        assert_eq!(nf_dir.begin_episode, Some(1));

        // #13：短片名动漫、单文件 3+ 集区间、s=0/e=0、小数集片名清洗与混合合集
        for (title, expected_name, expected_ep, expected_end) in [
            ("[LoliHouse] Fate - 01 [1080p].mkv", "Fate", 1, None),
            ("[LoliHouse] Lain - 01 [1080p].mkv", "Lain", 1, None),
            ("[LoliHouse] Baki - 01 [1080p].mkv", "Baki", 1, None),
            ("[LoliHouse] Nana [01-47] [1080p].mkv", "Nana", 1, Some(47)),
            ("[LoliHouse] Show [01-12] [1080p].mkv", "Show", 1, Some(12)),
        ] {
            let m = build_meta_info(title, None, &options, true);
            assert_eq!(m.en_name.as_deref(), Some(expected_name), "title: {title}");
            assert_eq!(m.begin_episode, Some(expected_ep), "title: {title}");
            assert_eq!(m.end_episode, expected_end, "title: {title}");
        }

        let multi_ep = build_meta_info(
            "Show.S01E01-E03.2024.1080p.NF.WEB-DL.H265-ADWeb.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(multi_ep.begin_season, Some(1));
        assert_eq!(multi_ep.begin_episode, Some(1));
        assert_eq!(multi_ep.end_episode, Some(3));
        assert_eq!(multi_ep.total_episode, 3);

        let zero_se = build_meta_info(
            "Show {[tmdbid=12345;type=tv;s=0;e=0]} 1080p.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(zero_se.begin_season, Some(0));
        assert_eq!(zero_se.total_season, 1);
        assert_eq!(zero_se.begin_episode, Some(0));
        assert_eq!(zero_se.total_episode, 1);

        let frieren_125 = build_meta_info(
            "[LoliHouse] Frieren - 12.5 [WebRip 1080p HEVC].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(frieren_125.en_name.as_deref(), Some("Frieren"));
        assert_eq!(frieren_125.begin_episode, None);

        let frieren_005 = build_meta_info(
            "[LoliHouse] Frieren - 00.5 [WebRip 1080p HEVC].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(frieren_005.en_name.as_deref(), Some("Frieren"));
        assert_eq!(frieren_005.begin_season, None);
        assert_eq!(frieren_005.begin_episode, None);

        let mix_pack = build_meta_info("Show [1-12合集+OVA] 1080p", None, &options, true);
        assert_eq!(mix_pack.cn_name, None);
        assert_eq!(mix_pack.en_name.as_deref(), Some("Show"));
        assert_eq!(mix_pack.begin_episode, Some(1));
        assert_eq!(mix_pack.end_episode, Some(12));
        assert_eq!(mix_pack.total_episode, 12);

        // #17：第2期/第二季 第01话、两/〇、最终季、SP/OVA/OAD/NCOP、BDRIP、Se7en
        let frieren_sub = build_meta_info(
            "葬送的芙莉莲",
            Some("第2期 / 第二季 第01话"),
            &options,
            true,
        );
        assert_eq!(frieren_sub.begin_season, Some(2));
        assert_eq!(frieren_sub.begin_episode, Some(1));

        let liang = build_meta_info("唐朝诡事录 第两季 第01集", None, &options, true);
        assert_eq!(liang.cn_name.as_deref(), Some("唐朝诡事录"));
        assert_eq!(liang.begin_season, Some(2));
        assert_eq!(liang.begin_episode, Some(1));

        let ling_yi = build_meta_info("凡人修仙传 第〇一集", None, &options, true);
        assert_eq!(ling_yi.cn_name.as_deref(), Some("凡人修仙传"));
        assert_eq!(ling_yi.begin_episode, Some(1));

        let final_season = build_meta_info("进击的巨人 最终季 第1集", None, &options, true);
        assert_eq!(final_season.cn_name.as_deref(), Some("进击的巨人"));
        assert_eq!(final_season.begin_episode, Some(1));
        assert_eq!(final_season.media_type, "电视剧");

        for extra_title in [
            "[LoliHouse] Show - SP01 [BDRip 1080p].mkv",
            "[LoliHouse] Show - OVA [BDRip 1080p].mkv",
            "[LoliHouse] Show - OVA01 [BDRip 1080p].mkv",
            "[LoliHouse] Show - OAD02 [BDRip 1080p].mkv",
            "[LoliHouse] Show - NCOP01 [BDRip 1080p].mkv",
        ] {
            let m = build_meta_info(extra_title, None, &options, true);
            assert_eq!(m.en_name.as_deref(), Some("Show"), "title: {extra_title}");
            assert_eq!(
                m.resource_type.as_deref(),
                Some("BDRIP"),
                "title: {extra_title}"
            );
            assert_eq!(m.begin_episode, None, "title: {extra_title}");
        }

        let se7en = build_meta_info("Se7en 1995 1080p BluRay.mkv", None, &options, true);
        assert_eq!(se7en.en_name.as_deref(), Some("Se7en"));
        assert_eq!(se7en.year.as_deref(), Some("1995"));
    }

    /// 超长中文数字（20 个“一”）与负值转换不得发生整数溢出回绕或 panic。
    #[test]
    fn cn_number_overflow_and_negative_guards_do_not_wrap_or_panic() {
        let twenty_ones = "一".repeat(20);
        assert_eq!(super::cn_number_to_i64(&twenty_ones), None);
        assert_eq!(
            super::cn_number_to_i64(&format!("{}百", "一".repeat(18))),
            None
        );
        assert_eq!(super::i64_to_cn_number(-1), "-1");
        assert_eq!(super::i64_to_cn_number(-99), "-99");

        let options = ParseOptions::empty();
        let title = format!("某剧 第{twenty_ones}集");
        let parsed_title = build_meta_info(&title, None, &options, true);
        assert_eq!(parsed_title.begin_episode, None);

        let parsed_sub =
            build_meta_info("某剧", Some(&format!("第{twenty_ones}集")), &options, true);
        assert_eq!(parsed_sub.begin_episode, None);
    }

    /// 验证字幕组首尾空白、clean_anime_en_name 置空、重复 10bit 去重与 AC3.2.0 不误拆。
    #[test]
    fn meta_string_cleanup_regression_guards() {
        let options = ParseOptions::empty();

        // P0-4：首括号字幕组带空白须 trim，纯空白不得赋值给 resource_team
        let trimmed = build_meta_info(
            "[ LoliHouse ] 某番剧 - 01 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(trimmed.resource_team.as_deref(), Some("LoliHouse"));

        let blank_group = build_meta_info("[   ] 某番剧 - 01 [1080p].mkv", None, &options, true);
        assert_eq!(blank_group.resource_team, None);

        // P1-19 & P2-12：clean_anime_en_name 清洗后折叠连续空格；全噪声清洗结果为空时置 None
        assert_eq!(
            super::clean_anime_en_name("Foo   10bit   Bar"),
            "Foo 10bit Bar"
        );
        assert_eq!(super::clean_anime_en_name("Foo  S01  Bar"), "Foo Bar");
        assert_eq!(super::clean_anime_en_name("第1季"), "");
        assert_eq!(super::clean_anime_en_name("中文片名"), "");

        // 含纯中文英文槽位在清洗为空时不得残留脏值
        let cn_only = build_meta_info(
            "[LoliHouse] 葬送的芙莉莲 / 第1季 - 01 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(cn_only.en_name, None);

        // P2-12：重复 10bit 不得拼出 "H265 10bit 10bit" / "10bit 10bit"
        let dup_10bit = build_meta_info(
            "Sample.Movie.2026.2160p.WEB-DL.H265.10bit.10bit-GROUP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dup_10bit.video_encode.as_deref(), Some("H265 10bit"));

        let lead_dup_10bit = build_meta_info(
            "Sample.Movie.2026.2160p.WEB-DL.10bit.x265.10bit-GROUP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(lead_dup_10bit.video_encode.as_deref(), Some("x265 10bit"));

        // P2-12：AC3.2.0 / AC3.5.1 不得误拆成 "AC 3.2.0"，且 DDP5.1 仍拆为 "DDP 5.1"
        let ac3_20 = build_meta_info(
            "Sample.Movie.2026.1080p.WEB-DL.H264.AC3.2.0-GROUP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(ac3_20.audio_encode.as_deref(), Some("AC3 2.0"));

        let ac3_51 = build_meta_info(
            "Sample.Movie.2026.1080p.WEB-DL.H264.AC3.5.1-GROUP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(ac3_51.audio_encode.as_deref(), Some("AC3 5.1"));

        let ddp_51 = build_meta_info(
            "Sample.Movie.2026.1080p.WEB-DL.H264.DDP5.1-GROUP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(ddp_51.audio_encode.as_deref(), Some("DDP 5.1"));
    }

    /// 验证 4 位年份季号不被截断为 3 位，且不误伤 S1080/S2160 等非年份数字。
    #[test]
    fn supports_four_digit_year_seasons_without_truncation() {
        let options = ParseOptions::empty();

        let h6_2024 = build_meta_info(
            "H!6 S2024 2024 2160p WEB-DL H265 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(h6_2024.media_type, "电视剧");
        assert_eq!(h6_2024.begin_season, Some(2024));
        assert_eq!(h6_2024.year.as_deref(), Some("2024"));

        let h6_2025 = build_meta_info(
            "H!6 S2025 2025 2160p WEB-DL H265 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(h6_2025.begin_season, Some(2025));
        assert_eq!(h6_2025.year.as_deref(), Some("2025"));

        let sat_2026 = build_meta_info(
            "Hello Saturday S2026E47 2026 2160p WEB-DL H265 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(sat_2026.begin_season, Some(2026));
        assert_eq!(sat_2026.begin_episode, Some(47));
        assert_eq!(sat_2026.year.as_deref(), Some("2026"));

        let single_ep = build_meta_info(
            "Hello Saturday S2026E5 2026 2160p WEB-DL H265 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(single_ep.begin_season, Some(2026));
        assert_eq!(single_ep.begin_episode, Some(5));

        let tight_variant = build_meta_info(
            "Hello Saturday S2026E04Preview 2026 2160p WEB-DL H265-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(tight_variant.begin_season, Some(2026));
        assert_eq!(tight_variant.begin_episode, Some(4));
        assert_eq!(tight_variant.content_variant.as_deref(), Some("Preview"));

        // 非年份 4 位数字（如 S1080 / S2160）不得被误识别为季号或截断为 S108。
        let non_year = build_meta_info(
            "Sample Show S1080 2025 1080p WEB-DL H265-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(non_year.begin_season, None);

        // 目录名 Season 2025 直接解析与路径合并均应得到 2025 季。
        let season_dir = build_meta_info("Season 2025", None, &options, true);
        assert_eq!(season_dir.begin_season, Some(2025));

        let path_options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string()],
            String::new(),
            Vec::new(),
            HashMap::new(),
        );
        let path_meta = build_meta_path("/media/H!6/Season 2025/12.mkv", &path_options);
        assert_eq!(path_meta.begin_season, Some(2025));
        assert_eq!(path_meta.begin_episode, Some(12));
    }

    /// 验证 Phase 3 观众站 11,259 条红队压测检出的全部 P0/P1 修复。
    #[test]
    fn phase3_audiences_redteam_p0_p1_regressions() {
        let mut platforms = HashMap::new();
        platforms.insert("DISC".to_string(), "Discovery Channel".to_string());
        platforms.insert("AMZN".to_string(), "Amazon".to_string());
        platforms.insert("NF".to_string(), "Netflix".to_string());
        let options = ParseOptions::cached(
            Vec::new(),
            vec![".mkv".to_string()],
            String::new(),
            Vec::new(),
            platforms,
        );

        // 1. 裸 DISC 不再误判 part 并还原 Discovery Channel
        let disc = build_meta_info(
            "Beat Bobby Flay S45E02 1080p DISC WEB-DL AAC 2.0 H.264-RAWR",
            None,
            &options,
            true,
        );
        assert_eq!(disc.part, None);
        assert_eq!(disc.web_source.as_deref(), Some("Discovery Channel"));

        // 2. is_pinyin_like 收紧与描述前缀清洗
        let ranma = build_meta_info(
            "Ranma 1-2 S03E10 2024 1080p WEB-DL H264 AAC-GROUP",
            Some("乱马1/2 [第三季 第10集]"),
            &options,
            true,
        );
        assert_eq!(ranma.cn_name, None);

        let running_man = build_meta_info(
            "Running Man S01 2020 1080p friDay WEB-DL H264 AAC-DramaS@ADWeb",
            Some("韩综 Running Man / 런닝맨 20220123期-20240107期"),
            &options,
            true,
        );
        assert_eq!(running_man.cn_name, None);
        assert_eq!(running_man.en_name.as_deref(), Some("Running Man"));

        let shame = build_meta_info(
            "Shame 1968 1080p BluRay x264-GROUP",
            Some("羞耻 / Shame"),
            &options,
            true,
        );
        assert_eq!(shame.cn_name, None);

        let feizhi = build_meta_info(
            "Fei Zhi Bai Ke S01E180 2026 1080p WEB-DL H265-ADWeb",
            Some("[连载] 肥志百科 / Fei Zhi Bai Ke 第180集"),
            &options,
            true,
        );
        assert_eq!(feizhi.cn_name.as_deref(), Some("肥志百科"));

        let lingtian = build_meta_info(
            "Ling Tian Du Zun S01E10 2026 2160p WEB-DL H265-ADWeb",
            Some("[国创连载] 凌天独尊 / Ling Tian Du Zun 第10集"),
            &options,
            true,
        );
        assert_eq!(lingtian.cn_name.as_deref(), Some("凌天独尊"));

        // 3. 标准 SxxExx 美剧不被单集名中的 " - 8 " 劫持到动漫解析
        let chosen = build_meta_info(
            "The Chosen S06E06E07 00am - 8 30am 2160p AMZN WEB-DL DDP 5.1 H.265-FLUX",
            Some("拣选 第一季"),
            &options,
            true,
        );
        assert_eq!(chosen.kind, "video");
        assert_eq!(chosen.begin_season, Some(6));
        assert_eq!(chosen.begin_episode, Some(6));
        assert_eq!(chosen.end_episode, Some(7));
        assert_eq!(chosen.web_source.as_deref(), Some("Amazon"));
        assert_eq!(chosen.audio_encode.as_deref(), Some("DDP 5.1"));

        // 4. 副标题误判集合：星战译名不转 TV、Vol.1-9 Fin 不当集数、全季包星号备注不劫持
        let sw = build_meta_info(
            "Star Wars 1977 2160p DSNP WEB-DL DDP 5.1 H.265-FLUX",
            Some("星球大战 / 星球大战第四集：新希望"),
            &options,
            true,
        );
        assert_ne!(sw.media_type, "电视剧");
        assert_eq!(sw.begin_episode, None);

        let sw_ep6 = build_meta_info(
            "Star Wars: Episode VI - Return of the Jedi 1983 1080p BluRay x264-GROUP",
            Some("星球大战第六集：武士复仇"),
            &options,
            true,
        );
        assert_ne!(sw_ep6.media_type, "电视剧");
        assert_eq!(
            sw_ep6.en_name.as_deref(),
            Some("Star Wars: Episode Vi Return Of The Jedi")
        );

        let vol_bd = build_meta_info(
            "ReZero S01 2016 1080p BluRay AVC-GROUP",
            Some("从零开始 | Vol.1-9 Fin + CDx2"),
            &options,
            true,
        );
        assert_eq!(vol_bd.begin_episode, None);
        assert_eq!(vol_bd.end_episode, None);

        let star_note = build_meta_info(
            "Only You S2025 2010 2160p WEB-DL H265 AAC-ADWeb",
            Some("非你莫属 2025年度 全103期 *第25集为1080p* *酷喵TV*"),
            &options,
            true,
        );
        assert_eq!(star_note.begin_episode, None);
        assert_eq!(star_note.total_episode, 103);

        // 5. 音轨/技术区裸数字不转 TV，DDP 5.1H.264 粘连与 end_episode 防误吞
        let dd_plus = build_meta_info(
            "La bola negra 2026 1080p WEB-DL x26 DD+ 5.14-BAPTISTERIO",
            None,
            &options,
            true,
        );
        assert_ne!(dd_plus.media_type, "电视剧");
        assert_eq!(dd_plus.begin_episode, None);

        let glued = build_meta_info(
            "The Devils Plan S01 1080p NF WEB-DL DDP 5.1H.264-MARK",
            None,
            &options,
            true,
        );
        assert_eq!(glued.begin_episode, None);
        assert_eq!(glued.video_encode.as_deref(), Some("H264"));
        assert_eq!(glued.audio_encode.as_deref(), Some("DDP 5.1"));

        let top13 = build_meta_info(
            "The Voice 2011 S30E12 Live Top 13 1080p AMZN WEB-DL DDP 5.1 H.264-RAWR",
            None,
            &options,
            true,
        );
        assert_eq!(top13.begin_episode, Some(12));
        assert_eq!(top13.end_episode, None);

        let ep100 = build_meta_info(
            "Infinity and Beyond S06E01 100 2026 2160p MGTV WEB-DL H264 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(ep100.begin_episode, Some(1));
        assert_eq!(ep100.end_episode, None);
        assert_eq!(ep100.content_variant.as_deref(), Some("100"));

        // 6. 14TH 与 ZJTV-4K / CCTV-4K 不削空片名
        let doc_14th = build_meta_info(
            "14TH 2026 1080p NF WEB-DL DDP 5.1 H.264-FLUX",
            None,
            &options,
            true,
        );
        assert_eq!(doc_14th.en_name.as_deref(), Some("14th"));

        let zjtv = build_meta_info(
            "ZJTV-4K Irreplaceable 2026 S01 Complete 2160p WEB-DL H265-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(zjtv.en_name.as_deref(), Some("Irreplaceable"));
        assert_eq!(zjtv.resource_pix.as_deref(), Some("2160p"));

        // 7. UHD BluRay REMUX 词序、Season N SxxExx、4K Remastered、音轨与特效
        let uhd_order = build_meta_info(
            "Sample Movie 2024 2160p BluRay Remux UHD HEVC-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(uhd_order.resource_type.as_deref(), Some("UHD BluRay REMUX"));

        let good_partner = build_meta_info(
            "Good Partner Season 2 S01E05 2026 1080p WEB-DL H264 AAC-ADWeb",
            None,
            &options,
            true,
        );
        assert_eq!(good_partner.begin_season, Some(2));
        assert_eq!(good_partner.begin_episode, Some(5));
        assert_eq!(good_partner.en_name.as_deref(), Some("Good Partner"));

        let remastered = build_meta_info(
            "A Better Tomorrow 1986 4K Remastered 1080p Blu-ray AVC DTS-HD 7.1-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(remastered.resource_pix.as_deref(), Some("1080p"));

        let ddpa = build_meta_info(
            "Nocturne S01E01 2026 2160p ATVP WEB-DL DDPA 5.1 H.265-FLUX",
            None,
            &options,
            true,
        );
        assert_eq!(ddpa.audio_encode.as_deref(), Some("DDPA 5.1"));

        let dtsx_colon = build_meta_info(
            "Movie 2024 2160p BluRay HEVC DTS:X 7.1-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(dtsx_colon.audio_encode.as_deref(), Some("DTS:X 7.1"));

        let dtsx_dash = build_meta_info(
            "Movie 2024 2160p BluRay HEVC DTS-X 7.1-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(dtsx_dash.audio_encode.as_deref(), Some("DTS-X 7.1"));

        let hdma = build_meta_info(
            "Roots 1977 1080p Blu-ray AVC DTS-HDMA 2.0-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(hdma.audio_encode.as_deref(), Some("DTS-HDMA 2.0"));

        let hdma51 = build_meta_info(
            "Movie 2024 1080p Blu-ray AVC DTS-HDMA5.1-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(hdma51.audio_encode.as_deref(), Some("DTS-HDMA 5.1"));

        let pcm = build_meta_info(
            "Movie 1963 1080p BluRay AVC PCM 1.0-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(pcm.audio_encode.as_deref(), Some("PCM 1.0"));

        let mp2 = build_meta_info("Doc 2024 1080p HDTV H264 MP2-GROUP", None, &options, true);
        assert_eq!(mp2.audio_encode.as_deref(), Some("MP2"));

        let frds_ac3 = build_meta_info(
            "9-1-1 S01 2018 1080p BluRay x265 10bit AC3￡cXcY@FRDS",
            None,
            &options,
            true,
        );
        assert_eq!(frds_ac3.audio_encode.as_deref(), Some("AC3"));

        let dvhdr = build_meta_info(
            "Movie 2025 2160p WEB-DL DVHDR10+ H265-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(dvhdr.resource_effect.as_deref(), Some("HDR10+ DV"));

        let stereo = build_meta_info(
            "Movie 2020 1080p BluRay 2D+3D AVC-GROUP",
            None,
            &options,
            true,
        );
        assert_eq!(stereo.resource_effect.as_deref(), Some("3D"));
    }

    #[test]
    fn dual_hardening_part_bluray_brackets_idempotence_and_subtitles() {
        let mut platforms = HashMap::new();
        platforms.insert("MGTV".to_string(), "MGTV".to_string());
        let rg = build_release_group_regex(r"ADWeb|Audies|WiKi|LoliHouse|ANi|SweetSub|VCB-Studio");
        let options = ParseOptions {
            custom_words: Default::default(),
            media_exts: [".mkv", ".mp4", ".srt", ".ass"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            release_group_regex: rg,
            customization_regex: None,
            content_variant_rules: Default::default(),
            streaming_platforms: std::sync::Arc::new(platforms),
        };

        // 1. 中文上下集 part
        let up = build_meta_info(
            "现在就出发 第四季 第03期上 2160p.WEB-DL-ADWeb.mkv",
            None,
            &options,
            true,
        );
        let down = build_meta_info(
            "现在就出发 第四季 第03期下 2160p.WEB-DL-ADWeb.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(up.begin_season, Some(4));
        assert_eq!(up.begin_episode, Some(3));
        assert_eq!(up.part.as_deref(), Some("Part1"));
        assert_eq!(down.part.as_deref(), Some("Part2"));

        // 2. 蓝光原盘目录 BREAKING_BAD_S01D02
        let bdmv = build_meta_info("BREAKING_BAD_S01D02", None, &options, true);
        assert_eq!(bdmv.en_name.as_deref(), Some("Breaking Bad"));
        assert_eq!(bdmv.begin_season, Some(1));
        assert_eq!(bdmv.part.as_deref(), Some("Disc2"));
        assert_eq!(bdmv.media_type, "电视剧");

        // 3. [2160p] [100] 不误走 MetaAnime 丢平台与音轨
        let variety_100 = build_meta_info(
            "声生不息 - S06E01 - [2160p] [100].MGTV.WEB-DL.H265.DDP.2.0-ADWeb.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(variety_100.kind, "video");
        assert_eq!(variety_100.web_source.as_deref(), Some("MGTV"));
        assert_eq!(variety_100.audio_encode.as_deref(), Some("DDP 2.0"));
        assert_eq!(variety_100.content_variant.as_deref(), Some("100"));

        // 4. [Oshi no Ko] 与 【我推的孩子】 保留技术字段
        let oshi = build_meta_info(
            "[Oshi no Ko] S01E01 1080p WEB-DL H265.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(oshi.en_name.as_deref(), Some("Oshi No Ko"));
        assert_eq!(oshi.resource_type.as_deref(), Some("WEB-DL"));
        assert_eq!(oshi.video_encode.as_deref(), Some("H265"));

        let oshi_cn = build_meta_path(
            "/tv/【我推的孩子】 (2023)/Season 01/【我推的孩子】 - S01E01 - [1080p].WEB-DL.H265.mkv",
            &options,
        );
        assert_eq!(oshi_cn.cn_name.as_deref(), Some("我推的孩子"));
        assert_eq!(oshi_cn.resource_pix.as_deref(), Some("1080p"));
        assert_eq!(oshi_cn.resource_type.as_deref(), Some("WEB-DL"));
        assert_eq!(oshi_cn.video_encode.as_deref(), Some("H265"));

        // 5. [ANi] One Piece 航海王 & [LoliHouse] 葬送的芙莉莲 - 12.5 & Mob Psycho 100
        let one_piece = build_meta_info(
            "[ANi] One Piece 航海王 - 1120 [1080P][Baha][WEB-DL][AAC AVC][CHT].mp4",
            None,
            &options,
            true,
        );
        assert_eq!(one_piece.cn_name.as_deref(), Some("航海王"));
        assert_eq!(one_piece.en_name.as_deref(), Some("One Piece"));
        assert_eq!(one_piece.begin_episode, Some(1120));

        let frieren = build_meta_info(
            "[LoliHouse] 葬送的芙莉莲 - 12.5 [1080p].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(frieren.cn_name.as_deref(), Some("葬送的芙莉莲"));
        assert_eq!(frieren.begin_episode, None);

        let mob = build_meta_info("Mob Psycho 100 [01][1080p].mkv", None, &options, true);
        assert_eq!(mob.en_name.as_deref(), Some("Mob Psycho 100"));
        assert_eq!(mob.begin_episode, Some(1));

        // 6. 二次整理幂等：-WiKi-Part1 / DoVi.HDR10Plus / .DIY. / 末尾 {tmdb-ID} / 字幕后缀 / Ma10p
        let part_rg = build_meta_info(
            "泰坦尼克号 (1997) {tmdb-597} - [2160p].UHD.BluRay.x265.10bit-WiKi-Part1.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(part_rg.resource_team.as_deref(), Some("WiKi"));
        assert_eq!(part_rg.part.as_deref(), Some("Part1"));

        let eff1 = build_meta_info(
            "Movie.2025.2160p.WEB-DL.DoVi.HDR10Plus.H265-ADWeb.mkv",
            None,
            &options,
            true,
        );
        let eff2 = build_meta_info(
            "Movie.2025.2160p.WEB-DL.HDR10Plus.DoVi.H265-ADWeb.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(eff1.resource_effect, eff2.resource_effect);
        assert_eq!(eff1.resource_effect.as_deref(), Some("HDR10Plus DoVi"));

        let diy = build_meta_info(
            "Show.2025.2160p.UHD.BluRay.REMUX.DIY.x265-Audies.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(diy.resource_type.as_deref(), Some("UHD BluRay REMUX DIY"));

        let multi_tmdb = find_explicit_metainfo("片名 {tmdb-99999} (2025) {tmdb-11111}");
        assert_eq!(multi_tmdb.tmdbid.as_deref(), Some("11111"));

        let sub_chi = build_meta_path(
            "/tv/大侦探 (2016) {tmdb-71546}/Season 10/大侦探 - S10E01 - [2160p] [Airport].default.chi.zh-cn.ass",
            &options,
        );
        assert_eq!(sub_chi.content_variant.as_deref(), Some("Airport"));

        let ma10p = build_meta_info(
            "[VCB-Studio] Jujutsu Kaisen [01][Ma10p_1080p][x265_flac].mkv",
            None,
            &options,
            true,
        );
        assert_eq!(ma10p.video_bit.as_deref(), Some("10bit"));
    }

    #[test]
    fn fixes_audit_p0_p1_glued_dot_codec_diy_codecs_and_epsilon() {
        let options = ParseOptions::cached_from_input(super::super::ParseOptionsInput {
            release_groups: "ADWeb|FRDS|CMCT|EPSiLON".to_string(),
            ..Default::default()
        });

        // 1. DDP5.1H.264 粘连拆分（去多余 \b）
        let glued = build_meta_info(
            "Glued.Codec.S01E01.2024.1080p.WEB-DL.DDP5.1H.264-ADWeb.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(glued.audio_encode.as_deref(), Some("DDP 5.1"));
        assert_eq!(glued.video_encode.as_deref(), Some("H264"));

        // 2. x.265 / x.264 及 10bit.x.265 大小写统一
        let dot_x265 = build_meta_info(
            "Dot.Codec.2024.1080p.BluRay.x.265.10bit.AAC-FRDS.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dot_x265.video_encode.as_deref(), Some("x265 10bit"));
        assert_eq!(dot_x265.video_bit.as_deref(), Some("10bit"));

        let dot_x264 = build_meta_info(
            "Dot.Codec.2024.1080p.BluRay.x.264.AC3-CMCT.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(dot_x264.video_encode.as_deref(), Some("x264"));

        let pre_bit_x265 = build_meta_info(
            "Dot.Codec.2024.1080p.BluRay.10bit.x.265.AAC-FRDS.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(pre_bit_x265.video_encode.as_deref(), Some("x265 10bit"));

        // 3. EPSiLON 官组
        let epsilon = build_meta_info(
            "The.Dark.Knight.2008.2160p.UHD.BluRay.REMUX.HEVC.HDR.DTS-HD.MA.5.1-EPSiLON.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(epsilon.resource_team.as_deref(), Some("EPSiLON"));

        // 4. Blu-ray.UHD.DIY 词序
        let bd_uhd_diy = build_meta_info(
            "Top.Gun.Maverick.2022.2160p.Blu-ray.UHD.DIY.HEVC.TrueHD.7.1.Atmos-Group.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(bd_uhd_diy.resource_type.as_deref(), Some("UHD BluRay DIY"));

        // 5. VP9 / MP3 / ALAC / EAC3 幂等回读且不误伤普通片名
        let vp9_eac3 = build_meta_info(
            "Movie.2024.1080p.WEB-DL.VP9.10bit.EAC3.5.1-GRP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(vp9_eac3.video_encode.as_deref(), Some("VP9 10bit"));
        assert_eq!(vp9_eac3.video_bit.as_deref(), Some("10bit"));
        assert_eq!(vp9_eac3.audio_encode.as_deref(), Some("EAC3 5.1"));

        let mp3 = build_meta_info(
            "Movie.2024.1080p.WEB-DL.H264.MP3.2.0-GRP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(mp3.audio_encode.as_deref(), Some("MP3 2.0"));

        let alac = build_meta_info(
            "Movie.2024.1080p.WEB-DL.H264.ALAC.2.0-GRP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(alac.audio_encode.as_deref(), Some("ALAC 2.0"));

        let title_guard = build_meta_info(
            "VP9.Documentary.2024.1080p.WEB-DL.H264.AAC-GRP.mkv",
            None,
            &options,
            true,
        );
        assert_eq!(title_guard.en_name.as_deref(), Some("Vp9 Documentary"));
        assert_eq!(title_guard.video_encode.as_deref(), Some("H264"));
    }
}
