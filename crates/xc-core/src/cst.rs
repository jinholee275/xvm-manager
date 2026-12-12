//! 무손실 CST와 노드 경로.
//!
//! 원문과 토큰을 `Document`에 그대로 보관하므로 직렬화는 `src` 자체이다.

use std::fmt;

use crate::lexer::{MacroRef, Token, TokenKind, lex, parse_macro, unescape};
use crate::{LexError, LexErrorKind, Span};

/// 경로의 한 구간.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Seg {
    Key(String),
    Index(usize),
}

/// 루트에서 노드까지의 경로.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NodePath(pub Vec<Seg>);

impl NodePath {
    /// XVM 경로(`"a.b"`)를 변환한다. `"."`과 `""`는 루트다.
    pub fn from_dotted(s: &str) -> NodePath {
        if s.is_empty() || s == "." {
            return NodePath(Vec::new());
        }
        NodePath(s.split('.').map(|k| Seg::Key(k.to_string())).collect())
    }

    pub fn is_prefix_of(&self, other: &NodePath) -> bool {
        other.0.starts_with(&self.0)
    }

    pub fn child(&self, seg: Seg) -> NodePath {
        let mut v = self.0.clone();
        v.push(seg);
        NodePath(v)
    }
}

impl fmt::Display for NodePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, seg) in self.0.iter().enumerate() {
            match seg {
                Seg::Key(k) => {
                    if i > 0 {
                        f.write_str(".")?;
                    }
                    f.write_str(k)?;
                }
                Seg::Index(n) => write!(f, "[{n}]")?,
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    /// unescape한 값.
    String(String),
    Number,
    Bool(bool),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Object(Vec<Member>),
    Array(Vec<Node>),
    Scalar(Scalar),
    Macro(MacroRef),
}

/// 스칼라와 매크로는 토큰 span, 컨테이너는 `{`부터 `}`까지(또는 `[`부터 `]`까지).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub value: Value,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub key: String,
    pub key_span: Span,
    pub value: Node,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub src: String,
    pub tokens: Vec<Token>,
    pub root: Node,
}

impl Document {
    /// 경로의 노드를 찾는다. 매크로는 따라가지 않는다.
    /// 객체에 같은 키가 여러 개면 첫 번째를 돌려준다.
    pub fn get(&self, path: &NodePath) -> Option<&Node> {
        let mut cur = &self.root;
        for seg in &path.0 {
            cur = match (&cur.value, seg) {
                (Value::Object(ms), Seg::Key(k)) => &ms.iter().find(|m| &m.key == k)?.value,
                (Value::Array(items), Seg::Index(i)) => items.get(*i)?,
                _ => return None,
            };
        }
        Some(cur)
    }

    /// 전위 순회(루트 포함).
    pub fn walk(&self) -> Vec<(NodePath, &Node)> {
        fn rec<'a>(path: NodePath, node: &'a Node, out: &mut Vec<(NodePath, &'a Node)>) {
            out.push((path.clone(), node));
            match &node.value {
                Value::Object(ms) => {
                    for m in ms {
                        rec(path.child(Seg::Key(m.key.clone())), &m.value, out);
                    }
                }
                Value::Array(items) => {
                    for (i, n) in items.iter().enumerate() {
                        rec(path.child(Seg::Index(i)), n, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        rec(NodePath::default(), &self.root, &mut out);
        out
    }

    pub fn text(&self, span: Span) -> &str {
        &self.src[span.start..span.end]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    UnclosedString,
    UnclosedComment,
    UnclosedMacro,
    BadEscape,
    UnexpectedChar(char),
    Syntax,
}

/// 파싱 오류. `line`과 `column`은 1부터 센다(column은 문자 단위).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{line}행 {column}열: {message}")]
pub struct ParseError {
    pub offset: usize,
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub kind: ParseErrorKind,
}

impl ParseError {
    /// 바이트 오프셋에서 줄/열을 계산해 오류를 만든다.
    pub fn at(src: &str, offset: usize, message: impl Into<String>) -> ParseError {
        let offset = offset.min(src.len());
        let mut end = offset;
        while !src.is_char_boundary(end) {
            end -= 1;
        }
        let before = &src[..end];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[line_start..].chars().count() + 1;
        ParseError {
            offset,
            line,
            column,
            message: message.into(),
            kind: ParseErrorKind::Syntax,
        }
    }

    /// 원문이 있어야 줄/열을 알 수 있으므로 `From` 대신 이 함수를 쓴다.
    pub fn from_lex(src: &str, e: &LexError) -> ParseError {
        let mut error = ParseError::at(src, e.offset, e.kind.to_string());
        error.kind = match e.kind {
            LexErrorKind::UnterminatedString => ParseErrorKind::UnclosedString,
            LexErrorKind::UnterminatedComment => ParseErrorKind::UnclosedComment,
            LexErrorKind::UnterminatedMacro => ParseErrorKind::UnclosedMacro,
            LexErrorKind::BadEscape => ParseErrorKind::BadEscape,
            LexErrorKind::UnexpectedChar(ch) => ParseErrorKind::UnexpectedChar(ch),
            LexErrorKind::BadMacro => ParseErrorKind::Syntax,
        };
        error
    }
}

/// 중첩 깊이 상한(스택 오버플로 방지).
const MAX_DEPTH: usize = 256;

struct Parser<'a> {
    src: &'a str,
    tokens: &'a [Token],
    pos: usize,
}

impl Parser<'_> {
    fn err<T>(&self, offset: usize, msg: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError::at(self.src, offset, msg))
    }

    fn skip_trivia(&mut self) {
        while let Some(t) = self.tokens.get(self.pos) {
            if matches!(
                t.kind,
                TokenKind::Bom
                    | TokenKind::Whitespace
                    | TokenKind::LineComment
                    | TokenKind::BlockComment
            ) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<Token> {
        self.skip_trivia();
        self.tokens.get(self.pos).copied()
    }

    fn text(&self, t: Token) -> &str {
        &self.src[t.span.start..t.span.end]
    }

    fn eof_offset(&self) -> usize {
        self.src.len()
    }

    fn parse_value(&mut self, depth: usize) -> Result<Node, ParseError> {
        let Some(t) = self.peek() else {
            return self.err(self.eof_offset(), "값이 필요하지만 입력이 끝났습니다");
        };
        let scalar = |s: Scalar| Node {
            value: Value::Scalar(s),
            span: t.span,
        };
        match t.kind {
            TokenKind::LBrace | TokenKind::LBracket if depth >= MAX_DEPTH => {
                self.err(t.span.start, "중첩이 너무 깊습니다")
            }
            TokenKind::LBrace => self.parse_object(depth),
            TokenKind::LBracket => self.parse_array(depth),
            TokenKind::String => {
                let v = unescape(self.text(t)).map_err(|e| ParseError::from_lex(self.src, &e))?;
                self.pos += 1;
                Ok(scalar(Scalar::String(v)))
            }
            TokenKind::Number => {
                self.pos += 1;
                Ok(scalar(Scalar::Number))
            }
            TokenKind::True => {
                self.pos += 1;
                Ok(scalar(Scalar::Bool(true)))
            }
            TokenKind::False => {
                self.pos += 1;
                Ok(scalar(Scalar::Bool(false)))
            }
            TokenKind::Null => {
                self.pos += 1;
                Ok(scalar(Scalar::Null))
            }
            TokenKind::Macro => {
                let m =
                    parse_macro(self.text(t)).map_err(|e| ParseError::from_lex(self.src, &e))?;
                self.pos += 1;
                Ok(Node {
                    value: Value::Macro(m),
                    span: t.span,
                })
            }
            _ => self.err(t.span.start, format!("값이 필요합니다: {:?}", t.kind)),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<Node, ParseError> {
        let open = self.tokens[self.pos];
        self.pos += 1;
        let mut members = Vec::new();
        loop {
            let Some(t) = self.peek() else {
                return self.err(self.eof_offset(), "`}`가 필요하지만 입력이 끝났습니다");
            };
            match t.kind {
                TokenKind::RBrace => {
                    self.pos += 1;
                    return Ok(Node {
                        value: Value::Object(members),
                        span: Span {
                            start: open.span.start,
                            end: t.span.end,
                        },
                    });
                }
                TokenKind::String => {
                    let key =
                        unescape(self.text(t)).map_err(|e| ParseError::from_lex(self.src, &e))?;
                    self.pos += 1;
                    match self.peek() {
                        Some(c) if c.kind == TokenKind::Colon => self.pos += 1,
                        other => {
                            let off = other.map_or(self.eof_offset(), |o| o.span.start);
                            return self.err(off, "`:`가 필요합니다");
                        }
                    }
                    let value = self.parse_value(depth + 1)?;
                    members.push(Member {
                        key,
                        key_span: t.span,
                        value,
                    });
                    self.after_item(TokenKind::RBrace, "`,` 또는 `}`")?;
                }
                _ => return self.err(t.span.start, "객체 키(문자열) 또는 `}`가 필요합니다"),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Node, ParseError> {
        let open = self.tokens[self.pos];
        self.pos += 1;
        let mut items = Vec::new();
        loop {
            let Some(t) = self.peek() else {
                return self.err(self.eof_offset(), "`]`가 필요하지만 입력이 끝났습니다");
            };
            if t.kind == TokenKind::RBracket {
                self.pos += 1;
                return Ok(Node {
                    value: Value::Array(items),
                    span: Span {
                        start: open.span.start,
                        end: t.span.end,
                    },
                });
            }
            items.push(self.parse_value(depth + 1)?);
            self.after_item(TokenKind::RBracket, "`,` 또는 `]`")?;
        }
    }

    /// 항목 뒤에는 `,`(소비) 또는 닫는 토큰(소비하지 않음)이 와야 한다.
    fn after_item(&mut self, close: TokenKind, expected: &str) -> Result<(), ParseError> {
        match self.peek() {
            Some(t) if t.kind == TokenKind::Comma => {
                self.pos += 1;
                Ok(())
            }
            Some(t) if t.kind == close => Ok(()),
            Some(t) => self.err(t.span.start, format!("{expected}가 필요합니다")),
            None => self.err(self.eof_offset(), format!("{expected}가 필요합니다")),
        }
    }
}

/// 원문을 파싱한다. 객체와 배열의 후행 쉼표는 허용한다.
pub fn parse(src: &str) -> Result<Document, ParseError> {
    let tokens = lex(src).map_err(|e| ParseError::from_lex(src, &e))?;
    let mut p = Parser {
        src,
        tokens: &tokens,
        pos: 0,
    };
    let root = p.parse_value(0)?;
    if let Some(t) = p.peek() {
        return p.err(t.span.start, "최상위 값 뒤에 불필요한 내용이 있습니다");
    }
    Ok(Document {
        src: src.to_string(),
        tokens,
        root,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    #[test]
    fn parse_error_kind_unclosed_string() {
        let error = super::parse("{\"a\": \"x}").unwrap_err();
        assert_eq!(error.kind, super::ParseErrorKind::UnclosedString);
    }

    #[test]
    fn parse_error_kind_syntax() {
        let error = super::parse("{\"a\" 1}").unwrap_err();
        assert_eq!(error.kind, super::ParseErrorKind::Syntax);
    }

    use super::*;

    /// Display 형식을 NodePath로 바꾸는 테스트 헬퍼.
    fn p(s: &str) -> NodePath {
        let mut segs = Vec::new();
        for part in s.split('.').filter(|x| !x.is_empty()) {
            let (name, mut rest) = match part.find('[') {
                Some(i) => (&part[..i], &part[i..]),
                None => (part, ""),
            };
            if !name.is_empty() {
                segs.push(Seg::Key(name.to_string()));
            }
            while let Some(r) = rest.strip_prefix('[') {
                let end = r.find(']').unwrap();
                segs.push(Seg::Index(r[..end].parse().unwrap()));
                rest = &r[end + 1..];
            }
        }
        NodePath(segs)
    }

    #[test]
    fn parses_object_array_scalars_and_paths() {
        let d = parse(r#"{ "a": { "b": [true, "x", ${"c.d"}] }, "n": 10.4 }"#).unwrap();
        assert!(matches!(
            d.get(&p("a.b[0]")).unwrap().value,
            Value::Scalar(Scalar::Bool(true))
        ));
        assert!(
            matches!(&d.get(&p("a.b[2]")).unwrap().value, Value::Macro(m) if m.path == "c.d" && m.file.is_none())
        );
        assert_eq!(d.text(d.get(&p("n")).unwrap().span), "10.4");
    }

    #[test]
    fn root_may_be_a_macro() {
        let d = parse("/** c */\n\n${\"default/@xvm.xc\":\".\"}\n").unwrap();
        assert!(matches!(d.root.value, Value::Macro(_)));
    }

    #[test]
    fn trailing_comma_is_accepted() {
        assert!(parse("{\"a\":1,}").is_ok());
        assert!(parse("[1,2,]").is_ok());
    }

    #[test]
    fn error_has_line_and_column() {
        let e = parse("{\n  \"a\": }").unwrap_err();
        assert_eq!(e.line, 2);
        assert_eq!(e.column, 8);
    }

    #[test]
    fn lex_error_converts_with_char_column() {
        let e = parse("{\"가\": \"x}").unwrap_err();
        assert_eq!(e.line, 1);
        assert_eq!(e.column, 7);
    }

    #[test]
    fn ref_object_is_plain_member() {
        let d = parse(r#"{ "x": { "$ref": { "path": "def.x" } } }"#).unwrap();
        let n = d.get(&p("x")).unwrap();
        let Value::Object(ms) = &n.value else {
            panic!("객체가 아님")
        };
        assert_eq!(ms[0].key, "$ref");
        assert!(d.get(&p("x.$ref.path")).is_some());
    }

    #[test]
    fn duplicate_keys_kept_and_get_returns_first() {
        let d = parse(r#"{"a":1,"a":2}"#).unwrap();
        let Value::Object(ms) = &d.root.value else {
            panic!()
        };
        assert_eq!(ms.len(), 2);
        assert_eq!(d.text(d.get(&p("a")).unwrap().span), "1");
    }

    #[test]
    fn rejects_trailing_garbage_and_missing_colon() {
        assert!(parse("{} 1").is_err());
        assert!(parse("{\"a\" 1}").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn path_display_and_helpers() {
        let path = p("hangar.combatIntelligence.showPopUpMessages");
        assert_eq!(
            path.to_string(),
            "hangar.combatIntelligence.showPopUpMessages"
        );
        assert_eq!(p("a.b[0]").to_string(), "a.b[0]");
        assert_eq!(NodePath::default().to_string(), "");
        assert_eq!(NodePath::from_dotted("."), NodePath::default());
        assert_eq!(NodePath::from_dotted(""), NodePath::default());
        assert_eq!(NodePath::from_dotted("a.b"), p("a.b"));
        assert!(p("a").is_prefix_of(&p("a.b")));
        assert!(!p("a.b").is_prefix_of(&p("a")));
        assert_eq!(p("a").child(Seg::Index(1)), p("a[1]"));
    }

    #[test]
    fn walk_is_preorder_with_root() {
        let d = parse(r#"{"a":[1],"b":2}"#).unwrap();
        let paths: Vec<String> = d.walk().iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(paths, ["", "a", "a[0]", "b"]);
    }
}
