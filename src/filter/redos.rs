use std::collections::HashSet;

const MAX_REGEX_PATTERN_LENGTH: usize = 2000;
const MAX_EXPLICIT_REPEAT: usize = 1000;

#[derive(Debug, Clone)]
enum Node {
    Literal(char),
    CharClass {
        negated: bool,
        chars: Option<Vec<char>>,
    },
    Category,
    Any,
    Anchor,
    Backref,
    Group(Vec<Vec<Node>>),
    Assertion(Vec<Vec<Node>>),
    Repeat {
        min: usize,
        max: Option<usize>,
        inner: Box<Node>,
    },
}

/// 基于正则语法树检测潜在灾难性回溯（ReDoS）风险，口径与 Python `has_regex_redos_risk` 对齐。
pub(crate) fn has_regex_redos_risk(pattern: &str) -> bool {
    if pattern.chars().count() > MAX_REGEX_PATTERN_LENGTH {
        return true;
    }
    let chars: Vec<char> = pattern.chars().collect();
    let mut parser = RegexAstParser {
        chars: &chars,
        pos: 0,
    };
    let Some(branches) = parser.parse_alternation(false) else {
        // 语法错误交给正则编译器处理（降级为不匹配），不在此误判
        return false;
    };
    walk_branches(&branches, false)
}

struct RegexAstParser<'a> {
    chars: &'a [char],
    pos: usize,
}

impl<'a> RegexAstParser<'a> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alternation(&mut self, stop_at_rparen: bool) -> Option<Vec<Vec<Node>>> {
        let mut branches = Vec::new();
        branches.push(self.parse_sequence(stop_at_rparen)?);
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_sequence(stop_at_rparen)?);
        }
        if stop_at_rparen {
            if self.peek() != Some(')') {
                return None;
            }
            self.pos += 1;
        }
        Some(branches)
    }

    fn parse_sequence(&mut self, stop_at_rparen: bool) -> Option<Vec<Node>> {
        let mut nodes = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || (stop_at_rparen && ch == ')') {
                break;
            }
            if ch == ')' && !stop_at_rparen {
                return None;
            }
            let atom = self.parse_atom()?;
            if let Some((min, max)) = self.try_parse_quantifier() {
                nodes.push(Node::Repeat {
                    min,
                    max,
                    inner: Box::new(atom),
                });
            } else {
                nodes.push(atom);
            }
        }
        Some(nodes)
    }

    fn parse_atom(&mut self) -> Option<Node> {
        let ch = self.next()?;
        match ch {
            '.' => Some(Node::Any),
            '^' | '$' => Some(Node::Anchor),
            '\\' => self.parse_escape(),
            '[' => self.parse_char_class(),
            '(' => self.parse_group(),
            '*' | '+' | '?' => None,
            other => Some(Node::Literal(other)),
        }
    }

    fn parse_escape(&mut self) -> Option<Node> {
        let ch = self.next()?;
        match ch {
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => Some(Node::Category),
            'b' | 'B' | 'A' | 'Z' | 'z' => Some(Node::Anchor),
            '1'..='9' => Some(Node::Backref),
            'n' => Some(Node::Literal('\n')),
            'r' => Some(Node::Literal('\r')),
            't' => Some(Node::Literal('\t')),
            'x' => {
                // \xHH
                let hex = self.read_hex(2);
                Some(hex.map(Node::Literal).unwrap_or(Node::Category))
            }
            'u' => {
                let hex = self.read_hex(4);
                Some(hex.map(Node::Literal).unwrap_or(Node::Category))
            }
            'p' | 'P' => {
                if self.peek() == Some('{') {
                    self.pos += 1;
                    while let Some(c) = self.next() {
                        if c == '}' {
                            break;
                        }
                    }
                }
                Some(Node::Category)
            }
            other => Some(Node::Literal(other)),
        }
    }

    fn read_hex(&mut self, count: usize) -> Option<char> {
        if self.pos + count > self.chars.len() {
            return None;
        }
        let s: String = self.chars[self.pos..self.pos + count].iter().collect();
        let val = u32::from_str_radix(&s, 16).ok()?;
        self.pos += count;
        char::from_u32(val)
    }

    fn parse_char_class(&mut self) -> Option<Node> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut chars: Option<Vec<char>> = if negated { None } else { Some(Vec::new()) };
        let mut first = true;
        let mut last_literal: Option<char> = None;
        while let Some(ch) = self.next() {
            if ch == ']' && !first {
                return Some(Node::CharClass { negated, chars });
            }
            first = false;
            if ch == '\\' {
                let esc = self.next()?;
                match esc {
                    'd' | 'D' | 'w' | 'W' | 's' | 'S' | 'p' | 'P' => {
                        chars = None;
                        last_literal = None;
                    }
                    other => {
                        let mapped = match other {
                            'n' => '\n',
                            'r' => '\r',
                            't' => '\t',
                            c => c,
                        };
                        if let Some(list) = chars.as_mut() {
                            list.push(mapped);
                        }
                        last_literal = Some(mapped);
                    }
                }
                continue;
            }
            if ch == '-' && last_literal.is_some() && self.peek().is_some_and(|c| c != ']') {
                let start = last_literal.take().unwrap();
                let end = match self.next()? {
                    '\\' => self.next()?,
                    c => c,
                };
                if let Some(list) = chars.as_mut() {
                    let lo = start as u32;
                    let hi = end as u32;
                    if hi >= lo && (hi - lo) <= 256 {
                        for code in lo..=hi {
                            if let Some(c) = char::from_u32(code) {
                                list.push(c);
                            }
                        }
                    } else {
                        chars = None;
                    }
                }
                continue;
            }
            if let Some(list) = chars.as_mut() {
                list.push(ch);
            }
            last_literal = Some(ch);
        }
        None
    }

    fn parse_group(&mut self) -> Option<Node> {
        let mut is_assertion = false;
        if self.peek() == Some('?') {
            self.pos += 1;
            match self.peek()? {
                ':' => {
                    self.pos += 1;
                }
                '=' | '!' => {
                    self.pos += 1;
                    is_assertion = true;
                }
                '<' => {
                    self.pos += 1;
                    match self.peek()? {
                        '=' | '!' => {
                            self.pos += 1;
                            is_assertion = true;
                        }
                        _ => {
                            // (?<name>...)
                            while let Some(c) = self.next() {
                                if c == '>' {
                                    break;
                                }
                            }
                        }
                    }
                }
                'P' => {
                    self.pos += 1;
                    if self.peek() == Some('<') {
                        while let Some(c) = self.next() {
                            if c == '>' {
                                break;
                            }
                        }
                    } else if self.peek() == Some('=') {
                        while let Some(c) = self.next() {
                            if c == ')' {
                                return Some(Node::Backref);
                            }
                        }
                        return None;
                    }
                }
                '>' => {
                    // 原子分组 (?>...)，不触发跨组回溯，保守按普通分组解析
                    self.pos += 1;
                }
                '#' => {
                    // (?#comment)
                    while let Some(c) = self.next() {
                        if c == ')' {
                            return Some(Node::Anchor);
                        }
                    }
                    return None;
                }
                _ => {
                    // 内联标志 (?imsx-imsx) 或 (?imsx:...)
                    while let Some(c) = self.peek() {
                        if c == ')' {
                            self.pos += 1;
                            return Some(Node::Anchor);
                        }
                        if c == ':' {
                            self.pos += 1;
                            break;
                        }
                        if c.is_ascii_alphabetic() || c == '-' {
                            self.pos += 1;
                        } else {
                            return None;
                        }
                    }
                }
            }
        }
        let branches = self.parse_alternation(true)?;
        if is_assertion {
            Some(Node::Assertion(branches))
        } else {
            Some(Node::Group(branches))
        }
    }

    fn try_parse_quantifier(&mut self) -> Option<(usize, Option<usize>)> {
        let result = match self.peek()? {
            '*' => {
                self.pos += 1;
                (0, None)
            }
            '+' => {
                self.pos += 1;
                (1, None)
            }
            '?' => {
                self.pos += 1;
                (0, Some(1))
            }
            '{' => {
                let saved = self.pos;
                self.pos += 1;
                let Some((min, max)) = self.parse_brace_quantifier() else {
                    self.pos = saved;
                    return None;
                };
                (min, max)
            }
            _ => return None,
        };
        // 消费懒惰 '?' 或占有 '+' 修饰符
        if matches!(self.peek(), Some('?') | Some('+')) {
            self.pos += 1;
        }
        Some(result)
    }

    fn parse_brace_quantifier(&mut self) -> Option<(usize, Option<usize>)> {
        let min = self.read_usize()?;
        match self.peek()? {
            '}' => {
                self.pos += 1;
                Some((min, Some(min)))
            }
            ',' => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Some((min, None));
                }
                let max = self.read_usize()?;
                if self.peek() != Some('}') {
                    return None;
                }
                self.pos += 1;
                Some((min, Some(max)))
            }
            _ => None,
        }
    }

    fn read_usize(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse::<usize>().ok()
    }
}

fn is_ambiguous_repeat(min_rep: usize, max_rep: Option<usize>) -> bool {
    match max_rep {
        None => true,
        Some(max) => (max > min_rep && max > 1) || max >= 20,
    }
}

fn is_unbounded_wildcard(node: &Node) -> bool {
    let Node::Repeat {
        max: None, inner, ..
    } = node
    else {
        return false;
    };
    matches!(
        inner.as_ref(),
        Node::Any | Node::CharClass { .. } | Node::Category
    )
}

fn branch_can_match_empty(nodes: &[Node]) -> bool {
    for node in nodes {
        match node {
            Node::Anchor | Node::Assertion(_) => continue,
            Node::Repeat { min, inner, .. } => {
                if *min > 0 && !node_can_match_empty(inner) {
                    return false;
                }
            }
            Node::Group(branches) => {
                if !branches.iter().any(|branch| branch_can_match_empty(branch)) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn node_can_match_empty(node: &Node) -> bool {
    match node {
        Node::Anchor | Node::Assertion(_) => true,
        Node::Group(branches) => branches.iter().any(|branch| branch_can_match_empty(branch)),
        Node::Repeat { min, inner, .. } => *min == 0 || node_can_match_empty(inner),
        _ => false,
    }
}

fn insert_folded_char(set: &mut HashSet<char>, ch: char) {
    for c in ch.to_lowercase() {
        set.insert(c);
    }
    for c in ch.to_uppercase() {
        set.insert(c);
    }
}

fn node_leading_charset(node: &Node) -> Option<HashSet<char>> {
    match node {
        Node::Literal(ch) => {
            let mut set = HashSet::new();
            insert_folded_char(&mut set, *ch);
            Some(set)
        }
        Node::CharClass {
            negated: false,
            chars: Some(list),
        } => {
            let mut set = HashSet::new();
            for ch in list {
                insert_folded_char(&mut set, *ch);
            }
            Some(set)
        }
        Node::Group(branches) => {
            if branches.len() == 1 {
                branch_leading_charset(&branches[0])
            } else {
                let mut combined = HashSet::new();
                for branch in branches {
                    let sub = branch_leading_charset(branch)?;
                    combined.extend(sub);
                }
                Some(combined)
            }
        }
        Node::Repeat { min, inner, .. } => {
            if *min == 0 {
                None
            } else {
                node_leading_charset(inner)
            }
        }
        _ => None,
    }
}

fn branch_leading_charset(branch: &[Node]) -> Option<HashSet<char>> {
    let first = branch
        .iter()
        .find(|node| !matches!(node, Node::Anchor | Node::Assertion(_)))?;
    node_leading_charset(first)
}

fn branches_may_overlap(branches: &[Vec<Node>]) -> bool {
    // 对齐 Python re._parser 对 BRANCH 的公共字面量前缀提取：
    // 如 `(?:CHS|CHT)+` 剥离公共精确前缀 `CH` 后剩余 `S`/`T` 互斥，不误判为重叠；
    // 而 `(a|aa)+` 剥离 `a` 后出现空分支，仍判定为重叠。
    let mut common_prefix = 0usize;
    if let Some((first, rest)) = branches.split_first() {
        loop {
            let Some(Node::Literal(first_ch)) = first.get(common_prefix) else {
                break;
            };
            if rest.iter().all(|branch| {
                matches!(branch.get(common_prefix), Some(Node::Literal(ch)) if ch == first_ch)
            }) {
                common_prefix += 1;
            } else {
                break;
            }
        }
    }

    let mut seen: Vec<HashSet<char>> = Vec::new();
    for branch in branches {
        let tail = &branch[common_prefix..];
        if branch_can_match_empty(tail) {
            return true;
        }
        let Some(charset) = branch_leading_charset(tail) else {
            return true;
        };
        if seen.iter().any(|prev| !prev.is_disjoint(&charset)) {
            return true;
        }
        seen.push(charset);
    }
    false
}

fn walk_branches(branches: &[Vec<Node>], inside_repeat: bool) -> bool {
    if inside_repeat && branches.len() > 1 && branches_may_overlap(branches) {
        return true;
    }
    for branch in branches {
        if walk_sequence(branch, inside_repeat) {
            return true;
        }
    }
    false
}

fn walk_sequence(nodes: &[Node], inside_repeat: bool) -> bool {
    let mut wildcard_run = 0usize;
    for node in nodes {
        if is_unbounded_wildcard(node) {
            wildcard_run += 1;
            if wildcard_run >= 4 {
                return true;
            }
        } else {
            wildcard_run = 0;
        }
        match node {
            Node::Repeat { min, max, inner } => {
                if let Some(max_val) = max {
                    if *max_val > MAX_EXPLICIT_REPEAT {
                        return true;
                    }
                }
                let ambiguous = is_ambiguous_repeat(*min, *max);
                let variable_repeat = max.is_none() || *max != Some(*min);
                if inside_repeat && (ambiguous || variable_repeat) {
                    return true;
                }
                if walk_node(inner, inside_repeat || ambiguous) {
                    return true;
                }
            }
            Node::Group(branches) => {
                if walk_branches(branches, inside_repeat) {
                    return true;
                }
            }
            Node::Assertion(branches) => {
                if walk_branches(branches, false) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn walk_node(node: &Node, inside_repeat: bool) -> bool {
    match node {
        Node::Group(branches) => walk_branches(branches, inside_repeat),
        Node::Assertion(branches) => walk_branches(branches, false),
        Node::Repeat { .. } => walk_sequence(std::slice::from_ref(node), inside_repeat),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::has_regex_redos_risk;

    #[test]
    fn aligns_with_python_redos_guard_cases() {
        let allowed = [
            "(?:CHS|CHT)+",
            "(?:foo|bar){2}",
            r"(\d+){2}",
            "(?:ab|ac|ad)+",
            "(?:a|ab){2}",
            "(?:foo|foobar){2}",
            "(a+){2}",
            "(a?){2}",
            "(.+){2}",
            "(.*){2}",
            "(a|){2}",
            r"(?i)(\bBlu-?Ray\b.*\b(?:VC-?1|AVC|MPEG-?2)\b|\b(?:UHD|4K|2160p)\b.*\bBlu-?Ray\b.*\b(?:HEVC|H\.?265)\b)",
            r"(?<![a-z0-9])(chs|cht)(?![a-z0-9])",
        ];
        for pattern in allowed {
            assert!(
                !has_regex_redos_risk(pattern),
                "expected pattern to be allowed: {pattern}"
            );
        }

        let blocked = [
            "a{1,2000}",
            ".*.*.*.*x",
            "(a+)+$",
            "(a+)+\\1b",
            "(a|aa)+$",
            "(A|aa)+$",
            "(a?)+$",
            "([a-z]+)*$",
        ];
        for pattern in blocked {
            assert!(
                has_regex_redos_risk(pattern),
                "expected pattern to be blocked: {pattern}"
            );
        }
    }
}
