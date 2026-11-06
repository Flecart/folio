//! Builder cases for the `listings` package (SPEC §5.8): `\lstset`, `\lstdefinestyle`,
//! `\lstdefinelanguage`, the `lstlisting` environment and `\lstinline`
//! (`\lstinputlisting` is spliced into an `lstlisting` by `inline_inputs`).
//!
//! The keys of a listing are resolved here, in document order: `\lstset` keys, then
//! the environment's own, with `style=` and `language=` expanded where they occur. The
//! language's keywords, comments and strings split each line into styled pieces, so
//! the typesetter only lays out lines (`typeset.rs`).

use crate::build::Builder;
use crate::keyval;
use crate::tree::{
    ColorDecl, Family, FontDecl, LengthExpr, Listing, LstContent, LstSeg, Node, Series, Shape, Size,
};
use folio_layout::Color;
use std::collections::{BTreeMap, BTreeSet};

/// Package state kept by the builder.
#[derive(Clone, Debug, Default)]
pub(crate) struct LstState {
    /// `\lstset` keys, in order.
    global: Vec<(String, String)>,
    /// `\lstdefinestyle` keys by name.
    styles: BTreeMap<String, Vec<(String, String)>>,
    /// `\lstdefinelanguage` keys by lower-case name.
    languages: BTreeMap<String, Vec<(String, String)>>,
}

/// A comment or string delimiter pair (`[l]` comments have no closing delimiter).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Delim {
    open: String,
    close: Option<String>,
    /// `[b]` strings: a backslash escapes the next character; `[d]`: a doubled
    /// delimiter stands for itself.
    escape: Option<char>,
}

/// The resolved keys of one listing.
#[derive(Clone, Debug)]
struct Keys {
    keywords: BTreeSet<String>,
    /// `directives` (C's `#include`, ...), set in `keywordstyle`.
    directives: BTreeSet<String>,
    sensitive: bool,
    comments: Vec<Delim>,
    strings: Vec<Delim>,
    basic: String,
    keyword_style: String,
    comment_style: String,
    string_style: String,
    identifier_style: String,
    number_style: String,
    numbers: char,
    number_sep: String,
    first_number: i64,
    step_number: i64,
    frame: [bool; 4],
    frame_rule: String,
    frame_sep: String,
    rule_color: String,
    background: String,
    margins: (String, String),
    frame_margins: [String; 4],
    skips: (String, String),
    columns: char,
    base_width: String,
    break_lines: bool,
    break_indent: String,
    show_string_spaces: bool,
    tab_size: usize,
    gobble: usize,
    first_line: usize,
    last_line: usize,
    escape: Option<(String, String)>,
    math_escape: bool,
    caption: Option<String>,
    label: Option<String>,
}

impl Default for Keys {
    fn default() -> Self {
        let z = || "0pt".to_string();
        Keys {
            keywords: BTreeSet::new(),
            directives: BTreeSet::new(),
            sensitive: true,
            comments: Vec::new(),
            strings: Vec::new(),
            basic: String::new(),
            keyword_style: "\\bfseries".into(),
            comment_style: String::new(),
            string_style: String::new(),
            identifier_style: String::new(),
            number_style: String::new(),
            numbers: 'n',
            number_sep: "10pt".into(),
            first_number: 1,
            step_number: 1,
            frame: [false; 4],
            frame_rule: "0.4pt".into(),
            frame_sep: "3pt".into(),
            rule_color: String::new(),
            background: String::new(),
            margins: (z(), z()),
            frame_margins: [z(), z(), z(), z()],
            // \medskipamount
            skips: (
                "6pt plus 2pt minus 2pt".into(),
                "6pt plus 2pt minus 2pt".into(),
            ),
            columns: 'c',
            base_width: "0.6em".into(),
            break_lines: false,
            break_indent: "20pt".into(),
            show_string_spaces: true,
            tab_size: 8,
            gobble: 0,
            first_line: 1,
            last_line: usize::MAX,
            escape: None,
            math_escape: false,
            caption: None,
            label: None,
        }
    }
}

/// `true`/`false` key values (a key given without a value is `true`).
fn truth(v: &str) -> bool {
    !matches!(v.trim(), "false" | "0" | "no")
}

/// Strips a leading `[..]` class or dialect option.
fn strip_opt(v: &str) -> (&str, &str) {
    let v = v.trim();
    if let Some(r) = v.strip_prefix('[') {
        if let Some(e) = r.find(']') {
            return (&r[..e], r[e + 1..].trim());
        }
    }
    ("", v)
}

/// The delimiter arguments of a `comment`/`string` value: `{a}{b}`, `{a}`, or bare
/// characters (`\#`, `"`, `--`).
fn delim_args(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('{') {
            let mut depth = 1;
            let mut end = r.len();
            for (i, ch) in r.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push(unescape(&r[..end]));
            rest = r.get(end + 1..).unwrap_or("").trim_start();
        } else {
            out.push(unescape(rest));
            break;
        }
    }
    out
}

/// `\#` → `#`, `\%` → `%`, `\{` → `{` (escaped characters in delimiters).
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(&n) = it.peek() {
                if !n.is_ascii_alphabetic() {
                    out.push(n);
                    it.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

/// Parses `morecomment=[l]{//}` (`[s]`/`[n]`: a start and end delimiter) or
/// `morestring=[b]"` (`[s]{a}{b}`, `[d]`, `[m]`, `[bd]`).
fn delims(v: &str, string: bool) -> Option<Delim> {
    let (kind, rest) = strip_opt(v);
    let args = delim_args(rest);
    let first = args.first()?.clone();
    if first.is_empty() {
        return None;
    }
    Some(match kind {
        "l" | "f" => Delim {
            open: first,
            close: None,
            escape: None,
        },
        "s" | "n" => Delim {
            open: first,
            close: Some(args.get(1).cloned().unwrap_or_default()),
            escape: if string { Some('\\') } else { None },
        },
        _ if string => Delim {
            close: Some(first.clone()),
            escape: Some(if kind.contains('b') { '\\' } else { '\u{0}' }),
            open: first,
        },
        // `[l]` is the default for comments
        _ => Delim {
            open: first,
            close: None,
            escape: None,
        },
    })
}

fn words(v: &str) -> impl Iterator<Item = String> + '_ {
    let (_, list) = strip_opt(v);
    list.split(',')
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
}

/// The built-in language definitions (`lstlang1.sty`'s keyword lists, comments and
/// strings) for the languages folio knows; others have no keywords.
fn builtin_language(name: &str) -> Vec<(String, String)> {
    let kv = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    };
    let c_kw = "auto,break,case,char,const,continue,default,do,double,else,enum,extern,float,\
                for,goto,if,int,long,register,return,short,signed,sizeof,static,struct,switch,\
                typedef,union,unsigned,void,volatile,while";
    match name {
        "python" => kv(&[
            (
                "morekeywords",
                "access,and,break,class,continue,def,del,elif,else,except,exec,finally,for,\
                 from,global,if,import,in,is,lambda,not,or,pass,print,raise,return,try,while",
            ),
            (
                "morekeywords",
                "[2]abs,all,any,basestring,bin,bool,bytearray,callable,chr,classmethod,cmp,\
                 compile,complex,delattr,dict,dir,divmod,enumerate,eval,execfile,file,filter,\
                 float,format,frozenset,getattr,globals,hasattr,hash,help,hex,id,input,int,\
                 isinstance,issubclass,iter,len,list,locals,long,map,max,memoryview,min,next,\
                 object,oct,open,ord,pow,property,range,raw_input,reduce,reload,repr,reversed,\
                 round,set,setattr,slice,sorted,staticmethod,str,sum,super,tuple,type,unichr,\
                 unicode,vars,xrange,zip,apply,buffer,coerce,intern",
            ),
            ("sensitive", "true"),
            ("morecomment", "[l]\\#"),
            ("morestring", "[b]'"),
            ("morestring", "[b]\""),
            ("morecomment", "[s]{'''}{'''}"),
            ("morecomment", "[s]{\"\"\"}{\"\"\"}"),
        ]),
        "c" | "ansi c" => kv(&[
            ("morekeywords", c_kw),
            ("moredirectives", C_DIRECTIVES),
            ("sensitive", "true"),
            ("morecomment", "[s]{/*}{*/}"),
            ("morecomment", "[l]//"),
            ("morestring", "[b]\""),
            ("morestring", "[b]'"),
        ]),
        "c++" | "iso c++" => kv(&[
            ("morekeywords", c_kw),
            ("moredirectives", C_DIRECTIVES),
            (
                "morekeywords",
                "and,and_eq,asm,bitand,bitor,bool,catch,class,compl,const_cast,delete,\
                 dynamic_cast,explicit,export,false,friend,inline,mutable,namespace,new,not,\
                 not_eq,operator,or,or_eq,private,protected,public,reinterpret_cast,\
                 static_cast,template,this,throw,true,try,typeid,typename,using,virtual,\
                 wchar_t,xor,xor_eq",
            ),
            ("sensitive", "true"),
            ("morecomment", "[s]{/*}{*/}"),
            ("morecomment", "[l]//"),
            ("morestring", "[b]\""),
        ]),
        "java" => kv(&[
            (
                "morekeywords",
                "abstract,boolean,break,byte,case,catch,char,class,const,continue,default,do,\
                 double,else,extends,false,final,finally,float,for,goto,if,implements,import,\
                 instanceof,int,interface,label,long,native,new,null,package,private,protected,\
                 public,return,short,static,super,switch,synchronized,this,throw,throws,\
                 transient,true,try,void,volatile,while",
            ),
            ("sensitive", "true"),
            ("morecomment", "[l]//"),
            ("morecomment", "[s]{/*}{*/}"),
            ("morestring", "[b]\""),
            ("morestring", "[b]'"),
        ]),
        "bash" | "sh" => kv(&[
            (
                "morekeywords",
                "alias,bg,bind,break,builtin,caller,case,cd,command,compgen,complete,continue,\
                 declare,dirs,disown,do,done,echo,elif,else,enable,esac,eval,exec,exit,export,\
                 false,fc,fg,fi,for,function,getopts,hash,help,history,if,in,jobs,kill,let,\
                 local,logout,popd,printf,pushd,pwd,read,readonly,return,select,set,shift,\
                 shopt,source,suspend,test,then,time,times,trap,true,type,typeset,ulimit,umask,\
                 unalias,unset,until,variables,wait,while",
            ),
            ("sensitive", "true"),
            ("morecomment", "[l]\\#"),
            ("morestring", "[d]\""),
        ]),
        "tex" | "latex" => kv(&[("sensitive", "true"), ("morecomment", "[l]\\%")]),
        "haskell" => kv(&[
            (
                "morekeywords",
                "case,class,data,default,deriving,do,else,if,import,in,infix,infixl,infixr,\
                 instance,let,module,newtype,of,then,type,where",
            ),
            ("sensitive", "true"),
            ("morecomment", "[l]--"),
            ("morecomment", "[n]{\\{-}{-\\}}"),
            ("morestring", "[b]\""),
        ]),
        "sql" => kv(&[
            (
                "morekeywords",
                "ALTER,AND,AS,ASC,BETWEEN,BY,CREATE,DELETE,DESC,DISTINCT,DROP,FROM,GROUP,\
                 HAVING,IN,INSERT,INTO,IS,JOIN,LIKE,NOT,NULL,ON,OR,ORDER,SELECT,SET,TABLE,\
                 UNION,UPDATE,VALUES,WHERE",
            ),
            ("sensitive", "false"),
            ("morecomment", "[l]--"),
            ("morestring", "[d]'"),
        ]),
        _ => Vec::new(),
    }
}

/// C's preprocessor directives.
const C_DIRECTIVES: &str =
    "define,elif,else,endif,error,if,ifdef,ifndef,include,line,pragma,undef,warning";

/// The frame sides of `frame=..`: top, right, bottom, left.
fn frame_sides(v: &str) -> [bool; 4] {
    match v.trim() {
        "single" | "shadowbox" | "trbl" | "TRBL" => [true; 4],
        "lines" | "tb" | "TB" => [true, false, true, false],
        "leftline" => [false, false, false, true],
        "topline" => [true, false, false, false],
        "bottomline" => [false, false, true, false],
        "none" | "" => [false; 4],
        letters => {
            let has = |c: char| letters.contains(c) || letters.contains(c.to_ascii_uppercase());
            [has('t'), has('r'), has('b'), has('l')]
        }
    }
}

impl Keys {
    fn reset_language(&mut self) {
        self.keywords.clear();
        self.directives.clear();
        self.comments.clear();
        self.strings.clear();
    }

    fn apply(&mut self, st: &LstState, k: &str, v: &str, depth: u32) {
        if depth > 8 {
            return;
        }
        let v = v.trim();
        match k.trim() {
            "style" => {
                if let Some(list) = st.styles.get(keyval::strip_braces(v)) {
                    for (k2, v2) in list.clone() {
                        self.apply(st, &k2, &v2, depth + 1);
                    }
                }
            }
            "language" => {
                // `language=[dialect]Name`
                let (_, name) = strip_opt(v);
                let name = keyval::strip_braces(name).trim().to_ascii_lowercase();
                self.reset_language();
                let list = st
                    .languages
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| builtin_language(&name));
                for (k2, v2) in list {
                    self.apply(st, &k2, &v2, depth + 1);
                }
            }
            "keywords" => {
                self.keywords = words(v).collect();
            }
            "morekeywords" | "ndkeywords" | "morendkeywords" | "emph" | "moreemph" => {
                self.keywords.extend(words(v));
            }
            "directives" | "moredirectives" => self.directives.extend(words(v)),
            "deletekeywords" => {
                for w in words(v) {
                    self.keywords.remove(&w);
                }
            }
            "sensitive" => self.sensitive = truth(v),
            "comment" => {
                self.comments.clear();
                self.comments.extend(delims(v, false));
            }
            "morecomment" => self.comments.extend(delims(v, false)),
            "string" => {
                self.strings.clear();
                self.strings.extend(delims(v, true));
            }
            "morestring" => self.strings.extend(delims(v, true)),
            "basicstyle" => self.basic = v.to_string(),
            "keywordstyle" => self.keyword_style = strip_opt(v).1.to_string(),
            "commentstyle" => self.comment_style = v.to_string(),
            "stringstyle" => self.string_style = v.to_string(),
            "identifierstyle" => self.identifier_style = v.to_string(),
            "numberstyle" => self.number_style = v.to_string(),
            "numbers" => {
                self.numbers = match v {
                    "left" => 'l',
                    "right" => 'r',
                    _ => 'n',
                };
            }
            "numbersep" => self.number_sep = v.to_string(),
            "firstnumber" => {
                if let Ok(n) = v.parse() {
                    self.first_number = n;
                }
            }
            "stepnumber" => {
                if let Ok(n) = v.parse() {
                    self.step_number = n;
                }
            }
            "frame" => self.frame = frame_sides(v),
            "framerule" => self.frame_rule = v.to_string(),
            "framesep" => self.frame_sep = v.to_string(),
            "rulecolor" => self.rule_color = v.to_string(),
            "backgroundcolor" => self.background = v.to_string(),
            "xleftmargin" => self.margins.0 = v.to_string(),
            "xrightmargin" => self.margins.1 = v.to_string(),
            "framexleftmargin" => self.frame_margins[0] = v.to_string(),
            "framexrightmargin" => self.frame_margins[1] = v.to_string(),
            "framextopmargin" => self.frame_margins[2] = v.to_string(),
            "framexbottommargin" => self.frame_margins[3] = v.to_string(),
            "aboveskip" => self.skips.0 = v.to_string(),
            "belowskip" => self.skips.1 = v.to_string(),
            "columns" => {
                self.columns = match strip_opt(v).1 {
                    "flexible" | "spaceflexible" => 'f',
                    "fullflexible" => 'u',
                    _ => 'c',
                };
            }
            "flexiblecolumns" => self.columns = if truth(v) { 'f' } else { 'c' },
            "basewidth" => {
                let first = keyval::strip_braces(v).split(',').next().unwrap_or("0.6em");
                self.base_width = first.trim().to_string();
            }
            "breaklines" => self.break_lines = truth(v),
            "breakindent" => self.break_indent = v.to_string(),
            "showstringspaces" => self.show_string_spaces = truth(v),
            "tabsize" => {
                if let Ok(n) = v.parse::<usize>() {
                    self.tab_size = n.clamp(1, 64);
                }
            }
            "gobble" => self.gobble = v.parse().unwrap_or(0),
            "firstline" => self.first_line = v.parse().unwrap_or(1),
            "lastline" => self.last_line = v.parse().unwrap_or(usize::MAX),
            "linerange" => {
                if let Some((a, b)) = v.split_once('-') {
                    self.first_line = a.trim().parse().unwrap_or(1);
                    self.last_line = b.trim().parse().unwrap_or(usize::MAX);
                }
            }
            "escapeinside" => {
                let a = delim_args(v);
                if a.len() == 2 && !a[0].is_empty() {
                    self.escape = Some((a[0].clone(), a[1].clone()));
                } else {
                    let a = delim_args(keyval::strip_braces(v));
                    if a.len() == 2 && !a[0].is_empty() {
                        self.escape = Some((a[0].clone(), a[1].clone()));
                    }
                }
            }
            "escapechar" => {
                let c = unescape(keyval::strip_braces(v));
                if !c.is_empty() {
                    self.escape = Some((c.clone(), c));
                }
            }
            "mathescape" => self.math_escape = truth(v),
            "caption" => self.caption = Some(v.to_string()),
            "label" => self.label = Some(v.to_string()),
            _ => {}
        }
    }

    fn is_keyword(&self, w: &str) -> bool {
        if self.sensitive {
            self.keywords.contains(w)
        } else {
            self.keywords.iter().any(|k| k.eq_ignore_ascii_case(w))
        }
    }
}

/// A piece of a line before styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    Ident,
    Keyword,
    Comment,
    Str,
    Escape,
    Math,
}

/// Splits the lines into pieces (`state`: the block comment or string open at the
/// start of the line).
fn lex(lines: &[String], keys: &Keys) -> Vec<Vec<(Kind, String)>> {
    let mut out = Vec::new();
    let mut open: Option<(Kind, Delim)> = None;
    for line in lines {
        let mut segs: Vec<(Kind, String)> = Vec::new();
        let push = |segs: &mut Vec<(Kind, String)>, k: Kind, s: &str| {
            if s.is_empty() {
                return;
            }
            match segs.last_mut() {
                Some((k0, t))
                    if *k0 == k && matches!(k, Kind::Plain | Kind::Comment | Kind::Str) =>
                {
                    t.push_str(s);
                }
                _ => segs.push((k, s.to_string())),
            }
        };
        let mut i = 0;
        let b = line.as_str();
        while i < b.len() {
            let rest = &b[i..];
            if let Some((kind, d)) = open.clone() {
                // inside a block comment or string: find its end
                let close = d.close.clone().unwrap_or_default();
                let mut j = 0;
                let mut found = None;
                while j < rest.len() {
                    let r = &rest[j..];
                    if let Some(e) = d.escape {
                        if e != '\u{0}' && r.starts_with(e) && r.len() > e.len_utf8() {
                            let n = r[e.len_utf8()..].chars().next().map_or(0, char::len_utf8);
                            j += e.len_utf8() + n;
                            continue;
                        }
                    }
                    if !close.is_empty() && r.starts_with(close.as_str()) {
                        if d.escape == Some('\u{0}') && r[close.len()..].starts_with(close.as_str())
                        {
                            j += 2 * close.len();
                            continue;
                        }
                        found = Some(j + close.len());
                        break;
                    }
                    j += r.chars().next().map_or(1, char::len_utf8);
                }
                if let Some(e) = found {
                    push(&mut segs, kind, &rest[..e]);
                    i += e;
                    open = None;
                } else {
                    push(&mut segs, kind, rest);
                    i = b.len();
                    if kind == Kind::Str {
                        // `[b]` strings end with the line
                        open = None;
                    }
                }
                continue;
            }
            if let Some((o, c)) = &keys.escape {
                if rest.starts_with(o.as_str()) {
                    let inner = &rest[o.len()..];
                    let e = inner.find(c.as_str()).unwrap_or(inner.len());
                    segs.push((Kind::Escape, inner[..e].to_string()));
                    i += o.len() + (e + c.len()).min(inner.len());
                    continue;
                }
            }
            if keys.math_escape && rest.starts_with('$') {
                if let Some(e) = rest[1..].find('$') {
                    segs.push((Kind::Math, rest[..e + 2].to_string()));
                    i += e + 2;
                    continue;
                }
            }
            // the longest comment or string delimiter starting here
            let mut best: Option<(Kind, &Delim)> = None;
            for d in &keys.comments {
                if rest.starts_with(d.open.as_str())
                    && best.is_none_or(|(_, b)| d.open.len() > b.open.len())
                {
                    best = Some((Kind::Comment, d));
                }
            }
            for d in &keys.strings {
                if rest.starts_with(d.open.as_str())
                    && best.is_none_or(|(_, b)| d.open.len() > b.open.len())
                {
                    best = Some((Kind::Str, d));
                }
            }
            if let Some((kind, d)) = best {
                if d.close.is_none() {
                    push(&mut segs, kind, rest);
                    break;
                }
                push(&mut segs, kind, &rest[..d.open.len()]);
                i += d.open.len();
                open = Some((kind, d.clone()));
                continue;
            }
            let ch = rest.chars().next().unwrap_or(' ');
            if ch == '#' && !keys.directives.is_empty() {
                let r = rest[1..].trim_start_matches(' ');
                let e = r
                    .find(|c: char| !c.is_ascii_alphabetic())
                    .unwrap_or(r.len());
                if e > 0 && keys.directives.contains(&r[..e]) {
                    let n = rest.len() - r.len() + e;
                    segs.push((Kind::Keyword, rest[..n].to_string()));
                    i += n;
                    continue;
                }
            }
            if ch.is_ascii_alphabetic()
                || ch == '_'
                || ch == '@'
                || (ch == '$' && !keys.math_escape)
            {
                let e = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '$')))
                    .unwrap_or(rest.len());
                let w = &rest[..e];
                let k = if keys.is_keyword(w) {
                    Kind::Keyword
                } else {
                    Kind::Ident
                };
                segs.push((k, w.to_string()));
                i += e;
                continue;
            }
            push(&mut segs, Kind::Plain, &rest[..ch.len_utf8()]);
            i += ch.len_utf8();
        }
        if matches!(open, Some((Kind::Str, _))) {
            open = None;
        }
        out.push(segs);
    }
    out
}

/// Expands tabs to `tab` columns.
fn detab(line: &str, tab: usize) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::new();
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let n = tab - col % tab;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

impl Builder<'_> {
    /// Handles the `listings` commands; returns `false` for other commands.
    pub(crate) fn listings_command(
        &mut self,
        name: &str,
        c: &folio_syntax::ast::Command,
        out: &mut Vec<Node>,
    ) -> bool {
        match name {
            "lstset" => {
                let src = self.arg_src(c.args.first()).unwrap_or_default();
                self.pkg.lst.global.extend(keyval::pairs(&src));
            }
            "lstdefinestyle" => {
                let n = self.arg_text(c.args.get(1)).unwrap_or_default();
                let src = self.arg_src(c.args.get(3)).unwrap_or_default();
                self.pkg
                    .lst
                    .styles
                    .insert(n.trim().to_string(), keyval::pairs(&src));
            }
            "lstdefinelanguage" => {
                let n = self.arg_text(c.args.get(1)).unwrap_or_default();
                let src = self.arg_src(c.args.get(3)).unwrap_or_default();
                self.pkg
                    .lst
                    .languages
                    .insert(n.trim().to_ascii_lowercase(), keyval::pairs(&src));
            }
            "lstinline" => {
                let opts = self.arg_src(c.args.first()).unwrap_or_default();
                let text = c
                    .args
                    .iter()
                    .rev()
                    .find_map(|x| match &x.value {
                        folio_syntax::ast::ArgValue::Verbatim(s) => Some(self.s(*s).to_string()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let l = self.listing(&opts, &text, true);
                out.push(Node::Listing(Box::new(l)));
            }
            _ => return false,
        }
        true
    }

    /// The `lstlisting` environment: its caption (above, `captionpos=t`) and the
    /// listing.
    pub(crate) fn lstlisting_env(&mut self, opts: &str, text: &str, out: &mut Vec<Node>) {
        let keys = self.lst_keys(opts);
        let mut caption = None;
        if let Some(cap) = keys.caption.clone() {
            let cap = keyval::strip_braces(&cap).to_string();
            let anchor = self.refstep("lstlisting", cap.clone());
            out.push(Node::Anchor(anchor));
            let label = format!(
                "{} {}",
                self.name("lstlistingname"),
                self.counters.the("lstlisting")
            );
            let text = self.label_nodes(&cap);
            caption = Some(crate::tree::Caption {
                label,
                text,
                sub: false,
                kind: crate::tree::FloatKind::Listing,
            });
            if let Some(l) = keys.label.clone() {
                self.bind_label(keyval::strip_braces(&l));
            }
        }
        let mut l = self.listing_with(&keys, text, false);
        l.caption = caption;
        out.push(Node::Listing(Box::new(l)));
    }

    fn lst_keys(&self, opts: &str) -> Keys {
        let mut keys = Keys::default();
        let st = self.pkg.lst.clone();
        for (k, v) in &st.global {
            keys.apply(&st, k, v, 0);
        }
        for (k, v) in keyval::pairs(opts) {
            keys.apply(&st, &k, &v, 0);
        }
        keys
    }

    fn listing(&mut self, opts: &str, text: &str, inline: bool) -> Listing {
        let keys = self.lst_keys(opts);
        self.listing_with(&keys, text, inline)
    }

    fn listing_with(&mut self, keys: &Keys, text: &str, inline: bool) -> Listing {
        let text = text.strip_prefix('\n').unwrap_or(text);
        // the rest of the `\begin{lstlisting}[..]` line is ignored
        let text = if inline {
            text
        } else {
            text.strip_suffix('\n').unwrap_or(text)
        };
        let mut lines: Vec<String> = text
            .split('\n')
            .map(|l| {
                let l = detab(l.strip_suffix('\r').unwrap_or(l), keys.tab_size);
                let skip = l
                    .char_indices()
                    .take(keys.gobble)
                    .last()
                    .map_or(0, |(i, ch)| i + ch.len_utf8());
                l[skip.min(l.len())..].to_string()
            })
            .collect();
        let first = keys.first_line.max(1) - 1;
        let last = keys.last_line.min(lines.len());
        if first > 0 || last < lines.len() {
            lines = lines.get(first..last.max(first)).unwrap_or(&[]).to_vec();
        }
        let style = |b: &mut Self, s: &str| b.lst_style(s);
        let kw = style(self, &keys.keyword_style);
        let cm = style(self, &keys.comment_style);
        let sg = style(self, &keys.string_style);
        let id = style(self, &keys.identifier_style);
        let mut out_lines = Vec::new();
        for segs in lex(&lines, keys) {
            let mut line = Vec::new();
            for (k, t) in segs {
                let (st, content) = match k {
                    Kind::Plain => (Vec::new(), LstContent::Code(t)),
                    Kind::Ident => (id.clone(), LstContent::Code(t)),
                    Kind::Keyword => (kw.clone(), LstContent::Code(t)),
                    Kind::Comment => (cm.clone(), LstContent::Code(t)),
                    Kind::Str => {
                        let t = if keys.show_string_spaces {
                            t.replace(' ', "\u{2423}")
                        } else {
                            t
                        };
                        (sg.clone(), LstContent::Code(t))
                    }
                    Kind::Escape | Kind::Math => {
                        (Vec::new(), LstContent::Tex(self.label_nodes(&t)))
                    }
                };
                line.push(LstSeg { style: st, content });
            }
            out_lines.push(line);
        }
        let len = |s: &str| LengthExpr(s.to_string());
        let basic = self.lst_style(&keys.basic);
        let number_style = self.lst_style(&keys.number_style);
        let rule_color = self.lst_color(&keys.rule_color);
        let background = self.lst_color(&keys.background);
        Listing {
            lines: out_lines,
            inline,
            basic,
            numbers: keys.numbers,
            number_style,
            number_sep: len(&keys.number_sep),
            first_number: keys.first_number,
            step_number: keys.step_number,
            frame: keys.frame,
            frame_rule: len(&keys.frame_rule),
            frame_sep: len(&keys.frame_sep),
            rule_color,
            background,
            margins: (len(&keys.margins.0), len(&keys.margins.1)),
            frame_margins: [
                len(&keys.frame_margins[0]),
                len(&keys.frame_margins[1]),
                len(&keys.frame_margins[2]),
                len(&keys.frame_margins[3]),
            ],
            skips: (len(&keys.skips.0), len(&keys.skips.1)),
            columns: keys.columns,
            base_width: len(&keys.base_width),
            break_lines: keys.break_lines,
            break_indent: len(&keys.break_indent),
            show_string_spaces: keys.show_string_spaces,
            caption: None,
        }
    }

    /// The colour of a `\color{..}` style value (`backgroundcolor`, `rulecolor`).
    fn lst_color(&mut self, s: &str) -> Option<Color> {
        self.lst_style(s).into_iter().rev().find_map(|n| match n {
            Node::Color(ColorDecl::Text(c)) => Some(c),
            _ => None,
        })
    }

    /// A style value (`\ttfamily\footnotesize`, `\color{blue!70!black}\bfseries`) as
    /// font and colour declarations; other commands are ignored.
    fn lst_style(&mut self, s: &str) -> Vec<Node> {
        let mut out = Vec::new();
        let b = s.trim();
        let mut i = 0;
        while i < b.len() {
            let rest = &b[i..];
            let Some(r) = rest.strip_prefix('\\') else {
                i += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            };
            let e = r
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(r.len());
            let name = &r[..e];
            i += 1 + e.max(1);
            let decl = match name {
                "ttfamily" | "tt" => Some(FontDecl::Family(Family::Mono)),
                "rmfamily" | "rm" => Some(FontDecl::Family(Family::Roman)),
                "sffamily" | "sf" => Some(FontDecl::Family(Family::Sans)),
                "bfseries" | "bf" => Some(FontDecl::Series(Series::Bold)),
                "mdseries" => Some(FontDecl::Series(Series::Medium)),
                "itshape" | "it" => Some(FontDecl::Shape(Shape::Italic)),
                "slshape" | "sl" => Some(FontDecl::Shape(Shape::Slanted)),
                "scshape" | "sc" => Some(FontDecl::Shape(Shape::SmallCaps)),
                "upshape" => Some(FontDecl::Shape(Shape::Upright)),
                "normalfont" => Some(FontDecl::Normal),
                "em" => Some(FontDecl::Emph),
                other => Size::from_command(other).map(FontDecl::Size),
            };
            if let Some(d) = decl {
                out.push(Node::Font(d));
                continue;
            }
            if name == "color" {
                // \color[model]{spec}
                let mut rest = b[i..].trim_start();
                let mut model = None;
                if let Some(r) = rest.strip_prefix('[') {
                    if let Some(e) = r.find(']') {
                        model = Some(r[..e].to_string());
                        rest = r[e + 1..].trim_start();
                    }
                }
                if let Some(r) = rest.strip_prefix('{') {
                    if let Some(e) = r.find('}') {
                        let spec = r[..e].trim().to_string();
                        let used = b.len() - r[e + 1..].len();
                        i = used;
                        if !self.settings.colors.loaded {
                            self.settings.colors.load_options(&[]);
                        }
                        if let Ok(c) = self.settings.colors.eval_with(model.as_deref(), &spec) {
                            out.push(Node::Color(ColorDecl::Text(c)));
                        }
                    }
                }
            }
        }
        out
    }
}
