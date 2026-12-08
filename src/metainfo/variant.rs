use super::parser::is_chinese_char;
use super::regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use crate::filter::redos::has_regex_redos_risk;
use once_cell::sync::Lazy;
use regex::{escape as regex_escape, Regex as LinearRegex, RegexBuilder as LinearRegexBuilder};
use std::borrow::Cow;

/// 自定义内容变体回退至 fancy_regex 时的回溯上限，防止灾难性回溯。
const CUSTOM_VARIANT_BACKTRACK_LIMIT: usize = 10_000;

/// 剥离形如 Pure@HDSWEB、Nest@ADWeb 的子制作组标记，避免将组名前缀误判为内容变体。
static AT_GROUP_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(r"[^\s.\-\[\]()【】（）/\\]+@[^\s.\-\[\]()【】（）/\\]+").unwrap()
});

/// 纯 ASCII 大小写不敏感预检（走 Teddy SIMD 多字面量快路径，普通标题约 40ns 直接短路）。
/// 必须覆盖全部英文多词短语、高置信变体词与受上下文约束的通用英文变体词根。
static EN_VARIANT_HINT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"plus|preview|pure|extra|immersive|gathering|viewing|warm|vlog|benefit|bonus|uncut|",
        r"backstage|first|side|behind|making|",
        r"special|live|watch|open|record|diary|moments|broadcast|program|planning|pilot|",
        r"egg|peek|coming|handpick|compilation|highlight|essence|binge|documentary|podcast|",
        r"fancam|prologue|vip|member|tape"
    ))
    .case_insensitive(true)
    .unicode(false)
    .build()
    .unwrap()
});

/// 定位首个季集标记（S01E01 / S2026E47 / S01E01-E02 / S10 / EP04 等）。
/// 通过捕获组 `group(1)` 取 `m.end()` 作为 `tail_start`，避免吞掉紧贴无空格变体词首字母
/// （如 S01E04Preview / S01E12Plus / S01E08Immersive / S08E05Extra / S02E05VIP / S03E01Documentary）。
static SE_ANCHOR_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])(",
        r"S\d{1,4}(?:[\s._\-]?EP?\d{1,4}(?:(?:[\s._\-]*EP?\d{1,4})|(?:[\-~～]\d{1,4}))*)?",
        r"|EP?\d{1,4}(?:(?:[\s._\-]*EP?\d{1,4})|(?:[\-~～]\d{1,4}))*",
        r")(?:$|[^0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 季集之后的多词英文衍生短语与高置信变体词（纯 DFA 线性匹配，在切片 `&text[tail_start..]` 上执行）。
static POST_SE_HIGH_CONF_EN_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[\s.\-_\[【(（])(?P<token>",
        r"Extra[\s._\-]+Version|",
        r"Plus[\s._\-]+Version|",
        r"Pure[\s._\-]+Version|",
        r"Advanced[\s._\-]+Bonus[\s._\-]+Scene|",
        r"Viewing[\s._\-]+Room|",
        r"Backstage[\s._\-]+Tour|",
        r"Behind[\s._\-]+the[\s._\-]+Scenes|",
        r"First[\s._\-]+Look|",
        r"Side[\s._\-]+Story|",
        r"Making[\s._\-]+of|",
        r"Bonus[\s._\-]+Disc|",
        r"Warm[\s._\-]?Up|",
        r"Immersive|",
        r"Gathering|",
        r"Backstage|",
        r"Preview|",
        r"Benefit|",
        r"Fancam|",
        r"Bonus|",
        r"Extra|",
        r"Uncut|",
        r"Plus|",
        r"Pure|",
        r"Vlog",
        r")(?:$|[\s.\-_\]】)）])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 季集之后的通用英文变体词：严格锚定在 `tail` 起始位置（紧跟在 SxxEyy 之后，禁止跳过多词单集名），
/// 且必须后接 4 位年份、分辨率、来源/编码或文件扩展名/结尾，
/// 防止误伤欧美剧单集名（如 The.Lincoln.Lawyer.S03E02.Special.Circumstances / Blackpool Special）。
static POST_SE_CONTEXT_EN_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"^[\s.\-_\[【(（]*(?P<token>",
        r"Documentary|Compilation|Highlights|Highlight|Broadcast|Prologue|Handpick|",
        r"Planning|Opening|Moments|Program|Essence|Podcast|Special|Record|",
        r"Member|Coming|Diary|Watch|Binge|Pilot|SVIP|Live|Open|Peek|Eggs|Tape|VIP|Egg",
        r")(?:",
        r"[\s.\-_\]】)）\[【(（]+(?:",
        r"(?:19|20)\d{2}|",
        r"(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K|",
        r"WEB[\s._\-]?(?:DL|Rip)?|HDTV|Blu[\s._\-]?Ray|BDRip|REMUX|",
        r"MGTV|iQIYI|IQ|TX|YK|Viu|MyTVSuper|",
        r"H\.?26[45]|x26[45]|HEVC|AVC|HDR\d*|HDR10\+?|SDR|HLG|EDR|\d+fps",
        r")(?:$|[\s.\-_\]】)）])",
        r"|(?:[\s.\-_\]】)）]*|\.(?:mkv|mp4|ts|m2ts|avi|mov|wmv|flv|webm|strm|iso|rmvb))$",
        r")"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 位于季集之前的明确多词英文衍生短语（含独立 Bonus Disc）。
static PHRASE_EN_VARIANT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[\s.\-_\[【(（])(?P<token>",
        r"Extra[\s._\-]+Version|",
        r"Plus[\s._\-]+Version|",
        r"Pure[\s._\-]+Version|",
        r"Advanced[\s._\-]+Bonus[\s._\-]+Scene|",
        r"Viewing[\s._\-]+Room|",
        r"Backstage[\s._\-]+Tour|",
        r"Behind[\s._\-]+the[\s._\-]+Scenes|",
        r"First[\s._\-]+Look|",
        r"Side[\s._\-]+Story|",
        r"Making[\s._\-]+of|",
        r"Bonus[\s._\-]+Disc",
        r")(?:$|[\s.\-_\]】)）])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 华语流媒体平台（强华语语境，区别于综合/蓝光压制组）。
static ZH_PLATFORM_CONTEXT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])(?:",
        r"MGTV|iQIYI|IQ|TX|YK|YOUKU|MyTVSuper|MyTVS|friDay|Bilibili|Bili|Viu|WeTV|MIGU|LETV|SOHU|CCTV",
        r")(?:$|[^A-Za-z0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 华语综艺 WEB 发布组（显式移出 BeiTai/WiKi/FRDS/CMCT/Audies/ADE 等国内蓝光/综合压制组，
/// 防止纯英文欧美剧 BluRay 单集名 Pilot/Special/Live 绕过年份保护）。
static ZH_WEB_GROUP_CONTEXT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])(?:",
        r"ADWeb|UBWEB|OurTV|QHstudIo|HDSWEB|HHWEB|AilMWeb|MWeb|CHDWEB|PTHweb|CMCTV|",
        r"PTerWEB|FROGWeb|ZmWeb|AGSVWEB|HDHWEB|HDPTWeb|HaresWeb|SharkWEB",
        r")(?:$|[^A-Za-z0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 显式蓝光/光盘来源（纯英文无中文/无华语平台下的 BluRay 不可绕过欧美单集名年份保护）。
static BLURAY_SOURCE_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(
        r"(?:^|[^A-Za-z0-9])(?:Blu[\s._\-]?Ray|BDRip|BDRemux|BDMV)(?:$|[^A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 欧美平台与常见欧美 Scene/P2P 组（自由槽位与欧美单集名防误杀显式排除）。
static WESTERN_SLOT_EXCLUDE_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])(?:",
        r"AMZN|NF|DSNP|ATVP|HULU|PBS|CBC|ITV|ITVX|DISC|",
        r"RAWR|NTb|FLUX|BTN|DARKFLiX|EDITH|PCOK|HMAX|PMTP|ALL4|BBC|SAiNT|ZdS|",
        r"TEPES|SMURF|VARYG|CMRG|EVO|EPSiLON|DON|CtrlHD|FraMeSToR|Kitsune|",
        r"Netflix|Amazon|Disney|Hulu|Peacock|Paramount|Showtime|HBOMax|Apple[\s._\-]TV",
        r")(?:$|[^A-Za-z0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 需大小写敏感判定的欧美短码平台（避免误伤英文小写普通词 ten/ip）。
static WESTERN_SLOT_CASE_SENSITIVE_EXCLUDE_RE: Lazy<LinearRegex> =
    Lazy::new(|| LinearRegex::new(r"(?:^|[^A-Za-z0-9])(?:TEN|iP)(?:$|[^A-Za-z0-9])").unwrap());

/// 纯英文非华语语境下，判断 Pilot/Live/Special 后是否紧跟 4 位年份（典型华语 PT 综艺风格）。
static FOLLOWED_BY_YEAR_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(r"^[\s.\-_\]】)）\[【(（]+(?:19|20)\d{2}(?:$|[\s.\-_\]】)）])").unwrap()
});

/// 校验 Plus/Pure/Extra 后是否紧跟普通英文单词（如 Plus.One / Pure.Evil / Extra.Credit）。
static NEXT_EN_WORD_RE: Lazy<LinearRegex> =
    Lazy::new(|| LinearRegex::new(r"^[\s._]+(?P<word>[A-Za-z]+)(?:$|[\s.\-_\]】)）])").unwrap());

/// 欧美剧语境下判断季集与 Plus/Pure/Extra 之间是否已出现技术标记。
static TECH_BEFORE_VARIANT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])(?:",
        r"(?:19|20)\d{2}|(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K|",
        r"WEB[\s._\-]?(?:DL|Rip)?|HDTV|UHDTV|Blu[\s._\-]?Ray|BDRip|REMUX|",
        r"H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|HDR\d*|DV|DoVi|HLG|SDR|\d{1,2}bits?|\d{2,3}fps|",
        r"AAC|DDP|DTS|FLAC|AC3|TrueHD|PCM|MP2|OPUS",
        r")(?:$|[^A-Za-z0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 结构化槽位识别：匹配季集之后（支持空格/分隔符或字母紧贴如 S01E22Friend Night）紧接 1~3 个非技术短词 + 4 位年份 + 技术标记。
static STRUCTURED_SLOT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^A-Za-z0-9])",
        r"S\d{1,4}E\d{1,4}(?:(?:[\s._\-]*EP?\d{1,4})|(?:[\-~～]\d{1,4}))*",
        r"(?:[\s._\-]+(?P<slot_sep>[A-Za-z0-9][A-Za-z0-9\s._\-']{0,31})|(?P<slot_tight>[A-Za-z][A-Za-z0-9\s._\-']{0,31}))",
        r"[\s._]+(?:19|20)\d{2}[\s._]+",
        r"(?:2160p|1080[pi]|720p|480p|4K|WEB[\s._\-]?DL|WEBRip|HDTV|Blu[\s._\-]?Ray|",
        r"MGTV|iQIYI|IQ|TX|YK|Viu|MyTVSuper|HDR\d*|HDR10\+?|H\.?26[45]|x26[45]|HEVC|AVC)",
        r"(?:$|[\s.\-_\]】)）])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 已重命名的中文剧集/综艺文件路径自由槽位反解析（防 `latest` 误删已重命名的槽位变体）。
/// 仅在文本含中文时触发，匹配 `SxxExx - <PascalCase|短数字>`（兼容方括号 `[100]`）后接双短横线、0day 年份/技术词或文件后缀/结尾。
static RENAMED_CN_SLOT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(concat!(
        r"(?i:(?:^|[^A-Za-z0-9])S\d{1,4}E\d{1,4}(?:(?:[\s._\-]*EP?\d{1,4})|(?:[\-~～]\d{1,4}))*)",
        r"\s+-\s+\[?",
        r"(?P<token>[A-Z][A-Za-z0-9]{1,31}|[1-9]\d{0,2})",
        r"\]?",
        r"(?:",
        r"\s+-\s+(?i:(?:(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K|WEB[\s._\-]?(?:DL|Rip)?|",
        r"HDTV|Blu[\s._\-]?Ray|BDRip|REMUX|H\.?26[45]|x26[45]|HEVC|AVC|HDR|DV|DoVi|",
        r"AAC|DDP|DTS|FLAC|AC3|\d+fps|\d+bit))",
        r"|[\s._]+\[?(?i:(?:(?:19|20)\d{2}|(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K|",
        r"WEB[\s._\-]?(?:DL|Rip)?|HDTV|Blu[\s._\-]?Ray|BDRip|REMUX|",
        r"MGTV|iQIYI|IQ|TX|YK|YOUKU|Viu|MyTVSuper|Bilibili|",
        r"H\.?26[45]|x26[45]|HEVC|AVC|HDR\d*|HDR10\+?|DV|DoVi|SDR|HLG|",
        r"AAC|DDP|DTS|FLAC|AC3|\d+fps|\d+bit))(?:$|[\s.\-_\]】)）])",
        r"|(?i:\.(?:mkv|mp4|ts|m2ts|avi|mov|wmv|flv|webm|strm|iso|rmvb))?$",
        r")"
    ))
    .unwrap()
});

/// Neo 模板反解析：匹配中英文路径 `SxxExx (- [?2160p]?)? [Variant](.<platform/tech>|-<Group>|-PartN)?.ext` 末尾独立方括号变体。
static RENAMED_CN_BRACKET_TAIL_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(concat!(
        r"(?i:(?:^|[^A-Za-z0-9])S\d{1,4}E\d{1,4}(?:(?:[\s._\-]*EP?\d{1,4})|(?:[\-~～]\d{1,4}))*)",
        r"(?:\s+-\s+\[?(?i:(?:(?:480|576|720|1080|1440|2160|4320)[pi]|[248]K))\]?\s+|\s+-\s+|\s+)",
        r"\[",
        r#"(?P<token>[^\[\]【】/\\:*?"<>|]{1,32})"#,
        r"\]",
        r"(?:",
        r"[\s._]+(?i:(?:",
        // 技术词全集
        r"WEB(?:[\s._\-]?(?:DL|Rip))?|UHDTV|HDTV|UHD|Blu(?:[\s._\-]?Ray)?|BDRip|BDRemux|BD|",
        r"DVDRip|DVD|HDRip|TVRip|SDTV|HDDVD|REMUX|DIY|",
        r"H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|VC-?1|MPEG-?[24]?|Xvid|DivX|AVS[23+]|",
        r"HDR\d*(?:\+|Plus|P|Vivid)?|HLG|SDR|EDR|VIVID|DV|DoVi|Dolby|3D|HQ|REPACK|\d{1,2}bits?|\d{2,3}fps|",
        r"AAC\d*|AC3|EAC3|DDPA?\d*|DD\+?\d*|DTS(?:-?HD)?|HDMA|TrueHD|Atmos|LPCM|PCM|FLAC|MP[23]\d*|OPUS|Vorbis|ALAC|AV[3S]A|\dAudios?|",
        // 平台全称与简写全集
        r"MGTV|iQIYI|IQ|TX|YK|YOUKU|WeTV|Bilibili|Bili|BLBL|MIGU|LETV|SOHU|CCTV|Viu|MyTVSuper|MyTVS|",
        r"friDay|KKTV|ofiii|LiTV|MyVideo|Hami(?:\s+Video)?|meWATCH|CATCHPLAY\+?|LINE\s+TV|TVING|Wavve|",
        r"Abema|Crunchyroll|CR|HIDIVE|Funimation|U-NEXT|B-Global|Baha|AT-X|ADN|FOD|DMM|TVer|Vidio|Lemino|Laftel|Wakanim|Kocowa|",
        r"NF|Netflix|AMZN|Amazon|DSNP|Disney\+?(?:\s+MENA|\s+Networks)?|ATVP|Apple[\s.]TV\+?|iTunes|iT|",
        r"PMTP|Paramount\+?(?:\s+Network)?|HMAX|HBO(?:\s+GO)?|Max|HULU(?:\s+Networks)?|PCOK|Peacock|",
        r"SKST|SkyShowtime|SHO|Showtime|STAN|STZ|STARZ|CRAV|Crave|ALL4|Channel\s+[45]|BBC(?:\s+iPlayer)?|iP|",
        r"ITVX?|PBS(?:\s+KIDS)?|CBC(?:\s+Gem)?|CTV|CBS|NBC|FOX|CW|The\s+CW|ABC|AMC|TNT|TBS|USA\s+Network|",
        r"SyFy|Lifetime|Hallmark|BravoTV|History\s+Channel|Discovery(?:\+|[\s.]Channel|[\s.]Velocity)?|DISC|DSCP|",
        r"National\s+Geographic|Animal\s+Planet|Travel\s+Channel|Food\s+Network|Cooking\s+Channel|",
        r"Google\s+Play|YouTube|Vimeo|Roku|Plex|TubiTV|Pluto\s+TV|Shudder|Mubi|Criterion\s+Channel|",
        r"Bravia\s+Core|Movies\s+Anywhere|Microsoft\s+Store|Hotstar|JioHotstar|JioCinema|ZEE5|",
        r"Rakuten(?:\s+TV|\s+Viki)?|Viki|Viaplay|Canal\+?|Movistar(?:\s+Plus\+?)?|Arte|Joyn|RTL\+?|ZDF|ARD|SVT|",
        r"TV\s?2|TV4|TVNZ|UKTV|BritBox|France\.tv|Ici\s+TOU\.TV|Star\+?|OSN\+?|Shahid|ViX|Globoplay|Watcha|",
        r"OnDemandKorea|Dropout|Nebula|Curiosity\s+Stream|Kanopy|fuboTV|Freeform|Adult\s+Swim|Comedy\s+Central|",
        r"Nickelodeon|Boomerang|Spike|Oxygen|Viceland|EPIX|Cinemax|ESPN|CNN\+?|CNBC|MSNBC|SBS|10Play|9Now|7plus|",
        r"Now(?:\s+E|Player)?|Foxtel\s+Now|Binge|Crackle|DailyWire\+?|Kaleidescape|A&E",
        r"))(?:$|[\s.\-_\]】)）])",
        // 通配任意新增平台名 + 技术词后继
        r"|\.[A-Za-z0-9 &+'\-éëÉ.]{1,32}\.(?i:(?:WEB(?:[\s._\-]?(?:DL|Rip))?|UHDTV|HDTV|UHD|Blu(?:[\s._\-]?Ray)?|BDRip|BDRemux|REMUX|H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|HDR\d*|HLG|SDR|DV|DoVi|\d{1,2}bits?|AAC|AC3|EAC3|DDP|DTS|TrueHD|PCM|FLAC|MP[23]|OPUS))(?:$|[\s.\-_\]】)）])",
        // 直连制作组（含被 AT_GROUP_RE 剥离 @ 组后的残留 '-'）+ 可选 PartN + 可选字幕语言/扩展名
        r"|-(?:[^\s/\\.\[\]]*)?(?:-(?i:(?:Part|CD|Disc|DVD))(?:\d+|[ABC]|I{1,3}))?(?:(?:\.(?i:(?:chs|cht|sc|tc|chi|zho|zh(?:[-_](?:hans|hant|cn|tw|hk|sg))?|en(?:[-_](?:us|gb))?|eng|ja|jpn|ko|kor|forced|default|sdh)))*\.(?i:(?:mkv|mp4|ts|m2ts|avi|mov|wmv|flv|webm|strm|iso|rmvb|ass|srt|ssa|sup|vtt|sub)))?$",
        // 可选 PartN + 可选字幕语言/扩展名 + 行尾
        r"|(?:-(?i:(?:Part|CD|Disc|DVD))(?:\d+|[ABC]|I{1,3}))?(?:(?:\.(?i:(?:chs|cht|sc|tc|chi|zho|zh(?:[-_](?:hans|hant|cn|tw|hk|sg))?|en(?:[-_](?:us|gb))?|eng|ja|jpn|ko|kor|forced|default|sdh)))*\.(?i:(?:mkv|mp4|ts|m2ts|avi|mov|wmv|flv|webm|strm|iso|rmvb|ass|srt|ssa|sup|vtt|sub)))?$",
        r")"
    ))
    .unwrap()
});

/// 中文路径 Neo 方括号尾合理英文自由槽位格式（首字母大写单词或连字符复合词，排除全大写与混写缩写如 ANi）。
static RENAMED_TITLECASE_WORD_RE: Lazy<LinearRegex> =
    Lazy::new(|| LinearRegex::new(r"^[A-Z][a-z]{2,31}(?:-[A-Z][a-z]{1,31})*$").unwrap());

/// 过滤 Neo 末尾方括号中的中文字幕/语言/分类/字幕组/正片噪声，放行合理自定义标签（如未播/售后篇）。
static NON_ASCII_BRACKET_NOISE_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(concat!(
        r"^(?:(?:(?:简|簡|繁)(?:体|體|中|日|英|繁)?|中日|中英|简英|繁英|简日|繁日|双语|雙語|多语|多語|",
        r"字幕|中字|无字|無字|内封|內封|内嵌|內嵌|外挂|外掛|官译|官譯|特效|",
        r"中文|日文|英文|韩文|韓文|日语|日語|英语|英語|韩语|韓語|粤语|粵語|国语|國語|国粤|國粵|国英|國英|",
        r"国配|國配|台配|粤配|粵配|日配|音轨|音軌|原声|原聲|生肉|熟肉|",
        r"正片|完结|完結|全集|合集|连载|連載|连载中|更新中|高码|高碼|高码率|高碼率|无水印|無水印|",
        r"蓝光|藍光|原盘|原盤|杜比|全景声|全景聲|无损|無損|压制|壓制|重制|重製|修复|修復|",
        r"未删减|未刪減|删减|刪減|国版|國版|港版|台版|日版|美版|英版|欧版|歐版|韩版|韓版)",
        r"(?:[\s/&+_·\-]*(?:(?:简|簡|繁)(?:体|體|中|日|英|繁)?|中日|中英|简英|繁英|简日|繁日|双语|雙語|多语|多語|",
        r"字幕|中字|无字|無字|内封|內封|内嵌|內嵌|外挂|外掛|官译|官譯|特效|",
        r"中文|日文|英文|韩文|韓文|日语|日語|英语|英語|韩语|韓語|粤语|粵語|国语|國語|国粤|國粵|国英|國英|",
        r"国配|國配|台配|粤配|粵配|日配|音轨|音軌|原声|原聲|生肉|熟肉|",
        r"正片|完结|完結|全集|合集|连载|連載|连载中|更新中|高码|高碼|高码率|高碼率|无水印|無水印|",
        r"蓝光|藍光|原盘|原盤|杜比|全景声|全景聲|无损|無損|压制|壓制|重制|重製|修复|修復|",
        r"未删减|未刪減|删减|刪減|国版|國版|港版|台版|日版|美版|英版|欧版|歐版|韩版|韓版))*",
        r"|.*(?:字幕组|字幕組|字幕社|压制组|壓制組|汉化组|漢化組|制作组|製作組|手抄部|奶茶屋|烤肉架)",
        r"|[第全共]\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[季集话話期幕])$"
    ))
    .unwrap()
});

/// 整季/全集正片包声明（支持中文数字「全十期」「全十二期」及「全集」「全季」「合集」），防止合集父目录污染正片子文件。
static ZH_FULL_SEASON_PACK_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(
        r"(?:全|共)\s*[0-9一二三四五六七八九十百零两兩〇]+\s*[期集话話]|全集|全季|合集",
    )
    .unwrap()
});

/// 多集范围包声明（覆盖中文「1-12期」「第1-12期」「第1期-第12期」与英文「S01E01-E12」「S01E01-12」「E01-E12」）。
static RANGE_EPISODE_PACK_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:^|[^0-9\-])(?P<cn_range>(?:第\s*)?[0-9一二三四五六七八九十百零两兩〇]+\s*[期集话話]?\s*[-~～–—至]\s*(?:第\s*)?[0-9一二三四五六七八九十百零两兩〇]+\s*[期集话話])|",
        r"(?:^|[^A-Za-z0-9])(?P<en_range>(?:S\d{1,4}[\s._\-]?)?EP?\d{1,4}(?:\s*[-~～–—至]\s*(?:S\d{1,4}[\s._\-]?)?EP?\d{1,4}|[-~～–—至]\d{1,3}))(?:$|[^A-Za-z0-9])"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 多集范围包之后的混装附赠声明（如「含加更版/先导片」「+ 纯享」「附先导片」「含加更」）。
static RANGE_PACK_MIXED_AFTER_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:内含|另附|附赠|附贈|附带|附帶|赠送|贈送|追加|含|附|带|帶)\s*\S|",
        r"全花絮|导评|導評|",
        r"[+＋/／&＆及和]\s*(?:先导片|超前营业|超前营夜|超前企划|超前彩蛋|超前探班|超长营业|",
        r"特别加更|加更版?|加时版?|加码|舞台纯享版?|纯享版?|直拍|沉浸版|花絮(?:中字|字幕)?|",
        r"番外|未播|彩蛋|特辑|精编版?|精剪版?|精华版?|衍生|抢[鲜先]版?|抢先逛|陪看|观演区|",
        r"福利篇|会员精选|会员版|VIP版|评论|評論|导评|導評|Plus|Pure|Preview|Extra|Pilot|Bonus|Special)"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 整季合集声明之前通过 `+`/`/`/`&`/`及`/`和` 并列连接的前置衍生项（如「先导片+全12期」「先导片+1-12期」）。
static ZH_LEADING_JOINED_BONUS_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegex::new(concat!(
        r"(?:(?:先导片|超前营业|超前营夜|超前企划|超前彩蛋|超前探班|加更版?|舞台纯享版?|纯享版?|花絮|番外|彩蛋|特辑|衍生|抢[鲜先]版?)",
        r"\s*[+＋/／&＆及和]\s*)+$"
    ))
    .unwrap()
});

/// 定位标题中的季集标记（配合范围连接前后缀判定，精确区分独立单集与 `S01E01-E12` 多集范围）。
static TITLE_EPISODE_TOKEN_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(
        r"(?:^|[^A-Za-z0-9])(?P<ep>S\d{1,4}[\s._\-]?EP?\d{1,4}|EP?\d{1,4})(?:$|[^A-Za-z0-9])",
    )
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 判断季集标记后是否紧跟多集范围连接后缀（如 `-E12`、`~EP12`、`-12`），排除 ` - 2160p` 等普通分隔。
static EPISODE_RANGE_AFTER_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"^(?:\s*[\-~～–—至]\s*(?:S\d{1,4}[\s._\-]?)?EP?\d{1,4}(?:$|[^0-9A-Za-z])|",
        r"[\-~～–—至]\d{1,3}(?:$|[^0-9A-Za-z]))"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 判断季集标记前是否紧接多集范围起始段（如 `S01E01-E12` 中 `E12` 之前的 `E01-`）。
static EPISODE_RANGE_BEFORE_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(r"EP?\d{1,4}\s*[\-~～–—至]\s*$")
        .case_insensitive(true)
        .build()
        .unwrap()
});

/// 独立花絮碟/特典碟识别（不受整季包护栏短路）。
static STANDALONE_BONUS_DISC_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(r"(?:花絮[碟盘盤]|特典[碟盘盤]|Bonus[\s._\-]+Disc)")
        .case_insensitive(true)
        .build()
        .unwrap()
});

/// 结构化槽位排除：识别纯集区间、日期/星期/月份、分辨率、帧率、位深、编解码、平台、制作组与版本修订词。
static SLOT_TECH_TOKEN_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"^(?:",
        r"S\d{1,4}(?:E\d{1,4})?|EP?\d{1,4}(?:[-~]EP?\d{1,4})?|",
        r"(?:19|20)\d{2}|(?:19|20)\d{6}|\d{6}|0\d+|",
        r"Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday|",
        r"Mon|Tue|Tues|Wed|Thu|Thur|Thurs|Fri|Sat|Sun|",
        r"January|February|March|April|May|June|July|August|September|October|November|December|",
        r"Jan|Feb|Mar|Apr|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec|",
        r"\d{3,4}[pi]|[248]K|\d{3,4}x\d{3,4}|",
        r"\d{2,3}fps|\d{1,2}bits?|Hi10P?|Ma10P?|V\d{1,2}|",
        r"Part(?:\d+[A-Za-z]?|[ABC])?|Pt(?:\d+[A-Za-z]?|[ABC])?|Vol\d*|Disc\d*|Disk\d*|CD\d*|DVD\d*|",
        r"H\.?26[45]|x\.?26[45]|HEVC|AVC|AV1|VP9|VC1|MPEG[24]?|Xvid|DivX|AVS[23]|",
        r"HDR\d*P?|HDR10\+?|HDR10Plus|HDRVivid|HLG|SDR|DV|DoVi|Dolby|Vision|Vivid|EDR|",
        r"AAC\d*|FLAC|AC3|EAC3|DDPA?\d*|DD\d*|DTS|DTSHD|MA|HR|TrueHD|Atmos|LPCM|PCM|MP2|Opus|Vorbis|MP3|ALAC|AV[3S]A|\dAudios?|",
        r"WEB|DL|WEBDL|WEBRip|HDTV|UHDTV|BluRay|Blu|Ray|BDRip|DVDRip|HDRip|TVRip|SDTV|REMUX|UHD|FHD|QHD|HD|SD|3D|HQ|",
        r"Complete|REPACK\d*|PROPER|RERIP|REAL|INTERNAL|BATCH|END|FIN|FINAL|MULTI|HYBRID|",
        r"EXTENDED|UNRATED|THEATRICAL|LIMITED|IMAX|SYNC|FIXED|FIX|DUAL|DUB|SUB|SUBBED|RAWS?|REMASTERED|",
        r"MGTV|iQIYI|IQ|TX|YK|YOUKU|BILI|Bilibili|BGlobal|Viu|MyTVSuper|NF|Netflix|AMZN|DSNP|ATVP|",
        r"HMAX|HBOMax|MAX|PMTP|HULU|PCOK|STAN|CRAV|KKTV|FriDay|TVING|WAVVE|COUPANG|ABEMA|CR|ADN|HIDIVE|",
        r"TVB|CCTV|BTV|ZJTV|HNTV|JSTV|DFTV|PBS|CBC|ITV|ITVX|ALL4|BBC|fps|bits?|",
        r"ADWeb|UBWEB|OurTV|QHstudIo|HDSWEB|HHWEB|AilMWeb|MWeb|CHDWEB|PTHweb|CMCTV|CMCT|",
        r"PTerWEB|FROGWeb|FRDS|WiKi|BeiTai|AGSVWEB|ZmWeb|LoliHouse|ANi|RAWR|NTb|FLUX|BTN|EDITH",
        r")$"
    ))
    .case_insensitive(true)
    .unicode(false)
    .build()
    .unwrap()
});

/// 高确定性中文衍生词，使用无捕获组的线性 `find_iter()` 扫描（纯 ASCII 标题跳过该阶段）。
static ZH_VARIANT_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"特别加更|会员\s*Plus\s*版?|加更版?|加时版?|加码|会员精选|会员版|VIP版|",
        r"抢先逛|抢[鲜先]版?|超前营业|超前营夜|超前彩蛋|超前探班|超前企划|超长营业|",
        r"舞台纯享版?|纯享版?|直拍|",
        r"沉浸版|",
        r"歌手集结|",
        r"预热直播|",
        r"观演区|陪看|",
        r"福利篇|",
        r"特别企划|重制企划|精编版?|精剪版?|精华版?|特辑|一口气|",
        r"先导片|",
        r"花絮|番外|未播|彩蛋|",
        r"全纪实|全纪录|长播客"
    ))
    .case_insensitive(true)
    .build()
    .unwrap()
});

/// 兜底识别独立先导集 `SxxE00` 及裸 `E00` / `EP00`（排除 `E001` 与 `S01E00-E12` / `E00-E12` 合集包），
/// 确保裸 `E00` 首次与二次重命名幂等一致。
static EPISODE_ZERO_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(r"(?:^|[^A-Za-z0-9])((?:S\d{1,4}[\s._\-]?)?EP?00)(?:$|[^0-9A-Za-z])")
        .case_insensitive(true)
        .build()
        .unwrap()
});

/// 判定 `SxxE00` 后是否紧跟集数范围后缀（如 `-E12`、`~12`），若是则属合集包而非单集先导片。
static EPISODE_RANGE_TAIL_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(r"^\s*[\-~～–—]\s*(?:EP?)?\d")
        .case_insensitive(true)
        .build()
        .unwrap()
});

/// 避免将 HDR10 Plus、Dolby Digital Plus、Disney Plus、Apple TV Plus、WOW Presents Plus 等误判为 Plus 变体。
static PLUS_FALSE_PREFIX_RE: Lazy<LinearRegex> = Lazy::new(|| {
    LinearRegexBuilder::new(concat!(
        r"(?:HDR10|Digital|Disney|Apple[\s._\-]?TV|Paramount|Discovery|AMC|MGM|ESPN|MAX|",
        r"Presents|Peacock|Bet|Starz|Canal|Crunchyroll|YouTube|Google|Prime|Dolby)$"
    ))
    .case_insensitive(true)
    .unicode(false)
    .build()
    .unwrap()
});

/// 避免将剧集压制说明中的「去头尾广告纯享版 / 去广告纯享版 / 无广纯享版」误判为综艺纯享衍生。
static PURE_FALSE_PREFIX_RE: Lazy<LinearRegex> =
    Lazy::new(|| LinearRegex::new(r"(?:广告|头尾|片尾|片头|无广)$").unwrap());

/// 中文衍生词到规范标签的映射表；注意长词/复合词排在子串之前
/// （如 `会员精选` / `plus` 在 `会员` 前，`抢先逛` 在 `抢先` 前，`超前*` 细分独立栏目）。
const ZH_CANONICAL_MAP: &[(&str, &str)] = &[
    ("会员精选", "Handpick"),
    ("抢先逛", "Peek"),
    ("超前探班", "Backstage"),
    ("超前彩蛋", "Egg"),
    ("超前企划", "Planning"),
    ("超前营业", "Opening"),
    ("超前营夜", "Opening"),
    ("超长营业", "Opening"),
    ("抢鲜", "Preview"),
    ("抢先", "Preview"),
    ("加更", "Plus"),
    ("加时", "Plus"),
    ("加码", "Plus"),
    ("plus", "Plus"),
    ("会员", "VIP"),
    ("vip", "VIP"),
    ("纯享", "Pure"),
    ("直拍", "Pure"),
    ("沉浸版", "Immersive"),
    ("歌手集结", "Gathering"),
    ("预热直播", "WarmUp"),
    ("观演区", "ViewingRoom"),
    ("陪看", "ViewingRoom"),
    ("福利篇", "Benefit"),
    ("特别企划", "Planning"),
    ("重制企划", "Planning"),
    ("精编", "Compilation"),
    ("精剪", "Compilation"),
    ("精华", "Compilation"),
    ("特辑", "Special"),
    ("一口气", "Binge"),
    ("先导片", "Pilot"),
    ("番外", "SideStory"),
    ("彩蛋", "Egg"),
    ("花絮", "Extra"),
    ("未播", "Extra"),
    ("全纪实", "Documentary"),
    ("全纪录", "Record"),
    ("长播客", "Podcast"),
];

/// 用户自定义内容变体正则引擎：优先线性 DFA，仅在需要环视/回溯时回退带 ReDoS 护栏的 fancy_regex。
enum CustomRuleRegex {
    Linear(LinearRegex),
    Fancy(FancyRegex),
}

struct CompiledCustomVariantRule {
    regex: CustomRuleRegex,
    label: Option<String>,
    /// 为 `pattern => Label` 规则预编译的季集后独立边界反解析正则，支持重命名后还原自定义标签。
    label_regex: Option<LinearRegex>,
}

/// 随解析选项缓存的自定义内容变体规则，纯只读且满足自由线程（cp314t）并发共享安全。
#[derive(Default)]
pub(super) struct PreparedVariantRules {
    rules: Vec<CompiledCustomVariantRule>,
}

impl PreparedVariantRules {
    /// 编译用户自定义内容变体规则；兼容 `A=>B` 与 `A => B`，空行、注释、高危 ReDoS 及畸形正则安全忽略。
    pub(super) fn new(raw_rules: &[String]) -> Self {
        let mut rules = Vec::new();
        for raw in raw_rules {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (pattern_text, label) = if let Some((left, right)) = trimmed.split_once("=>") {
                let mapped = right.trim();
                (
                    left.trim(),
                    if mapped.is_empty() {
                        None
                    } else {
                        Some(mapped.to_string())
                    },
                )
            } else {
                (trimmed, None)
            };
            if pattern_text.is_empty() {
                continue;
            }
            let regex = if let Ok(linear) = LinearRegexBuilder::new(pattern_text)
                .case_insensitive(true)
                .build()
            {
                CustomRuleRegex::Linear(linear)
            } else if !has_regex_redos_risk(pattern_text) {
                if let Ok(fancy) = FancyRegexBuilder::new(pattern_text)
                    .case_insensitive(true)
                    .backtrack_limit(CUSTOM_VARIANT_BACKTRACK_LIMIT)
                    .build()
                {
                    CustomRuleRegex::Fancy(fancy)
                } else {
                    continue;
                }
            } else {
                continue;
            };
            let label_regex = label.as_deref().and_then(|value| {
                let escaped = regex_escape(value);
                LinearRegexBuilder::new(&format!(
                    r"(?:^|[\s.\-_\[【(（]){escaped}(?:$|[\s.\-_\]】)）])"
                ))
                .case_insensitive(true)
                .build()
                .ok()
            });
            rules.push(CompiledCustomVariantRule {
                regex,
                label,
                label_regex,
            });
        }
        Self { rules }
    }

    /// 按配置顺序执行用户自定义规则；原正则未命中时在季集后反解析已重命名的右值 `Label`。
    fn match_first(&self, text: &str) -> Option<String> {
        for rule in &self.rules {
            match &rule.regex {
                CustomRuleRegex::Linear(re) => {
                    if let Some(cap) = re.captures(text) {
                        if let Some(label) = &rule.label {
                            return Some(label.clone());
                        }
                        let token = cap
                            .get(1)
                            .or_else(|| cap.get(0))
                            .map(|m| m.as_str().trim())
                            .unwrap_or_default();
                        if !token.is_empty() {
                            return Some(token.to_string());
                        }
                    }
                }
                CustomRuleRegex::Fancy(re) => {
                    if let Some(cap) = re.captures(text) {
                        if let Some(label) = &rule.label {
                            return Some(label.clone());
                        }
                        let token = cap
                            .get(1)
                            .or_else(|| cap.get(0))
                            .map(|m| m.as_str().trim())
                            .unwrap_or_default();
                        if !token.is_empty() {
                            return Some(token.to_string());
                        }
                    }
                }
            }
        }
        // 已重命名路径反解析：仅在季集标记之后匹配自定义规则右值 Label，避免误伤片名。
        if let Some(se_cap) = SE_ANCHOR_RE.captures(text) {
            if let Some(se_token) = se_cap.get(1) {
                let tail = &text[se_token.end()..];
                for rule in &self.rules {
                    if let (Some(label), Some(label_re)) = (&rule.label, &rule.label_regex) {
                        if label_re.is_match(tail) {
                            return Some(label.clone());
                        }
                    }
                }
            }
        }
        None
    }
}

/// 将英文词/短语去除分隔符并小写化，用于规范词典查找。
fn compact_en_key(token: &str) -> String {
    let mut compact = String::with_capacity(token.len());
    for ch in token.chars() {
        if !matches!(ch, ' ' | '\t' | '.' | '_' | '-' | '\'') {
            for lower in ch.to_lowercase() {
                compact.push(lower);
            }
        }
    }
    compact
}

/// 查找英文规范词典；仅同义别名归并，独立栏目各自保留独立标签防止同集覆盖碰撞。
fn lookup_canonical_en(compact: &str) -> Option<&'static str> {
    match compact {
        "plus" | "plusversion" | "extraversion" => Some("Plus"),
        "vip" | "svip" | "member" => Some("VIP"),
        "preview" | "advancedbonusscene" | "coming" => Some("Preview"),
        "opening" | "open" => Some("Opening"),
        "peek" => Some("Peek"),
        "firstlook" => Some("FirstLook"),
        "pure" | "pureversion" | "fancam" => Some("Pure"),
        "extra" | "bonusdisc" => Some("Extra"),
        "sidestory" => Some("SideStory"),
        "bonus" => Some("Bonus"),
        "egg" | "eggs" => Some("Egg"),
        "behindthescenes" | "backstagetour" | "backstage" | "makingof" => Some("Backstage"),
        "special" => Some("Special"),
        "planning" => Some("Planning"),
        "program" => Some("Program"),
        "binge" => Some("Binge"),
        "compilation" => Some("Compilation"),
        "highlights" | "highlight" => Some("Highlights"),
        "essence" => Some("Essence"),
        "immersive" => Some("Immersive"),
        "viewingroom" | "watch" => Some("ViewingRoom"),
        "warmup" => Some("WarmUp"),
        "gathering" => Some("Gathering"),
        "benefit" => Some("Benefit"),
        "uncut" => Some("Uncut"),
        "pilot" | "prologue" => Some("Pilot"),
        "vlog" => Some("Vlog"),
        "diary" => Some("Diary"),
        "podcast" => Some("Podcast"),
        "documentary" => Some("Documentary"),
        "record" => Some("Record"),
        "moments" => Some("Moments"),
        "handpick" => Some("Handpick"),
        "broadcast" => Some("Broadcast"),
        "tape" => Some("Tape"),
        "live" => Some("Live"),
        _ => None,
    }
}

/// 将命中的英文衍生词或短语归一化为稳定的规范短标签。
fn canonicalize_en_token(token: &str) -> String {
    let compact = compact_en_key(token);
    lookup_canonical_en(&compact)
        .map(str::to_string)
        .unwrap_or_else(|| token.trim().to_string())
}

/// 将命中的中文衍生词映射为与英文变体对齐的规范短标签。
fn canonicalize_zh_token(token: &str) -> String {
    let lowered = token.to_lowercase();
    for (needle, label) in ZH_CANONICAL_MAP {
        if lowered.contains(needle) {
            return (*label).to_string();
        }
    }
    token.trim().to_string()
}

/// 提取 `match_start` 前至多 `max_chars` 个字符的安全 UTF-8 切片。
fn prefix_window(text: &str, match_start: usize, max_chars: usize) -> &str {
    let before = &text[..match_start];
    let start = before
        .char_indices()
        .rev()
        .nth(max_chars.saturating_sub(1))
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    &before[start..]
}

/// 过滤紧跟在流媒体平台名、HDR10 或 Dolby 之后的 Plus 误匹配（前 24 字符剥离符号）。
fn is_false_plus_match(text: &str, match_start: usize, raw_token: &str) -> bool {
    let compact = compact_en_key(raw_token);
    if !matches!(compact.as_str(), "plus" | "plusversion") {
        return false;
    }
    let prefix = prefix_window(text, match_start, 24).trim_end_matches([
        ' ', '\t', '.', '_', '-', '[', ']', '(', ')', '【', '】', '（', '）',
    ]);
    !prefix.is_empty() && PLUS_FALSE_PREFIX_RE.is_match(prefix)
}

/// 过滤剧集压制说明中的「去头尾广告纯享版 / 去广告纯享版 / 无广纯享版」误匹配。
fn is_false_pure_match(text: &str, match_start: usize, raw_token: &str) -> bool {
    if !raw_token.contains("纯享") {
        return false;
    }
    let prefix = prefix_window(text, match_start, 24).trim_end_matches([
        ' ', '\t', '.', '_', '-', '[', ']', '(', ')', '【', '】', '（', '）',
    ]);
    !prefix.is_empty() && PURE_FALSE_PREFIX_RE.is_match(prefix)
}

/// 判断纯数字槽位是否属于分辨率、年份、日期或前导零集号等非变体数字。
fn is_excluded_numeric_slot(word: &str) -> bool {
    if word.starts_with('0') || word.len() >= 4 {
        return true;
    }
    matches!(
        word,
        "480" | "576" | "720" | "1080" | "1440" | "2160" | "4320"
    )
}

/// 判断标题是否包含中文字符或显式华语流媒体平台。
fn has_zh_char_or_platform(text: &str) -> bool {
    !text.is_empty() && (text.chars().any(is_chinese_char) || ZH_PLATFORM_CONTEXT_RE.is_match(text))
}

/// 判断标题是否包含中文字符、华语流媒体平台或华语综艺 WEB 发布组。
fn has_zh_variety_context(text: &str) -> bool {
    !text.is_empty() && (has_zh_char_or_platform(text) || ZH_WEB_GROUP_CONTEXT_RE.is_match(text))
}

/// 判断标题是否属于显式欧美剧/欧美平台发布语境：
/// 仅当含中文字符或显式华语平台时豁免；纯英文且命中欧美平台/组时，
/// 即使末尾为国内 WEB 抓源组（如 CHDWEB/HDSWEB/HHWEB）也仍视为欧美剧语境。
fn is_western_drama_context(text: &str) -> bool {
    if text.is_empty() || has_zh_char_or_platform(text) {
        return false;
    }
    WESTERN_SLOT_EXCLUDE_RE.is_match(text) || WESTERN_SLOT_CASE_SENSITIVE_EXCLUDE_RE.is_match(text)
}

/// 保护纯英文非华语语境下易与欧美剧单集名撞车的 Pilot / Live / Special：
/// - 紧跟 4 位年份（典型华语 PT 综艺风格）直接放行；
/// - 含中文字符或显式华语流媒体平台直接放行；
/// - 其余纯英文无年份场景下，若属 BluRay/BDRip/BDRemux/BDMV 蓝光来源，
///   或不含华语综艺 WEB 组（如 WiKi/FRDS/CMCT/BeiTai/Audies/ADE 等综合/蓝光压制组），一律按欧美单集名保护。
fn is_western_risky_context_variant(
    canonical: &str,
    after_token: &str,
    original_title: &str,
) -> bool {
    if !matches!(canonical, "Pilot" | "Live" | "Special") {
        return false;
    }
    if FOLLOWED_BY_YEAR_RE.is_match(after_token) {
        return false;
    }
    if has_zh_char_or_platform(original_title) {
        return false;
    }
    if BLURAY_SOURCE_RE.is_match(original_title) {
        return true;
    }
    !ZH_WEB_GROUP_CONTEXT_RE.is_match(original_title)
}

/// 判断词元是否为媒体/字幕扩展名（用于 Plus/Pure/Extra 后继单词判断）。
fn is_media_or_sub_ext_token(word_lower: &str) -> bool {
    matches!(
        word_lower,
        "mkv"
            | "mp4"
            | "ts"
            | "m2ts"
            | "avi"
            | "mov"
            | "wmv"
            | "flv"
            | "webm"
            | "strm"
            | "iso"
            | "rmvb"
            | "ass"
            | "srt"
            | "ssa"
            | "sup"
            | "vtt"
            | "sub"
    )
}

/// 拦截欧美剧英文单集名短语中的 Plus / Pure / Extra 误判（如 Plus.One / Pure.Evil / Extra.Credit），
/// 同时 100% 保留华语综艺单集变体及 Plus Version / Pure Version / Extra Version 多词短语。
fn is_false_en_episode_phrase(
    tail: &str,
    match_start: usize,
    match_end: usize,
    raw_token: &str,
    original_title: &str,
) -> bool {
    let compact = compact_en_key(raw_token);
    if !matches!(compact.as_str(), "plus" | "pure" | "extra") {
        return false;
    }
    let after = &tail[match_end..];
    if let Some(cap) = NEXT_EN_WORD_RE.captures(after) {
        if let Some(word_m) = cap.name("word") {
            let next_word = word_m.as_str();
            let next_lower = next_word.to_ascii_lowercase();
            if !is_media_or_sub_ext_token(&next_lower)
                && lookup_canonical_en(&next_lower).is_none()
                && !RENAMED_SLOT_GROUP_EXCLUDED.contains(&next_lower.as_str())
                && !SLOT_TECH_TOKEN_RE.is_match(next_word)
                && !ZH_PLATFORM_CONTEXT_RE.is_match(next_word)
                && !ZH_WEB_GROUP_CONTEXT_RE.is_match(next_word)
                && !WESTERN_SLOT_EXCLUDE_RE.is_match(next_word)
            {
                return true;
            }
        }
    }
    if is_western_drama_context(original_title) {
        let before = tail[..match_start].trim_matches([
            ' ', '\t', '.', '_', '-', '[', ']', '(', ')', '【', '】', '（', '）',
        ]);
        if !before.is_empty() && !TECH_BEFORE_VARIANT_RE.is_match(before) {
            return true;
        }
    }
    false
}

/// 判断当前标题是否处于允许自由槽位识别的华语综艺上下文（排除欧美平台/发布组）。
fn has_zh_variety_slot_context(text: &str) -> bool {
    if WESTERN_SLOT_EXCLUDE_RE.is_match(text)
        || WESTERN_SLOT_CASE_SENSITIVE_EXCLUDE_RE.is_match(text)
    {
        return false;
    }
    has_zh_variety_context(text)
}

/// 校验并格式化结构化槽位候选；仅在华语综艺上下文生效，排除技术词/平台/星期月份与纯集区间。
fn match_structured_slot(text: &str, original_title: &str) -> Option<String> {
    if !has_zh_variety_slot_context(original_title) {
        return None;
    }
    for cap in STRUCTURED_SLOT_RE.captures_iter(text) {
        let Some(slot_match) = cap.name("slot_sep").or_else(|| cap.name("slot_tight")) else {
            continue;
        };
        let raw_slot = slot_match.as_str().trim_matches([' ', '.', '_', '-', '\'']);
        if raw_slot.is_empty() || raw_slot.chars().count() > 32 {
            continue;
        }
        let words: Vec<&str> = raw_slot
            .split([' ', '.', '_', '-'])
            .filter(|part| !part.is_empty())
            .collect();
        if words.is_empty() || words.len() > 3 {
            continue;
        }
        if words.iter().any(|word| {
            SLOT_TECH_TOKEN_RE.is_match(word)
                || (word.chars().all(|ch| ch.is_ascii_digit()) && is_excluded_numeric_slot(word))
        }) {
            continue;
        }
        // 排除 "Open Matte" 等双词技术修饰，避免误当作综艺衍生栏目。
        if words.len() == 2
            && words[0].eq_ignore_ascii_case("open")
            && words[1].eq_ignore_ascii_case("matte")
        {
            continue;
        }
        let compact = compact_en_key(raw_slot);
        if let Some(canonical) = lookup_canonical_en(&compact) {
            if is_false_plus_match(text, slot_match.start(), raw_slot) {
                continue;
            }
            return Some(canonical.to_string());
        }
        let mut pascal = String::with_capacity(raw_slot.len());
        for word in words {
            let cleaned = word.trim_matches('\'');
            if cleaned.is_empty() {
                continue;
            }
            if cleaned.chars().all(|ch| ch.is_ascii_digit()) {
                pascal.push_str(cleaned);
                continue;
            }
            let mut chars = cleaned.chars();
            if let Some(first) = chars.next() {
                let rest: String = chars.collect();
                let already_camel = first.is_ascii_uppercase()
                    && rest.chars().any(|ch| ch.is_ascii_lowercase())
                    && rest.chars().any(|ch| ch.is_ascii_uppercase());
                if already_camel {
                    pascal.push_str(cleaned);
                } else {
                    for upper in first.to_uppercase() {
                        pascal.push(upper);
                    }
                    for lower in rest.to_lowercase().chars() {
                        pascal.push(lower);
                    }
                }
            }
        }
        if !pascal.is_empty() {
            return Some(pascal);
        }
    }
    None
}

/// 已重命名中文路径反解析允许的已知综艺自由槽位单词白名单（避免误伤英文单词单集名如 Secrets/Ozymandias/Fly/Blackwater）。
const KNOWN_VARIETY_SLOT_WORDS: &[&str] = &[
    "airport", "islander", "loading", "wish", "party", "cooking", "face", "club", "room",
    "weekend", "sunset", "travel", "chat", "meet", "meetup", "galaxy", "drama",
];

/// 判断是否为含 >=2 个驼峰大写段的多词 PascalCase 合并词（如 FriendNight / ShortDrama），
/// 排除单词首字母大写（如 Secrets / Ozymandias / Fly / Blackwater）与纯大写缩写。
fn is_multi_word_camel_case(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_uppercase() {
        return false;
    }
    let mut has_lower = false;
    let mut transitions = 0usize;
    for window in bytes.windows(2) {
        if window[0].is_ascii_lowercase() {
            has_lower = true;
            if window[1].is_ascii_uppercase() {
                transitions += 1;
            }
        }
    }
    has_lower && transitions >= 1
}

/// 已重命名路径反解析排除的已知字幕组/制作组名单（与 Python `_RENAMED_SLOT_GROUP_EXCLUDED` 对齐）。
const RENAMED_SLOT_GROUP_EXCLUDED: &[&str] = &[
    "ani",
    "audies",
    "adweb",
    "ade",
    "agsvweb",
    "ailmweb",
    "beitai",
    "btn",
    "chdbits",
    "chdweb",
    "cmct",
    "cmctv",
    "cmrg",
    "ctrlhd",
    "doa",
    "don",
    "dream",
    "edith",
    "epsilon",
    "evo",
    "flux",
    "framestor",
    "frds",
    "frogweb",
    "hares",
    "haresweb",
    "hdchina",
    "hdhome",
    "hdhweb",
    "hdptweb",
    "hdsky",
    "hdsweb",
    "hhweb",
    "hysub",
    "kitsune",
    "ktxp",
    "lilith-raws",
    "lolihouse",
    "mce",
    "mingy",
    "mweb",
    "nc-raws",
    "nekomoe kissaten",
    "ngb",
    "nogroup",
    "ntb",
    "ourbits",
    "ourtv",
    "panda",
    "pandamoon",
    "playweb",
    "pter",
    "pterweb",
    "pthome",
    "pthweb",
    "putao",
    "qhstudio",
    "rawr",
    "shark",
    "sharkweb",
    "smurf",
    "subsplease",
    "sweetsub",
    "taengoo",
    "tepes",
    "tlf",
    "toonshub",
    "ttg",
    "ubweb",
    "varyg",
    "vcb",
    "vcb-studio",
    "wiki",
    "zmweb",
    "zone",
    "织梦字幕组",
    "枫叶字幕组",
    "猎户手抄部",
    "喵萌奶茶屋",
    "漫猫字幕社",
    "霜庭云花sub",
    "北宇治字幕组",
    "氢气烤肉架",
    "云歌字幕组",
    "萌樱字幕组",
    "极影字幕社",
    "悠哈璃羽字幕社",
    "❀拨雪寻春❀",
    "樱都字幕组",
    "桜都字幕组",
];

/// 已重命名路径反解析排除的经典欧美单集名/非变体黑名单。
const RENAMED_EPISODE_TITLE_EXCLUDED: &[&str] = &[
    "secrets",
    "ozymandias",
    "fly",
    "blackwater",
    "kassa",
    "system",
    "untitled",
    "unknown",
];

/// 判断非 ASCII 方括号内容是否属于中文字幕/语言/分类/字幕组/正片噪声。
fn is_excluded_non_ascii_bracket_token(token: &str) -> bool {
    let stripped = token.trim();
    if stripped.is_empty() || stripped.chars().count() > 20 {
        return true;
    }
    let lowered = stripped.to_lowercase();
    if RENAMED_SLOT_GROUP_EXCLUDED.contains(&lowered.as_str()) {
        return true;
    }
    NON_ASCII_BRACKET_NOISE_RE.is_match(stripped)
}

/// 针对已重命名的剧集/综艺文件路径，无损反解析 `SxxExx - <VariantToken>` 与 Neo 模板末尾 `[Variant]`。
/// 规则与 Python `_match_renamed_zh_slot` 100% 对称。
fn match_renamed_cn_slot(text: &str) -> Option<String> {
    let has_chinese = text.chars().any(is_chinese_char);
    if has_chinese {
        for cap in RENAMED_CN_SLOT_RE.captures_iter(text) {
            let Some(tok_match) = cap.name("token") else {
                continue;
            };
            let token = tok_match.as_str();
            if SLOT_TECH_TOKEN_RE.is_match(token)
                || (token.chars().all(|ch| ch.is_ascii_digit()) && is_excluded_numeric_slot(token))
            {
                continue;
            }
            let lowered = token.to_lowercase();
            if RENAMED_SLOT_GROUP_EXCLUDED.contains(&lowered.as_str())
                || RENAMED_EPISODE_TITLE_EXCLUDED.contains(&lowered.as_str())
            {
                continue;
            }
            let compact = compact_en_key(token);
            if let Some(canonical) = lookup_canonical_en(&compact) {
                if is_false_plus_match(text, tok_match.start(), token) {
                    continue;
                }
                return Some(canonical.to_string());
            }
            if token.chars().all(|ch| ch.is_ascii_digit())
                || is_multi_word_camel_case(token)
                || KNOWN_VARIETY_SLOT_WORDS.contains(&compact.as_str())
            {
                return Some(token.to_string());
            }
        }
    }

    for cap in RENAMED_CN_BRACKET_TAIL_RE.captures_iter(text) {
        let Some(tok_match) = cap.name("token") else {
            continue;
        };
        let token = tok_match.as_str().trim();
        if token.is_empty() || token.chars().count() > 32 {
            continue;
        }
        let lowered = token.to_lowercase();
        if RENAMED_SLOT_GROUP_EXCLUDED.contains(&lowered.as_str())
            || RENAMED_EPISODE_TITLE_EXCLUDED.contains(&lowered.as_str())
        {
            continue;
        }
        if !token.is_ascii() {
            if has_chinese && !is_excluded_non_ascii_bracket_token(token) {
                return Some(token.to_string());
            }
            continue;
        }
        if SLOT_TECH_TOKEN_RE.is_match(token)
            || (token.chars().all(|ch| ch.is_ascii_digit()) && is_excluded_numeric_slot(token))
        {
            continue;
        }
        let compact = compact_en_key(token);
        if let Some(canonical) = lookup_canonical_en(&compact) {
            if is_false_plus_match(text, tok_match.start(), token) {
                continue;
            }
            return Some(canonical.to_string());
        }
        if token.chars().all(|ch| ch.is_ascii_digit()) {
            if !token.starts_with('0') && token.len() <= 3 {
                return Some(token.to_string());
            }
            continue;
        }
        if is_multi_word_camel_case(token) || KNOWN_VARIETY_SLOT_WORDS.contains(&compact.as_str()) {
            return Some(token.to_string());
        }
        if has_chinese && RENAMED_TITLECASE_WORD_RE.is_match(token) {
            return Some(token.to_string());
        }
    }
    None
}

/// 判断标题是否包含独立的单集号（排除 `S01E01-E12`、`S01E01-12`、`E01~E12` 等多集范围标记）。
fn has_single_episode_marker(text: &str) -> bool {
    for cap in TITLE_EPISODE_TOKEN_RE.captures_iter(text) {
        let Some(ep_m) = cap.name("ep") else {
            continue;
        };
        let before = &text[..ep_m.start()];
        let after = &text[ep_m.end()..];
        if !EPISODE_RANGE_AFTER_RE.is_match(after) && !EPISODE_RANGE_BEFORE_RE.is_match(before) {
            return true;
        }
    }
    false
}

/// 判断文本是否属于正片整季/范围混装包，若是则返回主包标记结束字节位置（用于拦截其后的混装衍生词）。
fn find_main_season_pack_end(text: &str) -> Option<usize> {
    if has_single_episode_marker(text) || STANDALONE_BONUS_DISC_RE.is_match(text) {
        return None;
    }
    if let Some(pack_m) = ZH_FULL_SEASON_PACK_RE.find(text) {
        let prefix = &text[..pack_m.start()];
        let prefix_clean = ZH_LEADING_JOINED_BONUS_RE.replace(prefix, "");
        if !ZH_VARIANT_RE.is_match(&prefix_clean) {
            return Some(pack_m.end());
        }
    }
    for cap in RANGE_EPISODE_PACK_RE.captures_iter(text) {
        let Some(range_m) = cap.name("cn_range").or_else(|| cap.name("en_range")) else {
            continue;
        };
        let prefix = &text[..range_m.start()];
        let prefix_clean = ZH_LEADING_JOINED_BONUS_RE.replace(prefix, "");
        let stripped_leading = prefix_clean.len() != prefix.len();
        let after = &text[range_m.end()..];
        if !ZH_VARIANT_RE.is_match(&prefix_clean)
            && (stripped_leading || RANGE_PACK_MIXED_AFTER_RE.is_match(after))
        {
            return Some(range_m.end());
        }
    }
    None
}

/// 判断标题是否包含独立的 `SxxE00`（排除 `E001` 与 `S01E00-E12` 整季区间）。
fn has_standalone_episode_zero(text: &str) -> bool {
    for cap in EPISODE_ZERO_RE.captures_iter(text) {
        if let Some(token) = cap.get(1) {
            let tail = &text[token.end()..];
            if !EPISODE_RANGE_TAIL_RE.is_match(tail) {
                return true;
            }
        }
    }
    false
}

/// 识别标题或文件名中的独立内容变体标识；正片返回 None。
pub(super) fn match_content_variant(
    title: &str,
    custom_rules: &PreparedVariantRules,
) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let cleaned: Cow<'_, str> = if title.contains('@') {
        AT_GROUP_RE.replace_all(title, "")
    } else {
        Cow::Borrowed(title)
    };
    let text = cleaned.as_ref();

    // 优先级 1：用户自定义规则（含已重命名路径右值 Label 反解析）
    if !custom_rules.rules.is_empty() {
        if let Some(hit) = custom_rules.match_first(text) {
            return Some(hit);
        }
    }

    // 预判定整季/范围混装包位置（覆盖全12期含加更、1-12期+纯享、第1-12期附先导片、S01E01-E12含加更等）
    let main_season_pack_end = find_main_season_pack_end(text);

    // 优先级 2：高确定性英文变体（先走纯 ASCII Teddy SIMD 快速预检）
    if EN_VARIANT_HINT_RE.is_match(text) {
        if let Some(se_cap) = SE_ANCHOR_RE.captures(text) {
            if let Some(se_token) = se_cap.get(1) {
                let tail_start = se_token.end();
                let tail = &text[tail_start..];
                // 2a. 季集之后的多词短语与高置信变体词（兼容 S01E04Preview 等紧贴写法，拦截 Plus.One/Pure.Evil/Extra.Credit 与混装包后附赠词）
                let mut offset = 0;
                while let Some(cap) = POST_SE_HIGH_CONF_EN_RE.captures_at(tail, offset) {
                    if let Some(tok) = cap.name("token") {
                        let raw = tok.as_str();
                        let abs_start = tail_start + tok.start();
                        if main_season_pack_end.is_none_or(|end| abs_start < end)
                            && !is_false_plus_match(text, abs_start, raw)
                            && !is_false_en_episode_phrase(tail, tok.start(), tok.end(), raw, title)
                        {
                            return Some(canonicalize_en_token(raw));
                        }
                        offset = tok.end();
                    } else {
                        break;
                    }
                }
                // 2b. 季集之后紧贴开头的通用英文变体词（欧美剧语境及无年份 Pilot/Live/Special 均受保护）
                if !is_western_drama_context(title) {
                    if let Some(cap) = POST_SE_CONTEXT_EN_RE.captures(tail) {
                        if let Some(tok) = cap.name("token") {
                            let raw = tok.as_str();
                            let canonical = canonicalize_en_token(raw);
                            let abs_start = tail_start + tok.start();
                            if main_season_pack_end.is_none_or(|end| abs_start < end)
                                && !is_false_plus_match(text, abs_start, raw)
                                && !is_western_risky_context_variant(
                                    &canonical,
                                    &tail[tok.end()..],
                                    title,
                                )
                            {
                                return Some(canonical);
                            }
                        }
                    }
                }
            }
        }

        // 2c. 季集之前的明确多词英文衍生短语（含独立 Bonus Disc）
        let mut offset = 0;
        while let Some(cap) = PHRASE_EN_VARIANT_RE.captures_at(text, offset) {
            if let Some(tok) = cap.name("token") {
                let raw = tok.as_str();
                if main_season_pack_end.is_none_or(|end| tok.start() < end)
                    && !is_false_plus_match(text, tok.start(), raw)
                {
                    return Some(canonicalize_en_token(raw));
                }
                offset = tok.end();
            } else {
                break;
            }
        }
    }

    // 优先级 3：结构化槽位识别（华语综艺专属衍生栏目 + 已重命名路径无损反解析）
    if let Some(slot_variant) = match_structured_slot(text, title) {
        return Some(slot_variant);
    }
    if let Some(renamed_variant) = match_renamed_cn_slot(text) {
        return Some(renamed_variant);
    }

    // 优先级 4：中文高确定性词典（纯 ASCII 标题直接跳过；整季/范围混装包附赠声明不误判为纯衍生）
    if !text.is_ascii() && main_season_pack_end.is_none() {
        for hit in ZH_VARIANT_RE.find_iter(text) {
            let raw = hit.as_str();
            if !is_false_pure_match(text, hit.start(), raw) {
                return Some(canonicalize_zh_token(raw));
            }
        }
    }

    // 优先级 5（兜底）：SxxE00 无更具体变体时归为 Pilot
    if has_standalone_episode_zero(text) {
        return Some("Pilot".to_string());
    }

    None
}

#[cfg(test)]
mod tests {
    use super::{match_content_variant, PreparedVariantRules};

    #[test]
    fn matches_variety_variants_tight_adjacent_and_refined_mappings() {
        let empty = PreparedVariantRules::default();
        let positives = [
            // 常规分隔与高置信英文词
            (
                "奔跑吧.加更.Keep.Running.S10E01.Plus.2026.2160p.WEB-DL-ADWeb.mkv",
                "Plus",
            ),
            (
                "奔跑吧.纯享.Keep.Running.S10E01.Pure.2026.2160p.WEB-DL-ADWeb.mkv",
                "Pure",
            ),
            (
                "奔跑吧.跑男的料.Keep.Running.S10E01.Extra.2026.2160p.WEB-DL-ADWeb.mkv",
                "Extra",
            ),
            (
                "音乐缘计划.歌手集结.Melody.Journey.S03E03.Gathering.2026.2160p-ADWeb.mkv",
                "Gathering",
            ),
            (
                "Call Me By Fire S06E06 Viewing Room 2026 2160p WEB-DL-ADWeb",
                "ViewingRoom",
            ),
            (
                "Call Me By Fire 2026 S06E14 Warm-Up 2160p WEB-DL-ADWeb",
                "WarmUp",
            ),
            (
                "奔跑吧 S14E01 2160p.WEB-DL.x265.DDP 2.0.Plus-ADWeb.mkv",
                "Plus",
            ),
            // 紧贴无空格写法修复验证（首字母绝不丢失，含紧贴自由槽位）
            (
                "后会友期抢鲜.I.Miss.You.S01E04Preview.2026.1080p.MGTV.WEB-DL-ADWeb.mkv",
                "Preview",
            ),
            (
                "Show.Name.S01E12Plus.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv",
                "Plus",
            ),
            (
                "Show.Name.S01E08Immersive.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv",
                "Immersive",
            ),
            (
                "Show.Name.S08E05Extra.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv",
                "Extra",
            ),
            (
                "Show.Name.S02E05VIP.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv",
                "VIP",
            ),
            (
                "Show.Name.S03E01Documentary.2026.2160p.MGTV.WEB-DL.H265-ADWeb.mkv",
                "Documentary",
            ),
            (
                "Up All Friday Night S01E22Friend Night 2026 2160p WEB-DL H265 AAC-ADWeb",
                "FriendNight",
            ),
            // 季集前多词英文短语与独立 Bonus Disc
            (
                "[20261023][后会友期 加更版 第01期].I.Miss.You.Extra.Version.2026.S01E01.mp4",
                "Plus",
            ),
            (
                "Show.Backstage.Tour.S01E01.2026.2160p.WEB-DL.H265-ADWeb.mkv",
                "Backstage",
            ),
            (
                "Show.First.Look.S01E01.2026.2160p.WEB-DL.H265-ADWeb.mkv",
                "FirstLook",
            ),
            (
                "Show.Side.Story.S01E01.2026.2160p.WEB-DL.H265-ADWeb.mkv",
                "SideStory",
            ),
            (
                "Black Hawk Down Bonus Disc 2001 480i DVD MPEG-2-GROUP",
                "Extra",
            ),
            (
                "Hard Boiled 1992 Bonus Disc 1080p BluRay AVC-GROUP",
                "Extra",
            ),
            // 拆细后的独立英文映射全覆盖
            ("Show.S01E02.SVIP.2026.2160p.WEB-DL", "VIP"),
            ("Show.S01E02.Member.2026.1080p.WEB-DL", "VIP"),
            ("Show.S01E02.Opening.2026.1080p.MGTV", "Opening"),
            ("Show.S01E02.Open.2026.1080p.TX", "Opening"),
            ("Show.S01E02.Peek.2026.720p.YK", "Peek"),
            ("Show.S01E02.Coming.2026.WEB-DL", "Preview"),
            ("Show.S01E02.Fancam.2026.2160p.iQIYI", "Pure"),
            ("Show.S01E02.Bonus.2026.2160p.WEB-DL", "Bonus"),
            ("Show.S01E02.Egg.2026.2160p.WEB-DL", "Egg"),
            ("Show.S01E02.Eggs.2026.2160p.WEB-DL", "Egg"),
            (
                "Show.S01E02.Behind.the.Scenes.2026.2160p.WEB-DL",
                "Backstage",
            ),
            ("Show.S01E02.Making.of.2026.2160p.WEB-DL", "Backstage"),
            ("Show.S01E02.Special.2026.2160p.WEB-DL", "Special"),
            ("Show.S01E02.Planning.2026.2160p.WEB-DL", "Planning"),
            ("Show.S01E02.Program.2026.2160p.WEB-DL", "Program"),
            ("Show.S01E02.Compilation.2026.2160p.WEB-DL", "Compilation"),
            ("Show.S01E02.Highlights.2026.2160p.WEB-DL", "Highlights"),
            ("Show.S01E02.Highlight.2026.2160p.WEB-DL", "Highlights"),
            ("Show.S01E02.Essence.2026.2160p.WEB-DL", "Essence"),
            ("My Little One S05E03 Binge 2026", "Binge"),
            ("Show.S01E02.Watch.2026.2160p.WEB-DL", "ViewingRoom"),
            ("Show.S01E02.Prologue.2026.2160p.WEB-DL", "Pilot"),
            ("Show.S01E02.Pilot.2026.2160p.WEB-DL", "Pilot"),
            ("Show.S01E02.Vlog.2026.2160p.WEB-DL", "Vlog"),
            ("Show.S01E02.Diary.2026.2160p.WEB-DL", "Diary"),
            ("Show.S01E02.Podcast.2026.2160p.WEB-DL", "Podcast"),
            ("Show.S01E02.Record.2026.2160p.WEB-DL", "Record"),
            ("Show.S01E02.Moments.2026.2160p.WEB-DL", "Moments"),
            ("Show.S01E02.Handpick.2026.2160p.WEB-DL", "Handpick"),
            ("Show.S01E02.Broadcast.2026.2160p.WEB-DL", "Broadcast"),
            ("Show.S01E02.Tape.2026.2160p.WEB-DL", "Tape"),
            ("Show.S01E02.Live.2026.2160p.WEB-DL", "Live"),
            // 结构化槽位识别（华语综艺专属衍生栏目）
            (
                "Up All Friday Night S01E18 Friend Night 2026 2160p WEB-DL H265-ADWeb",
                "FriendNight",
            ),
            (
                "Divas Hit the Road S08E01 Airport 2026 2160p MGTV WEB-DL H265-ADWeb",
                "Airport",
            ),
            (
                "Love Wins All S02E02 Islander 2026 1080p iQIYI WEB-DL H264-ADWeb",
                "Islander",
            ),
            (
                "Infinity and Beyond S06E01 100 2026 2160p WEB-DL H265-ADWeb",
                "100",
            ),
            ("Show S03E05 Party 2026 1080p WEB-DL H265-ADWeb", "Party"),
            (
                "China Beyond Tastes S02E01 Guide 2026 1080p TX WEB-DL H265 AAC-ADWeb",
                "Guide",
            ),
            // 已重命名中文路径槽位无损反解析
            ("花儿与少年 - S08E01 - Airport - 2160p.mkv", "Airport"),
            (
                "不想睡的星期五 - S01E01 - FriendNight - 2160p.mkv",
                "FriendNight",
            ),
            ("声生不息 - S06E01 - 100 - 2160p.mkv", "100"),
            ("我家那闺女 - S05E01 - FriendNight", "FriendNight"),
            // SxxE00 兜底 Pilot（且不抢占更具体变体）
            ("Singer S06E00 2026 2160p WEB-DL H265-ADWeb", "Pilot"),
            ("Show.S01E00.2026.1080p.WEB-DL-ADWeb", "Pilot"),
            ("Show.S01E00.Plus.2026.1080p.WEB-DL-ADWeb", "Plus"),
            // 拆细后的中文词典与优先级
            ("综艺.第1季.加时版.S01E03.2026.2160p", "Plus"),
            ("综艺.加码.S01E03.2026.2160p", "Plus"),
            ("综艺.会员Plus版.S01E03.2026.2160p", "Plus"),
            ("综艺.VIP版.S01E03.2026.2160p", "VIP"),
            ("综艺.会员版.S01E03.2026.2160p", "VIP"),
            ("综艺.会员精选.S01E03.2026.2160p", "Handpick"),
            ("综艺.抢先版.S01E03.2026.2160p", "Preview"),
            ("综艺.超前彩蛋.S01E03.2026.2160p", "Egg"),
            ("综艺.超前企划.S01E03.2026.2160p", "Planning"),
            ("综艺.超前营业.S01E03.2026.2160p", "Opening"),
            ("综艺.超前营夜.S01E03.2026.2160p", "Opening"),
            ("综艺.超长营业.S01E03.2026.2160p", "Opening"),
            ("综艺.超前探班.S01E03.2026.2160p", "Backstage"),
            ("综艺.抢先逛.S01E03.2026.2160p", "Peek"),
            ("综艺.直拍.S01E03.2026.2160p", "Pure"),
            ("综艺.沉浸版.S01E03.2026.2160p", "Immersive"),
            ("综艺.特别企划.S01E03.2026.2160p", "Planning"),
            ("综艺.重制企划.S01E03.2026.2160p", "Planning"),
            ("综艺.精编版.S01E03.2026.2160p", "Compilation"),
            ("综艺.精剪.S01E03.2026.2160p", "Compilation"),
            ("综艺.精华版.S01E03.2026.2160p", "Compilation"),
            ("综艺.特辑.S01E03.2026.2160p", "Special"),
            ("综艺.一口气.S01E03.2026.2160p", "Binge"),
            ("综艺.先导片.S01E01.2026.2160p", "Pilot"),
            ("综艺.番外.S01E03.2026.2160p", "SideStory"),
            ("综艺.彩蛋.S01E03.2026.2160p", "Egg"),
            ("综艺.花絮.S01E03.2026.2160p", "Extra"),
            ("综艺.未播.S01E03.2026.2160p", "Extra"),
            ("综艺.全纪实.S01E03.2026.2160p", "Documentary"),
            ("综艺.全纪录.S01E03.2026.2160p", "Record"),
            ("综艺.长播客.S01E03.2026.2160p", "Podcast"),
        ];
        for (title, expected) in positives {
            assert_eq!(
                match_content_variant(title, &empty).as_deref(),
                Some(expected),
                "title={title}"
            );
        }
    }

    #[test]
    fn avoids_false_positives_for_western_dramas_docs_dates_and_renamed_main() {
        let empty = PreparedVariantRules::default();
        let negatives = [
            "奔跑吧.Keep.Running.S10E01.2026.2160p.WEB-DL.H265.DDP2.0-ADWeb.mkv",
            "Special.Ops.Lioness.S01E01.2160p.WEB-DL-NTb.mkv",
            "Pure.2019.S01E01.1080p.WEB-DL-GROUP.mkv",
            "River.of.No.Return.S01E01.2026.2160p.IQ.WEB-DL-Pure@UBWEB.mkv",
            "What a Wonderful World S01E07 2025 2160p WEB-DL DDP5.1 H265-Pure@HDSWEB [在人间 第07集 | 【去头尾广告纯享版】]",
            "Lanterns.S01E04.2160p.HBOMax.WEB-DL.HDR10Plus.H.265-CHDWEB.mkv",
            "Lanterns.S01E04.2160p.HBOMax.WEB-DL.HDR10.Plus.H.265-CHDWEB.mkv",
            "Andor.S02E01.2160p.Disney.Plus.WEB-DL.H.265-FLUX.mkv",
            "Show.S01E01.2160p.Dolby.Digital.Plus.WEB-DL.H.265-GROUP.mkv",
            "Show.S01E01.2160p.Dolby.Plus.WEB-DL.H.265-GROUP.mkv",
            "Show.S01E01.2160p.Apple.TV.Plus.WEB-DL.H.265-GROUP.mkv",
            "The.Lincoln.Lawyer.S03E02.Special.Circumstances.2160p.NF.WEB-DL.H.265-CHDWEB.mkv",
            // 红队压测 P0 误杀回归防线
            "Strictly Come Dancing S24E17 Blackpool Special 1080p iP WEB-DL AAC 2.0 H.264-SAiNT",
            "Frontline S2026E02 Crisis in Venezuela 2026 1080p AMZN WEB-DL DDP 2.0 H.264-RAWR",
            "Nova S53E03 Can Dogs Talk 2026 1080p AMZN WEB-DL DDP 2.0 H.264-RAWR",
            "Beyond the Gates S02E216 Monday November 23 2026 1080p AMZN WEB-DL DDP 2.0 H.264-ZdS",
            "Beyond the Gates S02E222 Thursday December 3 2026 1080p AMZN WEB-DL DDP 2.0 H.264-ZdS",
            "Show S02E216 Monday November 23 2026 1080p MGTV WEB-DL H265-ADWeb",
            // 英文重命名路径、中文剧名+英文单集名与中文常规技术段不误触
            "Andor - S01E01 - Kassa - 2160p.mkv",
            "暗黑 - S01E01 - Secrets.mkv",
            "绝命毒师 - S05E14 - Ozymandias.mkv",
            "绝命毒师 - S03E10 - Fly - 1080p.mkv",
            "权力的游戏 - S02E09 - Blackwater - 2160p.mkv",
            "我家那闺女 - S05E01 - 2160p.mkv",
            "我家那闺女 - S05E01 - ADWeb.mkv",
            "Saturday.Night.Live.S50E01.2024.1080p.WEB-DL.H264-GROUP.mkv",
            "Show.S01E01.沉浸式体验.2026.2160p.WEB-DL-ADWeb.mkv",
            "Show.S01E001.2026.2160p.WEB-DL-ADWeb.mkv",
            "Show.S01E00-E12.2026.2160p.WEB-DL-ADWeb.mkv",
            // 结构化槽位技术词/集区间排除
            "Show S01E01 Complete 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 REPACK 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 PROPER 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 Part 1 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 Pt 2 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 V2 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 60fps 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 10bit 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 END 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 FIN 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 MULTi 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 HYBRID 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 INTERNAL 2026 2160p WEB-DL H265-ADWeb",
            "Show S01E01 E01-E25 2026 2160p WEB-DL H265-ADWeb",
        ];
        for title in negatives {
            assert_eq!(match_content_variant(title, &empty), None, "title={title}");
        }
    }

    #[test]
    fn custom_rules_support_compact_arrow_reverse_label_and_redos_guard() {
        let custom = PreparedVariantRules::new(&[
            "[unclosed(".to_string(),
            "(a+)+$ => ReDoS".to_string(),
            "万事屋=>House".to_string(),
            r"(?<=\.)SpinOff(?=\.)".to_string(),
        ]);
        assert_eq!(
            match_content_variant("开始推理吧.万事屋.The.Truth.S03E03.mkv", &custom).as_deref(),
            Some("House")
        );
        // 已重命名路径右值 Label 反解析
        assert_eq!(
            match_content_variant("开始推理吧 - S03E03 - House - 2160p.mkv", &custom).as_deref(),
            Some("House")
        );
        // 季集前的片名不误触发右值 Label 反解析
        assert_eq!(
            match_content_variant("House.of.Cards.S01E01.2160p.mkv", &custom),
            None
        );
        // 单横线 0day 风格与方括号纯数字槽位反解析 + 整季合集父目录防污染
        let empty = PreparedVariantRules::default();
        assert_eq!(
            match_content_variant(
                "大侦探 - S10E01 - Airport 2160p MGTV WEB-DL H265 DDP-ADWeb.mkv",
                &empty
            )
            .as_deref(),
            Some("Airport")
        );
        assert_eq!(
            match_content_variant(
                "大侦探 - S10E01 - ShortDrama 2160p MGTV WEB-DL H265 DDP-ADWeb.mkv",
                &empty
            )
            .as_deref(),
            Some("ShortDrama")
        );
        assert_eq!(
            match_content_variant(
                "五十公里桃花坞 - S05E01 - [100] 2025 2160p TX WEB-DL H265 DDP-ADWeb.mkv",
                &empty
            )
            .as_deref(),
            Some("100")
        );
        assert_eq!(
            match_content_variant(
                "大侦探 - S10E01 - Airport [2160p] MGTV.WEB-DL.H265.DDP-ADWeb.mkv",
                &empty
            )
            .as_deref(),
            Some("Airport")
        );
        assert_eq!(
            match_content_variant(
                "五十公里桃花坞 - S05E01 - [100] [2160p] TX.WEB-DL.H265.DDP-ADWeb.mkv",
                &empty
            )
            .as_deref(),
            Some("100")
        );
        assert_eq!(
            match_content_variant(
                "暗黑 - S01E01 - Secrets [2160p] NF.WEB-DL.H265-FLUX.mkv",
                &empty
            ),
            None
        );
        assert_eq!(
            match_content_variant(
                "暗黑 - S01E01 - Secrets 2160p NF WEB-DL H265-FLUX.mkv",
                &empty
            ),
            None
        );
        assert_eq!(
            match_content_variant("现在就出发 S04 全18期+加更 2160p-ADWeb", &empty),
            None
        );
        // Neo 最简默认模板末尾 [Variant] 反解析与防误杀
        assert_eq!(
            match_content_variant("现在就出发 - S04E02 - 2160p [Special].mkv", &empty).as_deref(),
            Some("Special")
        );
        assert_eq!(
            match_content_variant("大侦探 - S10E01 - 2160p [Airport].mkv", &empty).as_deref(),
            Some("Airport")
        );
        assert_eq!(
            match_content_variant("五十公里桃花坞 - S05E01 - 2160p [100].mkv", &empty).as_deref(),
            Some("100")
        );
        assert_eq!(
            match_content_variant("无标签剧 - S01E01 [ShortDrama].mkv", &empty).as_deref(),
            Some("ShortDrama")
        );
        assert_eq!(
            match_content_variant("暗黑 - S01E01 - 2160p [Secrets].mkv", &empty),
            None
        );
        assert_eq!(
            match_content_variant("鬼灭之刃 - S01E01 - 1080p [LoliHouse].mkv", &empty),
            None
        );
        assert_eq!(
            match_content_variant("现在就出发 S04 加更版 全16期 2160p-ADWeb", &empty).as_deref(),
            Some("Plus")
        );
    }

    #[test]
    fn collector_brackets_western_guards_season_packs_and_episode_zero_idempotence() {
        let empty = PreparedVariantRules::default();
        // 1. 完整规格版 collector 全部合法后继 + 英文标题 + 中文自由槽位 + 非 ASCII 自定义标签
        let bracket_positives = [
            (
                "大侦探 - S10E01 - [2160p] [FriendNight].WeTV.WEB-DL.H265-ADWeb.mkv",
                "FriendNight",
            ),
            ("大侦探 - S10E01 - [2160p] [Airport]-ADWeb.mkv", "Airport"),
            (
                "大侦探 - S10E01 - [2160p] [Airport]-BiVerse@ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [100].10bit.10bit-ADWeb.mkv",
                "100",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Netflix.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Amazon.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Disney+.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Apple TV+.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Discovery Channel.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].MIGU.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].CCTV.HDTV.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].Max.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].friDay.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].KKTV.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].TVING.WEB-DL.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].UHD.BluRay.H265-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].BDRip.AV1.10bit.OPUS-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].UHDTV.HLG.VP9.TrueHD-ADWeb.mkv",
                "Airport",
            ),
            (
                "大侦探 - S10E01 - [2160p] [Airport].SDR.DoVi.PCM.MP2-ADWeb.mkv",
                "Airport",
            ),
            ("Keep Running - S14E01 - 2160p [Airport].mkv", "Airport"),
            (
                "Keep Running - S14E01 - 2160p [FriendNight].mkv",
                "FriendNight",
            ),
            ("Keep Running - S14E01 - 2160p [100].mkv", "100"),
            ("现在就出发 - S04E01 - 1080p [Camp].mkv", "Camp"),
            ("现在就出发 - S04E01 - 1080p [Journey].mkv", "Journey"),
            ("现在就出发 - S04E01 - 2160p [未播].mkv", "未播"),
            ("现在就出发 - S04E01 - 2160p [售后篇].mkv", "售后篇"),
            ("Show.E00.2025.1080p.WEB-DL.H264-ADWeb.mkv", "Pilot"),
        ];
        for (title, expected) in bracket_positives {
            assert_eq!(
                match_content_variant(title, &empty).as_deref(),
                Some(expected),
                "title={title}"
            );
        }

        // 2. 严格防误杀（黑名单/字幕组/技术词/整季包/欧美剧单集名/复合短语）
        let negatives = [
            "暗黑 - S01E01 - 2160p [Secrets].mkv",
            "鬼灭之刃 - S01E01 - 1080p [LoliHouse].mkv",
            "鬼灭之刃 - S01E01 - 1080p [ANi].mkv",
            "鬼灭之刃 - S01E01 - 1080p [SweetSub].mkv",
            "剧名 - S01E01 - 2160p [10bit].mkv",
            "剧名 - S01E01 - 2160p [HDR].mkv",
            "剧名 - S01E01 - [2160p].mkv",
            "剧名 - S01E01 - 2160p [简繁中字].mkv",
            // 整季包中文数字、前置先导片+、父目录全集/合集护栏
            "五十公里桃花坞 第二季 全十期 含重逢篇+加更",
            "奔跑吧 第八季 全十二期含加更",
            "声生不息 第三季 先导片+全12期+超前营业+舞台纯享版",
            "奔跑吧.S14.全集+加更版.2160p",
            "合集+花絮",
            // 欧美剧常见单集名与复合短语防误杀（含国内蓝光/综合压制组 WiKi/FRDS/CMCT/BeiTai/Audies/ADE 与国内抓源欧美平台）
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x264-GROUP.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-WiKi.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-FRDS.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-CMCT.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-BeiTai.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-Audies.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-ADE.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.BluRay.x265-CHDWEB.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.AMZN.WEB-DL.DDP5.1.H.264-NTb.mkv",
            "Breaking.Bad.S01E01.Pilot.1080p.AMZN.WEB-DL.DDP5.1.H.264-CHDWEB.mkv",
            "The.Boys.S01E01.Live.1080p.AMZN.WEB-DL.DDP5.1.H.264-FLUX.mkv",
            "The.Boys.S01E01.Live.1080p.BluRay.x265-WiKi.mkv",
            "The.Boys.S01E01.Live.1080p.NF.WEB-DL.H.265-HDSWEB.mkv",
            "Lost.S01E01.Special.1080p.BluRay.x264-GROUP.mkv",
            "Lost.S01E01.Special.1080p.BluRay.x264-WiKi.mkv",
            "Lost.S01E01.Special.1080p.BluRay.x264-FRDS.mkv",
            "Lost.S01E01.Special.1080p.DSNP.WEB-DL.H.264-NTb.mkv",
            "Lost.S01E01.Special.1080p.DSNP.WEB-DL.H.264-HHWEB.mkv",
            "Show.S01E05.Plus.One.1080p.WEB-DL.H264-GROUP.mkv",
            "Show.S01E05.Pure.Evil.1080p.AMZN.WEB-DL.H264-NTb.mkv",
            "Show.S01E05.Extra.Credit.1080p.NF.WEB-DL.H264-FLUX.mkv",
            "Show.E00-E12.2025.1080p.WEB-DL-ADWeb.mkv",
            // 整季/范围混装包护栏（覆盖 全12期含加更版/先导片、1-12期+纯享、第1-12期附先导片、S01E01-E12含加更 等）
            "再见爱人4 全12期 含加更版/先导片 1080P WEB-DL",
            "某综艺 第一季 1-12期 + 纯享",
            "某综艺 第一季 第1-12期 附先导片",
            "某综艺 S01E01-E12 含加更 1080p",
            "某综艺 S01E01-E12 含加更版/先导片 1080p",
            "某综艺 S01E01-E12 + 纯享 1080p",
            "某综艺 S01E01-E12 附先导片 1080p",
            "某综艺 先导片+1-12期 1080p",
            "某综艺 先导片+S01E01-E12 1080p",
            "Show.S01E01-E12.2024.1080p.WEB-DL 含Plus",
            "Breaking.Bad.S01E01.Pilot.2160p.UHD.BluRay.REMUX-EPSiLON.mkv",
            "暗黑 - S01E01 - 2160p [EPSiLON].mkv",
        ];
        for title in negatives {
            assert_eq!(match_content_variant(title, &empty), None, "title={title}");
        }
        // 纯衍生范围包（无混装连接词或前置衍生词）继续保留变体识别
        assert_eq!(
            match_content_variant("奔跑吧 第01-02期 加更版 1080p", &empty).as_deref(),
            Some("Plus")
        );
        assert_eq!(
            match_content_variant("奔跑吧 S14E01-E02 加更版 1080p", &empty).as_deref(),
            Some("Plus")
        );
        assert_eq!(
            match_content_variant("现在就出发 加更版 1-12期 2160p-ADWeb", &empty).as_deref(),
            Some("Plus")
        );
    }
}
