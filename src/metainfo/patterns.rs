use super::regex::{Regex, RegexBuilder};
use once_cell::sync::Lazy;

// 分辨率标签中的 p/i 不是集数证据，仍保留数字、罗马数字、范围和 v2 集号。
pub(super) static ANIME_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"【(?!\d+[PI]】)[+0-9XVPI-]+】\s*【")
        .case_insensitive(true)
        .build()
        .unwrap()
});
// 跟在其他括号后的独立数字/范围/修订集号（排除年份和裸分辨率数字），后面可直接接标题文本。
pub(super) static ANIME_STANDALONE_EPISODE_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"[\]】]\s*[\[【](?!(?:(?:19|20)\d{2}|480|576|720|1080|1440|2160|4320)[\]】])\d{1,4}(?:-\d{1,4}|v\d+)?[\]】]",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_DASH_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"\s+-\s+[\dv]{1,4}\s+")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static EXPLICIT_VIDEO_SE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<![A-Za-z0-9])S\d{1,4}E\d{1,4}(?![0-9])")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static LEADING_CHANNEL_PIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:[A-Z]{1,4}TV|PTS|JADE|AOD|CHC)[\s._\-]+([248]K|UHD|FHD|HD)(?=[\s._\-])")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static CHANNEL_CODEC_GLUE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<=[0-9]\.[0-9])(?=[HhXx]\.?26[45](?![0-9]))")
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_VOLUME_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<![A-Za-z0-9])(?:Vol(?:ume)?|Disc|Disk|BD|DVD|CD|Part|Pt)[\s._\-]*$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DESCRIPTION_TITLE_PREFIX_NOISE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"^(?:",
        r"连载中?|連載中?|完结|完結|更新中?|",
        r"日漫|国创|國創|国漫|國漫|美漫|动漫|動漫|动画|動畫|新番|番剧|番劇|",
        r"韩综|韓綜|日综|日綜|台综|台綜|港综|港綜|陆综|陸綜|美综|美綜|英综|英綜|泰综|泰綜|国综|國綜|综艺|綜藝|",
        r"韩剧|韓劇|日剧|日劇|美剧|美劇|英剧|英劇|泰剧|泰劇|国剧|國劇|陆剧|陸劇|港剧|港劇|台剧|台劇|",
        r"纪录片|紀錄片|电影|電影|电视剧|電視劇|剧场版|劇場版|原盘|原盤|合集|全集|",
        r"(?:国创|國創|日漫|国漫|國漫|动画|動畫|动漫|動漫|新番)(?:连载|連載|完结|完結|合集|全集)|",
        r"[^\s/|｜]{1,8}(?:卫视|衛視|纪实|紀實|频道|頻道|电视台|電視台)|CCTV.*|TVB.*",
        r")$"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static VIDEO_SEASON_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"S\d{2}\s*-\s*S\d{2}|S\d{2}|\s+S\d{1,2}|EP?\d{2,4}\s*-\s*EP?\d{2,4}|EP?\d{2,4}|\s+EP?\d{1,4}",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_SQUARE_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"\[(?!\d+[PI]])[+0-9XVPI-]+]\s*\[")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static BRACED_METAINFO_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<={\[)([\W\w]+)(?=]})").unwrap());
pub(super) static BRACED_TMDBID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=tmdbid=)(\s*\d*\s*)(?=;|$)").unwrap());
pub(super) static BRACED_DOUBANID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=doubanid=)(\s*\d*\s*)(?=;|$)").unwrap());
pub(super) static BRACED_BANGUMIID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=bangumiid=)(\s*\d*\s*)(?=;|$)").unwrap());
pub(super) static BRACED_ANILISTID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=anilistid=)(\s*\d*\s*)(?=;|$)").unwrap());
pub(super) static BRACED_TYPE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=type=)(\w+)").unwrap());
pub(super) static BRACED_EPISODE_GROUP_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?:^|;)g=([0-9a-fA-F]+)(?=;|$)").unwrap());
pub(super) static BRACED_BEGIN_SEASON_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=s=)(\d+)").unwrap());
pub(super) static BRACED_END_SEASON_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=s=\d+-)(\d+)").unwrap());
pub(super) static BRACED_BEGIN_EPISODE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=e=)(\d+)").unwrap());
pub(super) static BRACED_END_EPISODE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<=e=\d+-)(\d+)").unwrap());
pub(super) static EMBY_TMDB_RE_LIST: Lazy<Vec<Regex>> = Lazy::new(|| {
    vec![
        Regex::new(r"\[tmdbid[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\[tmdb[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\{tmdbid[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"\{tmdb[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"(?i)\(tmdbid[=\-]\s*(\d+)\s*\)").unwrap(),
        Regex::new(r"(?i)\(tmdb[=\-]\s*(\d+)\s*\)").unwrap(),
    ]
});
pub(super) static DOUBAN_ID_RE_LIST: Lazy<Vec<Regex>> = Lazy::new(|| {
    vec![
        Regex::new(r"(?i)\[doubanid[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"(?i)\[douban[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"(?i)\{doubanid[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"(?i)\{douban[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"(?i)\(doubanid[=\-]\s*(\d+)\s*\)").unwrap(),
        Regex::new(r"(?i)\(douban[=\-]\s*(\d+)\s*\)").unwrap(),
    ]
});
pub(super) static BANGUMI_ID_RE_LIST: Lazy<Vec<Regex>> = Lazy::new(|| {
    vec![
        Regex::new(r"\[bangumiid[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\[bangumi[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\{bangumiid[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"\{bangumi[=\-]\s*(\d*)\s*\}").unwrap(),
    ]
});
pub(super) static ANILIST_ID_RE_LIST: Lazy<Vec<Regex>> = Lazy::new(|| {
    vec![
        Regex::new(r"\[anilistid[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\[anilist[=\-]\s*(\d*)\s*\]").unwrap(),
        Regex::new(r"\{anilistid[=\-]\s*(\d*)\s*\}").unwrap(),
        Regex::new(r"\{anilist[=\-]\s*(\d*)\s*\}").unwrap(),
    ]
});
pub(super) static SEASON_FULL_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:Season\s+|S)(\d{1,3}|(?:19|20)\d{2}|2100)$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static FIRST_BRACKET_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[\[【](.+?)[\]】]").unwrap());
pub(super) static LEADING_META_AFTER_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"^[\s._\-]*(?:$|S\d{1,4}(?:E\d{1,4})?|EP?\d{1,4}|\(?(?:19|20)\d{2}\)?|(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K)(?=$|[\s._\-\[()])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static SEASON_DISC_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])S(?P<season>\d{1,2})[\s._\-]?D(?P<disc>0?[1-9]\d?)(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static CN_EPISODE_PART_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"第\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[期集话話幕]\s*",
        r"(?:[（(\[【]\s*(?P<br>[上中下])\s*[）)\]】]|(?P<bare>[上中下])(?:[集篇部])?(?=$|[\s._\-\[\]()【】（）,，|｜/]))"
    ))
    .unwrap()
});
pub(super) static BRACKET_CONTENT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\[【](.+?)[\]】]").unwrap());
pub(super) static BRACKET_DOT_TITLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[A-Za-z]+\..+(?:19|20)\d{2}").unwrap());
pub(super) static BRACKET_RESOURCE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?:2160|1080|720|480)[PIpi]|4K|UHD|Blu[\-.]?ray|REMUX|WEB[\-.]?DL|HDTV")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static YEAR_RANGE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"([\s.]+)(\d{4})-(\d{4})").unwrap());
pub(super) static FILE_SIZE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"[0-9.]+\s*[MGT]i?B(?![A-Z]+)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DATE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\d{4}[\s._-]\d{1,2}[\s._-]\d{1,2}").unwrap());
pub(super) static CRC32_BRACKET_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[([0-9A-Fa-f]{8})\]|\(([0-9A-Fa-f]{8})\)|【([0-9A-Fa-f]{8})】").unwrap()
});
pub(super) static DIY_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<![A-Za-z0-9])DIY(?![A-Za-z0-9])")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DIY_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"-DIY@|Blu[\s._\-]?Ray(?:[\s._\-]+(?:UHD|REMUX)){0,2}[\s._\-]+DIY(?=$|[\s._\-\[\]()【】])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static SPACE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").unwrap());
pub(super) static SEASON_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"SEASON$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SEASON_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"S((?:19|20)\d{2}|2100|\d{3})(?!\d)|^S(\d{1,3}|(?:19|20)\d{2}|2100)$|S(\d{1,3}|(?:19|20)\d{2}|2100)E",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static EPISODE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"EP?(\d{2,4})$|^EP?(\d{1,4})$|^S(?:\d{1,2}|(?:19|20)\d{2}|2100)EP?(\d{1,4})$|S(?:\d{1,2}|(?:19|20)\d{2}|2100)EP?(\d{1,4})",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
/// 整词匹配显式 SxxEyy/Exx/EPxx 季集标记，避免非季集子串误清空前置裸数字集号猜测。
pub(super) static EXPLICIT_EPISODE_OVERRIDE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:S(?:\d{1,2}|(?:19|20)\d{2}|2100))?EP?\d{1,4}(?:-?EP?\d{1,4})*$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static PART_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(^PART[0-9ABI]{0,2}$|^CD[0-9]{0,2}$|^DVD[0-9]{0,2}$|^DISK[0-9]{0,2}$|^DISC[0-9]{0,2}$)",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ROMAN_NUMERALS_PATTERN: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?=[MDCLXVI])M*(C[MD]|D?C{0,3})(X[CL]|L?X{0,3})(I[XV]|V?I{0,3})$").unwrap()
});
pub(super) static SOURCE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(^BLURAY$|^HDTV$|^UHDTV$|^HDDVD$|^WEBRIP$|^DVDRIP$|^BDRIP$|^BLU$|^WEB$|^BD$|^HDRip$|^REMUX$|^UHD$)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static EFFECT_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(^SDR$|^HDR\d*$|^HDRVIVID$|^DOLBYVISION$|^DOLBY$|^DOVI$|^DV$|^3D$|^2D\+3D$|^3D\+2D$|^DVHDR10(\+|Plus|P)?$|^REPACK$|^HLG$|^HDR10(\+|Plus)$|^HDR10P$|^VIVID$|^EDR$|^HQ$)",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static RESOURCES_TYPE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(^BLURAY$|^HDTV$|^UHDTV$|^HDDVD$|^WEBRIP$|^DVDRIP$|^BDRIP$|^BLU$|^WEB$|^BD$|^HDRip$|^REMUX$|^UHD$)|(^SDR$|^HDR\d*$|^HDRVIVID$|^DOLBYVISION$|^DOLBY$|^DOVI$|^DV$|^3D$|^2D\+3D$|^3D\+2D$|^DVHDR10(\+|Plus|P)?$|^REPACK$|^HLG$|^HDR10(\+|Plus)$|^HDR10P$|^VIVID$|^EDR$|^HQ$)",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static NAME_NO_CHINESE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r".*版|.*字幕")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static NAME_MOVIE_WORDS_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"剧场版|劇場版|电影版|電影版")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static NAME_NOSTRING_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"^PTS|^JADE|^AOD|^CHC|^[A-Z]{1,4}TV[\-0-9UVHDK]*|\d{1,2}th\s+(?:Anniversary|Edition|Season|年)|\d{1,2}bit|IMAX|^3D|\s+3D|\s+DC$|\s+Bonus[\s._\-]+Disc$|[第\s共]+[0-9一二三四五六七八九十两兩〇\-\s]+季|[第\s共]+[0-9一二三四五六七八九十百零两兩〇\-\s]+[集话話]|连载|日剧|美剧|电视剧|动画片|动漫|欧美|西德|日韩|超高清|高清|无水印|下载|蓝光|翡翠台|梦幻天堂·龙网|★?\d*月?新番|最[终終]季|合集|[多中国英葡法俄日韩德意西印泰台港粤双文语简繁体特效内封官译外挂]+字幕|版本|出品|台版|港版|\w+字幕组|\w+字幕社|未删减版|UNCUT$|UNRATE$|WITH EXTRAS$|RERIP$|SUBBED$|PROPER$|REPACK$|SEASON$|EPISODE$|Complete$|Extended$|Extended Version$|S(?:(?:19|20)\d{2}|2100)\s*-\s*S(?:(?:19|20)\d{2}|2100)|S(?:(?:19|20)\d{2}|2100)|S\d{2}\s*-\s*S\d{2}|S\d{2}|\s+S\d{1,2}|EP?\d{2,4}\s*-\s*EP?\d{2,4}|EP?\d{2,4}|\s+EP?\d{1,4}|CD[\s.]*[1-9]|DVD[\s.]*[1-9]|DISK[\s.]*[1-9]|DISC[\s.]*[1-9]|[248]K|\d{3,4}[PIX]+|CD[\s.]*[1-9]|DVD[\s.]*[1-9]|DISK[\s.]*[1-9]|DISC[\s.]*[1-9]|\s+GB",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static RESOURCES_PIX_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^[SBUHD]*(\d{3,4}[PI]+)|\d{3,4}X(\d{3,4})")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static RESOURCES_PIX_PATTERN2: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(^[248]+K)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static VIDEO_ENCODE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(^(H26[45])$|^(x26[45])$|^AVC$|^HEVC$|^VC\d?$|^MPEG\d?$|^Xvid$|^DivX$|^AV1$|^VP9$|^HDR\d*$|^AVS(\+|[23])$)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static AUDIO_ENCODE_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(^DTS:?X$|^DTS\d?$|^DTSHD$|^DTSHDMA$|^HDMA\d?$|^Atmos$|^TrueHD\d?$|^EAC3$|^AC3$|^\dAudios?$|^DDPA\d?$|^DDP\d?$|^DD\+\d?$|^DD\d?$|^LPCM\d?$|^PCM\d?$|^MP2\d?$|^MP3$|^AAC\d?$|^FLAC\d?$|^ALAC\d?$|^HD\d?$|^MA\d?$|^HR\d?$|^Opus\d?$|^Vorbis\d?$|^AV[3S]A$)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static FPS_PATTERN: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(\d{2,3})(?=FPS)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static VIDEO_BIT_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(?:(?P<bit>8|10|12|16)[\s._-]*bits?|(?:Ma|Hi)(?P<profile_bit>8|10|12)p?)(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static TITLE_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"\bEpisode\s+(\d{1,4})(?!\d)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_SEASON_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<!(?:不包含|不包括|不含)\s*)(?<![全共]\s*)(?:第|[\s\[【])\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*(?:季?\s*[-~～–—至]\s*第?\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*)?季")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_SEASON_ALL_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"[全共]\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*季")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_FINAL_SEASON_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"最[终終]季|(?<![A-Za-z0-9])Final[\s._-]+Season(?![A-Za-z0-9])")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_JP_SEASON_PERIOD_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<!(?:不包含|不包括|不含)\s*)(?<![全共]\s*)第\s*([0-9一二三四五六七八九十百零两兩〇弐参]+)\s*(?:期?\s*[-~～–—至]\s*第?\s*([0-9一二三四五六七八九十百零两兩〇弐参]+)\s*)?期(?!\s*[全共](?![0-9一二三四五六七八九十百零两兩〇弐参]))")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static JAPANESE_KANA_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\u{3040}-\u{30ff}]").unwrap());
pub(super) static SUBTITLE_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<!(?:不包含|不包括|不含)\s*)(?<![全共]\s*)(?:第|[\s\[【])\s*(?:EP?)?([0-9一二三四五六七八九十百零两兩〇]+)\s*(?:[集话話期幕]?\s*[-~～–—至]\s*第?\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*)?([集话話期幕])(?!\s*全(?![0-9一二三四五六七八九十百零两兩〇]))")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_EPISODE_ALL_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"([0-9一二三四五六七八九十百零两兩〇]+)\s*集\s*全|[全共]\s*([0-9一二三四五六七八九十百零两兩〇]+)\s*[集话話期幕]")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_EPISODE_RANGE_FIN_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<!\d)\[?\s*(\d{1,4})\s*[-~～–—至]\s*(\d{1,4})\s*(?:(?:Fin|End)(?![a-z0-9])|完[结結](?![\u{4e00}-\u{9fff}]))(?:\s*\](?!\d)|(?!\s*(?:\]\d|\d))\s*)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SUBTITLE_BRACKET_EPISODE_RANGE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?<!\d)[\[【]\s*(\d{1,4})\s*[-~～–—至]\s*(\d{1,4})\s*(?:(?:Fin|End)(?![a-z0-9])|完[结結])?\s*[\]】](?!\d)")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DESCRIPTION_INFO_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?:剧情简介|劇情簡介|类型|類型|主演|演员|演員|导演|導演|编剧|編劇|简介|簡介|剧情|劇情|备注|備註|豆瓣|上映|首播)\s*[:：]")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DESCRIPTION_NOISE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"预计|預計|计划|計劃|每周|每週|将于|將於|下周|下週|预告|預告|另见|另見|另附|附赠|附贈|前情|回顾|回顧|剧情|劇情|简介|簡介|播出进度|更新至|更新到")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DIY_NEGATION_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"(?:非|没有|沒有|无|無|未|无需|無需|不含|禁止|\bno|\bnot|\bnon[- ]?)\s*$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static DESCRIPTION_SPLIT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\s/|]+").unwrap());
pub(super) static ANIME_NAME_NOSTRING_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"S(?:(?:19|20)\d{2}|2100)\s*-\s*S(?:(?:19|20)\d{2}|2100)|S(?:(?:19|20)\d{2}|2100)|S\d{2}\s*-\s*S\d{2}|S\d{2}|\s+S\d{1,2}|EP?\d{2,4}\s*-\s*EP?\d{2,4}|EP?\d{2,4}|\s+EP?\d{1,4}|\s+GB").case_insensitive(true).build().unwrap()
});
pub(super) static ANIME_CATEGORY_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"[动漫画纪录片电影视连续剧集日美韩中港台海外亚洲华语大陆综艺原盘高清]{2,}|(?<![A-Za-z0-9])(?:TV|Animations?|Movies?|Documentar(?:y|ies)?|Anime)(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_RESOURCE_TYPE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(WEB[\s._-]?DL|WEB[\s._-]?RIP|BD[\s._-]?RIP)(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_INVALID_TEAM_TECH_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"^(?:",
        r"WEB[\s._-]?DL|WEB[\s._-]?RIP|WEB|BD[\s._-]?RIP|BDRemux|Blu[\s._-]?Ray|BD|",
        r"DVD|DVDRip|HDTV|UHDTV|HDRip|REMUX|UHD|SDTV|TVRip|RAWS?|",
        r"\d{3,4}[pi]|[248]K|\d{3,4}x\d{3,4}|FHD|QHD|",
        r"H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|VC-?1|MPEG-?[24]?|Xvid|DivX|",
        r"\d{1,2}[\s._-]*bits?|Hi10P?|Ma10p|\d{2,3}fps|VFR|CFR|",
        r"HDR\d*|HDR10\+|HDR10P|HDR10Plus|HDRVivid|Dolby|Dolby[\s._-]?Vision|DoVi|DV|HLG|SDR|3D|HQ|",
        r"AAC\d*|FLAC|AC3|EAC3|DDP\d*|DD\+\d*|DD\d*|DTS|DTS-?HD|MA|HR|TrueHD|Atmos|LPCM|OPUS|Vorbis|MP3|ALAC|",
        r"\d\.\d|\dAudios?|MP4|MKV|AVI|TS|ASS(?:x\d+)?|SRT|PGS|SUP|SUB|SSA|VTT|",
        r"REPACK|PROPER|RERIP|UNCUT|EXTENDED|INTERNAL|COMPLETE|BATCH|COLLECTION|",
        r"S(?:\d{1,3}|(?:19|20)\d{2}|2100)(?:E\d{1,4})?|EP?\d{1,4}|OVA|OAD|SP|NCOP\d*|NCED\d*|PV\d*|CM\d*|v\d{1,2}|FIN|END|",
        r"CHS|CHT|SC|TC|GB|BIG5|JPSC|JPTC|JP|JPN|EN|ENG|CN|ZH|UTF8|TV|TV\s+Series|Anime|Movie|Animations?|",
        r"(?=[0-9A-Fa-f]{8}$)(?=.*[0-9])(?=.*[A-Fa-f])[0-9A-Fa-f]{8}",
        r")$"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_INVALID_TEAM_CN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"^[★☆\s]*(?:",
        r"(?:\d{2,4}年)?(?:\d{1,2}月|月)?新?番|",
        r"(?:\d{2,4}年)?(?:[国國][创創]|[国國]漫|日漫|美漫|日[剧劇]|美[剧劇]|[韩韓][剧劇]|[国國][剧劇]|港[剧劇]|台[剧劇]|[动動][画畫]片?|[动動]漫|番[剧劇]|[综綜][艺藝]|[纪紀][录錄]片)(?:[连連][载載]|合集|全集|完[结結])?|",
        r"(?:[国國][创創]|[国國]漫|日漫|美漫|[动動][画畫]|[动動]漫|新番)?(?:[连連][载載]中?|更新中?|已?完[结結]|[剧劇][场場]版|特[别別]篇|[总總]集篇|番外|特典|合集|全集|全\d+[集话話期])|",
        r"(?:[简簡]繁|[简簡][体體]|繁[体體]|[简簡]中|繁中|[简簡]日|繁日|中日|中英|[双雙][语語]|多[语語]|中文|[国國][语語]|[粤粵][语語]|日[语語]|[国國][粤粵]|[国國]英|[国國]配|官[译譯]|特效|",
        r"[内內]封|[内內]嵌|外[挂掛]|字幕|中字|[无無]字|生肉|熟肉|[简簡]|繁){2,}|",
        r"招募.*",
        r")[★☆\s]*$"
    ))
    .unwrap()
});
pub(super) static AT_ENCODER_TECH_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"^(?:",
        r"DIY|\d+|",
        r"\d{3,4}[pi]|[248]K|\d{3,4}x\d{3,4}|UHD|FHD|QHD|HD|SD|",
        r"H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|VC-?1|MPEG-?[24]?|Xvid|DivX|",
        r"\d{1,2}bits?|Hi10P?|Ma10p|\d{2,3}fps|",
        r"AAC\d*|FLAC|AC3|EAC3|DDP\d*|DD\+\d*|DD\d*|DTS|DTSHD|DTS-?HD|MA|HR|",
        r"TrueHD|Atmos|LPCM|OPUS|Vorbis|MP3|ALAC|AV[3S]A|\dAudios?|",
        r"HDR\d*|HDR10\+|HDR10P|HDR10Plus|HDRVivid|Dolby|DolbyVision|DoVi|DV|HLG|SDR|3D|HQ|EDR|VIVID|",
        r"WEB-?DL|WEB|DL|WEBRip|Blu-?Ray|Blu|Ray|BDRip|BDRemux|BD|DVD|DVDRip|HDTV|UHDTV|HDRip|REMUX|SDTV|",
        r"REPACK|PROPER|RERIP|UNCUT|UNRATED|EXTENDED|INTERNAL|COMPLETE|LIMITED|",
        r"MKV|MP4|AVI|TS|ISO|ASS|SRT|PGS|SUP|",
        r"CHS|CHT|SC|TC|GB|BIG5|JPSC|JPTC|JPN|ENG",
        r")$"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static ANIME_PREPARE_CUT_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"新番|月?番|[日美国][漫剧]")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static AUXILIARY_CN_STEM_FULLMATCH_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(双语|字幕|特效|内封|外挂|官译|简体|繁体|繁中|简中|中英|简英|多语|国英|台粤|音轨|评论|国配|台配|粤语|韩语|日语|杜比|全景声|无损|中字|国语|原声)+$").unwrap()
});
pub(super) static PARENT_LATIN_TITLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[A-Za-z]{2,}").unwrap());
pub(super) static SEASON_EPISODE_CN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[第共]\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[季集话話]").unwrap()
});
pub(super) static DECIMAL_ONLY_STEM_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:S\d{1,2}[\s._-]*)?(?:EP?)?\d{1,4}\.[1-9]\d?$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SPECIAL_ONLY_STEM_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"^(?:SP|OVA|OAD|OAV|NCOP|NCED|PV|CM|MENU|SPECIAL|EXTRA|BONUS)(?:[\s._-]*(?:v\d+|\d{1,3}(?:\.\d+)?))?$",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static SPECIAL_SEASON_DIR_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:Specials|SPs|Season[\s._-]*0+|S0+)$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
// 小数集/总集篇标记，排除 5.1/7.1/2.0 等声道（后接 .0/.1 单数字）且保留 .1080p/.2160p 分辨率后缀
pub(super) static DECIMAL_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"(?:",
        r"(?<![A-Za-z0-9])(?P<season_prefix>S(?:\d{1,2}|(?:19|20)\d{2}|2100)\s*)?EP?0*(?P<ep_explicit>\d{1,4})\.(?P<dec_explicit>[1-9]\d?)",
        r"(?!\.[01](?![0-9]))(?=$|[\s._\-\]】)）])",
        r"|",
        r"(?:(?<=[\s])-\s*|(?<=[\[【]))0*(?P<ep_dash>\d{1,4})\.(?P<dec_dash>5)",
        r"(?!\.[01](?![0-9]))(?=$|[\s._\-\]】)）])",
        r"|",
        r"第\s*0*(?P<ep_cn>\d{1,4})\.(?P<dec_cn>[1-9]\d?)\s*[集话話期]",
        r")"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static PLUS_TILDE_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(?P<season>S(?:\d{1,2}|(?:19|20)\d{2}|2100))?EP?(?P<ep1>\d{1,4})\s*[+~～]\s*EP?(?P<ep2>\d{1,4})(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static BRACKET_EPISODE_PACK_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"(?<!\d)[\[【]\s*(\d{1,4})\s*[-~～–—至]\s*(\d{1,4})\s*",
        r"(?:(?:Fin|End)(?![A-Za-z0-9])|完[结結]|合集|全集)?",
        r"(?:\s*\+\s*(?:OVA|OAD|SP|特典|番外|剧场版|劇場版)(?:x\d+)?)?\s*[\]】](?!\d)"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static PLUS_BONUS_EPISODE_PACK_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"(?<![A-Za-z0-9\-])(\d{1,4})\s*[-~～–—至]\s*(\d{1,4})\s*\+\s*",
        r"(?:SP|OVA|OAD|OAV|NCOP|NCED|特典|番外|剧场版|劇場版)(?:x\d+)?(?=$|[\s._\-\[\]()【】（）/|｜+])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static DISCRETE_MULTI_EP_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^(?:S(?:\d{1,2}|(?:19|20)\d{2}|2100))?(?:EP?\d{1,4}){2,}$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SINGLE_EP_ITEM_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"EP?(\d{1,4})")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static SPECIAL_EXTRA_TAG_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"(?:\s+-\s+(?:SP\d{0,3}|OVA\d{0,3}|OAD\d{0,3}|OAV\d{0,3}|NCOP\d{0,3}|NCED\d{0,3})|",
        r"[\[【]\s*(?:SP\d{0,3}|OVA\d{0,3}|OAD\d{0,3}|OAV\d{0,3}|NCOP\d{0,3}|NCED\d{0,3})\s*[\]】])",
        r"(?=$|[\s._\-\[【(（\]】)）])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static EXPLICIT_EPISODE_RANGE_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(?:S\d{1,4})?EP?(\d{1,4})\s*[-~～–—]\s*(?:S\d{1,4})?(?:EP?)?(\d{1,4})(?![A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static LEADING_DECIMAL_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(?P<prefix>(?:[\[【][^\]】]+[\]】]\s*)*)(?P<num>\d+\.\d+)(?=\s+[A-Za-z\u{4e00}-\u{9fff}]|[\u{4e00}-\u{9fff}])",
    )
    .unwrap()
});
pub(super) static LEADING_DASH_NUM_TITLE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(?P<prefix>(?:[\[【][^\]】]+[\]】]\s*)*)(?P<num>\d{1,3})(?=\s+-\s+.+?(?:\s+-\s+\d{1,4}|[\[【]\d{1,4}(?:-\d{1,4})?[\]】]))",
    )
    .unwrap()
});
pub(super) static ANIME_TRAILING_EXTRA_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?:\s*-\s*(?:SP|OVA|OAD|OAV|NCOP|NCED)\d*|\s+(?:SP\d+|OVA\d*|OAD\d*|OAV\d*|NCOP\d+|NCED\d+))$",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static BRACKET_EPISODE_ONLY_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"^\d{1,4}(?:\s*[-~～–—]\s*\d{1,4})?(?:v\d+)?$")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static MOVIE_COLLECTION_WORD_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(concat!(
        r"(?<![A-Za-z0-9])(?:Trilogy|Quadrilogy|Pentalogy|Hexalogy|Heptalogy|Octology|",
        r"Anthology|Collection|Saga|Complete[\s._-]+(?:Collection|Boxset|Set)|",
        r"\d+[\s._-]*Films?)(?![A-Za-z0-9])|三部曲|系列合集|电影合集|電影合集"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static EXPLICIT_TV_MARKER_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(
        r"(?<![A-Za-z0-9])(?:S(?:\d{1,3}|(?:19|20)\d{2}|2100)(?:E\d{1,4})?|Season[\s._-]*\d{1,2}|EP?\d{1,4})(?![A-Za-z0-9])|第\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[季集话話]",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static LEADING_ZERO_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^0+").unwrap());
pub(super) static SUBTITLE_KEYWORD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(字幕|双语|雙語|简体|繁体|简繁|繁日|中日|国语|国配|招募|片源|翻译|翻譯|校对|校對|内封|外挂|中字)")
        .unwrap()
});
pub(super) static ANIME_CATEGORY_LABEL_RE: Lazy<Regex> = Lazy::new(|| {
    // 分类词必须占据整个标签，片名中的 Movie、TV、动画等词不应触发标题回退。
    RegexBuilder::new(
        r"^[★☆\s]*(?:(?:\d{2,4}年)?(?:\d{1,2}月|月)?新?番|(?:\d{2,4}年)?(?:日剧|日劇|美剧|美劇|日漫|国漫)|动漫|動畫(?:片)?|动画(?:片)?|Animations?(?:\((?:动画片|動畫片)\))?|Anime|Movie|TV(?:\s+(?:Series|\d{1,4}(?:-\d{1,4})?(?:\s+Fin)?)|版)?)[★☆\s]*$",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});
pub(super) static TV_EPISODE_HINT_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"TV\s+(\d{1,4})")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static TV_EPISODE_RANGE_HINT_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"TV\s+(\d{1,4})\s*-\s*(\d{1,4})")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static CHANNEL_AUDIO_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(^|[^0-9])(?P<channel>[567]\.1)([^0-9]|$)").unwrap());
pub(super) static ANIME_PREPARE_CUT_REPLACE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r".*番.|.*[日美国][漫剧].").unwrap());
pub(super) static ANIME_PREPARE_CATEGORY_PREFIX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[^]]*]").unwrap());
pub(super) static ANIME_PREPARE_TV_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"\[TV\s+(\d{1,4})")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static ANIME_PREPARE_4K_RE: Lazy<Regex> = Lazy::new(|| {
    RegexBuilder::new(r"\[4k]")
        .case_insensitive(true)
        .build()
        .unwrap()
});
pub(super) static ANIME_PREPARE_BRACKET_DIGIT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[\d+").unwrap());
pub(super) static ANIME_PREPARE_MIXED_CHINESE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\d|#:：\-()（）\u{4e00}-\u{9fff}]").unwrap());
pub(super) static ANIME_EN_CN_SEASON_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[第共]\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[季集话話]").unwrap()
});
pub(super) static CHINESE_CHARS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\u{4e00}-\u{9fff}]+").unwrap());
pub(super) static KEYWORD_MEDIA_PREFIX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(电影|电视剧|动漫|\s+电影|\s+电视剧|\s+动漫)").unwrap());
pub(super) static KEYWORD_META_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"第\s*[0-9一二三四五六七八九十两兩〇]+\s*季|第\s*[0-9一二三四五六七八九十百零两兩〇]+\s*集|[\s(]+(\d{4})[\s)]*").unwrap()
});
pub(super) static EPISODE_VERSION_SUFFIX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"v\d+$").unwrap());
pub(super) static VERSIONED_ANIME_EPISODE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"(?i)(?P<episode>(?<![A-Za-z0-9])(?:S(?:\d{1,3}|(?:19|20)\d{2}|2100)E\d{1,4}|EP?\d{1,4})|",
        r"(?:(?<=^)|(?<=[\[【._-])|(?<=\s-\s))\d{1,3})(?P<close>[\]】]?)",
        r"(?:\s*[._-]?\s*v\d{1,3}|\s*[\[【]v\d{1,3}[\]】])(?![A-Za-z0-9])"
    ))
    .unwrap()
});
pub(super) static TOKEN_SPLIT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\s+|\(|\)|\[|]|-|【|】|/|～|;|&|\||#|_|「|」|~|￡").unwrap());

// 外挂字幕的语言及强制/默认字幕标记不属于媒体名，尤其不能遮住裸集号或重命名末尾变体。
pub(super) static SUBTITLE_LANGUAGE_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:[.](?:chs(?:&eng)?|cht(?:&eng)?|sc|tc|chi|zho|zh(?:[-_](?:hans|hant|cn|tw|hk|sg))?|en(?:[-_](?:us|gb))?|eng|ja|jpn|ko|kor|forced|default|sdh))+$").unwrap()
});
