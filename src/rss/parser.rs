use super::model::{RssError, RssItem};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

#[derive(Clone, Copy)]
enum TextField {
    Title,
    Description,
    Link,
    Pubdate,
    Nickname,
}

/// 使用 quick-xml 流式读取 RSS/Atom，避免 lxml XPath 对每个 item 的重复遍历。
pub(crate) fn parse_rss_items(xml_text: &str, max_items: usize) -> Result<Vec<RssItem>, RssError> {
    let mut reader = Reader::from_str(xml_text);

    let mut results = Vec::with_capacity(max_items.min(1024));
    let mut current_item: Option<RssItem> = None;
    let mut item_depth = 0usize;
    let mut current_field: Option<(TextField, usize)> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(event)) => {
                let name = event.name();
                let local = local_name(name.as_ref().as_bytes());
                if current_item.is_none() && is_item_node(local) {
                    current_item = Some(RssItem::default());
                    item_depth = 1;
                    current_field = None;
                    continue;
                }

                if let Some(item) = current_item.as_mut() {
                    item_depth += 1;
                    handle_start_field(
                        &event,
                        name.as_ref().as_bytes(),
                        local,
                        item,
                        item_depth,
                        &mut current_field,
                    )?;
                }
            }
            Ok(Event::Empty(event)) => {
                let name = event.name();
                let local = local_name(name.as_ref().as_bytes());
                if let Some(item) = current_item.as_mut() {
                    handle_empty_field(
                        &event,
                        name.as_ref().as_bytes(),
                        local,
                        item,
                        item_depth + 1,
                    )?;
                }
            }
            Ok(Event::Text(event)) => {
                if let (Some(item), Some((field, _))) = (current_item.as_mut(), current_field) {
                    // 输入按 UTF-8 字符串读取，实体引用由 GeneralRef 事件单独处理
                    append_text_field(item, field, event.as_ref());
                }
            }
            Ok(Event::CData(event)) => {
                if let (Some(item), Some((field, _))) = (current_item.as_mut(), current_field) {
                    append_text_field(item, field, event.as_ref());
                }
            }
            Ok(Event::GeneralRef(event)) => {
                if let (Some(item), Some((field, _))) = (current_item.as_mut(), current_field) {
                    let text = resolve_general_ref(&event)?;
                    append_text_field(item, field, &text);
                }
            }
            Ok(Event::End(event)) => {
                let name = event.name();
                let local = local_name(name.as_ref().as_bytes());
                if current_item.is_some() && item_depth == 1 && is_item_node(local) {
                    if let Some(item) = current_item.take() {
                        if let Some(item) = finalize_item(item) {
                            results.push(item);
                            if results.len() >= max_items {
                                break;
                            }
                        }
                    }
                    item_depth = 0;
                    current_field = None;
                    continue;
                }

                if current_item.is_some() && item_depth > 0 {
                    if current_field
                        .map(|(_, depth)| depth == item_depth)
                        .unwrap_or(false)
                    {
                        current_field = None;
                    }
                    item_depth = item_depth.saturating_sub(1);
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(RssError::from_display(err));
            }
            _ => {}
        }
    }

    Ok(results)
}

/// 判断标签是否属于标准 RSS/Atom/RDF 主命名空间（无前缀或 atom:/rss:/rdf:），排除 media: 等扩展标签抢占。
fn is_primary_feed_tag(raw_name: &[u8]) -> bool {
    let Some(colon_pos) = raw_name.iter().position(|byte| *byte == b':') else {
        return true;
    };
    let prefix = &raw_name[..colon_pos];
    prefix.eq_ignore_ascii_case(b"atom")
        || prefix.eq_ignore_ascii_case(b"rss")
        || prefix.eq_ignore_ascii_case(b"rdf")
}

/// 处理开始标签，记录当前需要采集文本的字段和链接属性。
fn handle_start_field(
    event: &BytesStart<'_>,
    raw_name: &[u8],
    local: &[u8],
    item: &mut RssItem,
    depth: usize,
    current_field: &mut Option<(TextField, usize)>,
) -> Result<(), RssError> {
    if depth == 2 && is_primary_feed_tag(raw_name) {
        if local.eq_ignore_ascii_case(b"enclosure") {
            fill_enclosure(event, item)?;
            return Ok(());
        }

        if local.eq_ignore_ascii_case(b"link") && fill_atom_link(event, item)? {
            // Atom link 的地址在 href 属性中，不再采集标签文本。
            return Ok(());
        }
    }

    if current_field.is_none() {
        if let Some(field) = pick_text_field(raw_name, local, depth, item) {
            *current_field = Some((field, depth));
        }
    }
    Ok(())
}

/// 处理空标签，覆盖 Atom 的 link href 和 RSS 的 enclosure。
fn handle_empty_field(
    event: &BytesStart<'_>,
    raw_name: &[u8],
    local: &[u8],
    item: &mut RssItem,
    depth: usize,
) -> Result<(), RssError> {
    if depth != 2 || !is_primary_feed_tag(raw_name) {
        return Ok(());
    }
    if local.eq_ignore_ascii_case(b"enclosure") {
        fill_enclosure(event, item)?;
    } else if local.eq_ignore_ascii_case(b"link") {
        fill_atom_link(event, item)?;
    }
    Ok(())
}

/// 根据标签名、层级深度与命名空间选择当前文本字段，防止 `<source><title>` / `<media:title>` 抢占主标题。
fn pick_text_field(
    raw_name: &[u8],
    local: &[u8],
    depth: usize,
    item: &RssItem,
) -> Option<TextField> {
    if local.eq_ignore_ascii_case(b"creator") && item.nickname.is_empty() {
        return Some(TextField::Nickname);
    }
    if depth != 2 || !is_primary_feed_tag(raw_name) {
        return None;
    }
    if local.eq_ignore_ascii_case(b"title") && item.title.is_empty() {
        return Some(TextField::Title);
    }
    if (local.eq_ignore_ascii_case(b"description") || local.eq_ignore_ascii_case(b"summary"))
        && item.description.is_empty()
    {
        return Some(TextField::Description);
    }
    if local.eq_ignore_ascii_case(b"link") && item.link.is_empty() {
        return Some(TextField::Link);
    }
    if (local.eq_ignore_ascii_case(b"pubDate")
        || local.eq_ignore_ascii_case(b"published")
        || local.eq_ignore_ascii_case(b"updated"))
        && item.pubdate.is_empty()
    {
        return Some(TextField::Pubdate);
    }
    None
}

/// 追加文本字段内容，兼容 CDATA 和带内联标签的描述。
fn append_text_field(item: &mut RssItem, field: TextField, text: &str) {
    if text.is_empty() {
        return;
    }
    match field {
        TextField::Title => item.title.push_str(text),
        TextField::Description => item.description.push_str(text),
        TextField::Link => item.link.push_str(text),
        TextField::Pubdate => item.pubdate.push_str(text),
        TextField::Nickname => item.nickname.push_str(text),
    }
}

/// 解析 XML 通用实体与常见 HTML 命名实体，确保与 Python RSS 路径输出一致。
fn resolve_general_ref(event: &BytesRef<'_>) -> Result<String, RssError> {
    if let Some(value) = event.resolve_char_ref().map_err(RssError::from_display)? {
        return Ok(value.to_string());
    }
    let resolved = match event.as_ref() {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "apos" => "'".to_string(),
        "quot" => "\"".to_string(),
        "nbsp" => "\u{00A0}".to_string(),
        "mdash" => "\u{2014}".to_string(),
        "ndash" => "\u{2013}".to_string(),
        "hellip" => "\u{2026}".to_string(),
        "copy" => "\u{00A9}".to_string(),
        "reg" => "\u{00AE}".to_string(),
        "trade" => "\u{2122}".to_string(),
        "lsquo" => "\u{2018}".to_string(),
        "rsquo" => "\u{2019}".to_string(),
        "ldquo" => "\u{201C}".to_string(),
        "rdquo" => "\u{201D}".to_string(),
        "bull" => "\u{2022}".to_string(),
        "middot" => "\u{00B7}".to_string(),
        "times" => "\u{00D7}".to_string(),
        "divide" => "\u{00F7}".to_string(),
        "deg" => "\u{00B0}".to_string(),
        "plusmn" => "\u{00B1}".to_string(),
        "laquo" => "\u{00AB}".to_string(),
        "raquo" => "\u{00BB}".to_string(),
        "euro" => "\u{20AC}".to_string(),
        "pound" => "\u{00A3}".to_string(),
        "yen" => "\u{00A5}".to_string(),
        "cent" => "\u{00A2}".to_string(),
        "sect" => "\u{00A7}".to_string(),
        "para" => "\u{00B6}".to_string(),
        "ensp" => "\u{2002}".to_string(),
        "emsp" => "\u{2003}".to_string(),
        "thinsp" => "\u{2009}".to_string(),
        "larr" => "\u{2190}".to_string(),
        "rarr" => "\u{2192}".to_string(),
        "uarr" => "\u{2191}".to_string(),
        "darr" => "\u{2193}".to_string(),
        other => format!("&{other};"),
    };
    Ok(resolved)
}

/// 解析 RSS enclosure length 字段，兼容千分位逗号、浮点数并将非法或负值钳制为 0。
fn parse_rss_non_negative_size(raw: &str) -> i64 {
    let cleaned = raw.trim().replace([',', ' '], "");
    if cleaned.is_empty() {
        return 0;
    }
    if let Ok(value) = cleaned.parse::<i64>() {
        return value.max(0);
    }
    if let Ok(value) = cleaned.parse::<f64>() {
        if value.is_finite() && value > 0.0 {
            return value as i64;
        }
    }
    0
}

/// 从 enclosure 标签读取下载链接和大小。
fn fill_enclosure(event: &BytesStart<'_>, item: &mut RssItem) -> Result<(), RssError> {
    fill_enclosure_from_attr(event, item, b"url")
}

/// 按指定地址属性读取下载链接，并同步读取 length 大小。
fn fill_enclosure_from_attr(
    event: &BytesStart<'_>,
    item: &mut RssItem,
    url_attr: &[u8],
) -> Result<(), RssError> {
    if !item.enclosure.is_empty() {
        return Ok(());
    }
    if let Some(url) = attr_value(event, url_attr)? {
        item.enclosure = url;
    }
    if let Some(length) = attr_value(event, b"length")? {
        item.size = parse_rss_non_negative_size(&length);
    }
    Ok(())
}

/// 按 Atom rel 分离详情页和 enclosure 下载地址；返回该标签是否带 href。
fn fill_atom_link(event: &BytesStart<'_>, item: &mut RssItem) -> Result<bool, RssError> {
    let Some(href) = attr_value(event, b"href")? else {
        return Ok(false);
    };
    let rel = attr_value(event, b"rel")?.unwrap_or_default();
    if rel.eq_ignore_ascii_case("enclosure") {
        fill_enclosure_from_attr(event, item, b"href")?;
    } else if (rel.is_empty() || rel.eq_ignore_ascii_case("alternate")) && item.link.is_empty() {
        item.link = href;
    }
    Ok(true)
}

/// 读取并反转义指定属性值。
fn attr_value(event: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, RssError> {
    for attr in event.attributes().with_checks(false) {
        let attr = attr.map_err(RssError::from_display)?;
        if attr.key.as_ref().as_bytes().eq_ignore_ascii_case(name) {
            let value = attr
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(RssError::from_display)?;
            return Ok(Some(value.trim().to_string()));
        }
    }
    Ok(None)
}

/// 完成单条 RSS item 的兼容性整理，保留原 Python 逻辑的跳过条件。
fn finalize_item(mut item: RssItem) -> Option<RssItem> {
    item.title = item.title.trim().to_string();
    item.description = item.description.trim().to_string();
    item.link = item.link.trim().to_string();
    item.enclosure = item.enclosure.trim().to_string();
    item.pubdate = item.pubdate.trim().to_string();
    item.nickname = item.nickname.trim().to_string();

    if item.title.is_empty() {
        return None;
    }
    if item.enclosure.is_empty() {
        if item.link.is_empty() {
            return None;
        }
        item.enclosure = item.link.clone();
    }
    Some(item)
}

/// 解析 RSS/Atom 常见日期格式并返回时间戳。
pub(crate) fn parse_pubdate_timestamp(value: &str) -> Option<i64> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(datetime) = DateTime::parse_from_rfc2822(trimmed) {
        return Some(datetime.timestamp());
    }
    if let Ok(datetime) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(datetime.timestamp());
    }
    if let Some(timestamp) = parse_utc_suffix_datetime(trimmed) {
        return Some(timestamp);
    }
    parse_local_naive_datetime(trimmed)
}

/// 兼容部分站点输出的 UTC/GMT 文本后缀。
fn parse_utc_suffix_datetime(value: &str) -> Option<i64> {
    for suffix in [" UTC", " GMT"] {
        let Some(stripped) = value.strip_suffix(suffix) else {
            continue;
        };
        for format in [
            "%a, %d %b %Y %H:%M:%S",
            "%d %b %Y %H:%M:%S",
            "%Y-%m-%d %H:%M:%S",
            "%Y-%m-%dT%H:%M:%S",
        ] {
            if let Ok(naive) = NaiveDateTime::parse_from_str(stripped.trim(), format) {
                return Some(Utc.from_utc_datetime(&naive).timestamp());
            }
        }
    }
    None
}

/// 解析不带时区的日期格式，并按系统本地时区解释。
fn parse_local_naive_datetime(value: &str) -> Option<i64> {
    for format in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
        "%d %b %Y %H:%M:%S",
        "%a, %d %b %Y %H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(value, format) {
            return local_timestamp(naive);
        }
    }
    for format in ["%Y-%m-%d", "%Y/%m/%d", "%d %b %Y"] {
        if let Ok(date) = NaiveDate::parse_from_str(value, format) {
            return local_timestamp(NaiveDateTime::new(date, NaiveTime::MIN));
        }
    }
    None
}

/// 将本地无时区时间转换为时间戳，处理夏令时歧义时取较早值。
fn local_timestamp(naive: NaiveDateTime) -> Option<i64> {
    Local
        .from_local_datetime(&naive)
        .single()
        .or_else(|| Local.from_local_datetime(&naive).earliest())
        .map(|datetime| datetime.timestamp())
}

/// 判断当前标签是否为 RSS item 或 Atom entry。
fn is_item_node(local: &[u8]) -> bool {
    local.eq_ignore_ascii_case(b"item") || local.eq_ignore_ascii_case(b"entry")
}

/// 提取 XML 名称的本地部分，用于兼容 dc:creator 这类命名空间字段。
fn local_name(raw: &[u8]) -> &[u8] {
    raw.rsplit(|byte| *byte == b':').next().unwrap_or(raw)
}

#[cfg(test)]
mod tests {
    use super::parse_rss_items;

    /// 验证纯 Rust 解析器能够读取 RSS 和补齐 enclosure。
    #[test]
    fn parses_rss_without_python_runtime() {
        let xml = "<rss><channel><item><title>Movie</title><link>https://example.com/1</link></item></channel></rss>";
        let items = parse_rss_items(xml, 10).expect("valid rss");

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Movie");
        assert_eq!(items[0].enclosure, "https://example.com/1");
    }

    /// 验证不完整条目不会进入结果列表。
    #[test]
    fn skips_incomplete_items() {
        let xml = "<rss><channel><item><title>No Link</title></item></channel></rss>";
        let items = parse_rss_items(xml, 10).expect("valid rss");

        assert!(items.is_empty());
    }

    /// 验证 Atom 详情链接与 enclosure 下载链接不受标签顺序影响。
    #[test]
    fn atom_links_split_detail_and_enclosure_in_any_order() {
        let detail = r#"<link rel="alternate" href="https://example.com/detail/1"/>"#;
        let download = r#"<link rel="enclosure" type="application/x-bittorrent" href="https://example.com/download/1.torrent" length="12345"/>"#;
        for links in [format!("{detail}{download}"), format!("{download}{detail}")] {
            let xml = format!("<feed><entry><title>Movie</title>{links}</entry></feed>");
            let items = parse_rss_items(&xml, 10).expect("valid atom");

            assert_eq!(items.len(), 1);
            assert_eq!(items[0].link, "https://example.com/detail/1");
            assert_eq!(items[0].enclosure, "https://example.com/download/1.torrent");
            assert_eq!(items[0].size, 12345);
        }
    }

    /// 验证没有 rel 的 Atom link 视为详情地址。
    #[test]
    fn atom_link_without_rel_is_detail() {
        let xml = r#"<feed><entry><title>Movie</title><link href="https://example.com/detail/2"/><link rel="enclosure" href="https://example.com/download/2.torrent" length="7"/></entry></feed>"#;
        let items = parse_rss_items(xml, 10).expect("valid atom");

        assert_eq!(items[0].link, "https://example.com/detail/2");
        assert_eq!(items[0].enclosure, "https://example.com/download/2.torrent");
        assert_eq!(items[0].size, 7);
    }

    /// 验证成对写法的 Atom link 与自闭合写法行为一致。
    #[test]
    fn atom_paired_links_split_detail_and_enclosure() {
        let xml = r#"<feed><entry><title>Movie</title><link rel="enclosure" href="https://example.com/download/3.torrent" length="99"></link><link rel="alternate" href="https://example.com/detail/3"></link></entry></feed>"#;
        let items = parse_rss_items(xml, 10).expect("valid atom");

        assert_eq!(items[0].link, "https://example.com/detail/3");
        assert_eq!(items[0].enclosure, "https://example.com/download/3.torrent");
        assert_eq!(items[0].size, 99);
    }

    /// 验证只有 enclosure 链接时不会把下载地址写入详情链接。
    #[test]
    fn atom_enclosure_only_does_not_fill_detail_link() {
        let xml = r#"<feed><entry><title>Movie</title><link rel="enclosure" href="https://example.com/download/4.torrent" length="5"/></entry></feed>"#;
        let items = parse_rss_items(xml, 10).expect("valid atom");

        assert_eq!(items[0].link, "");
        assert_eq!(items[0].enclosure, "https://example.com/download/4.torrent");
        assert_eq!(items[0].size, 5);
    }

    /// 验证嵌套 source/media 标题不抢占主标题、逗号/浮点 length 兼容及 HTML 命名实体解码。
    #[test]
    fn ignores_nested_and_media_titles_parses_formatted_length_and_html_entities() {
        let xml = r#"
        <rss xmlns:media="http://search.yahoo.com/mrss/">
          <channel>
            <item>
              <source><title>Source Title</title></source>
              <media:title>Media Title</media:title>
              <title>Main &mdash; Title&nbsp;2026</title>
              <description>Hello <b>World</b></description>
              <link>https://example.com/1</link>
              <enclosure url="https://example.com/1.torrent" length="1,234,567" />
            </item>
            <item>
              <title>Float Size</title>
              <link>https://example.com/2</link>
              <enclosure url="https://example.com/2.torrent" length="2048.0" />
            </item>
          </channel>
        </rss>
        "#;
        let items = parse_rss_items(xml, 10).expect("valid rss");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Main \u{2014} Title\u{00A0}2026");
        assert_eq!(items[0].description, "Hello World");
        assert_eq!(items[0].size, 1_234_567);
        assert_eq!(items[1].size, 2048);
    }
}
