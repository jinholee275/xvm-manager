//! XVM `.xc` 설정 파일을 무손실로 다루는 코어 라이브러리.

pub mod comments;
pub mod cst;
pub mod encode;
pub mod insert;
pub mod lexer;
mod remove;
pub mod semantic;
pub mod verify;

pub use comments::{Descriptions, extract};
pub use cst::{
    Document, Member, Node, NodePath, ParseError, ParseErrorKind, Scalar, Seg, Value, parse,
};
pub use encode::{EncodeError, NewValue, ValueType, classify, encode_value};
pub use insert::{
    InsertPoint, append_members, can_copy_value, insertion_text, line_indent, member_append,
    member_append_indent, ref_insert_point, reindent,
};
pub use remove::{element_duplicate, element_removal, member_removal};
pub use semantic::{Inherited, Location, RefEdge, ResolveError, Semantic, Workspace};
pub use verify::{
    Edit, VerifyAllow, VerifyError, apply_edits, verify, verify_with, verify_with_detached,
};

pub use lexer::{LexError, LexErrorKind, MacroRef, Token, TokenKind, lex, parse_macro, unescape};

/// 원본 텍스트의 바이트 오프셋 구간(반열린 구간 `start..end`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}
