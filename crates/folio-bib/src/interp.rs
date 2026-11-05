//! The `.bst` interpreter: style-file reading (bibtex.web §147–§222), database
//! processing (§223–§300) and function execution (§301–§342).
//!
//! As in BibTeX, the style file is read and executed command by command: `ENTRY`,
//! `FUNCTION`, `INTEGERS`, `STRINGS` and `MACRO` define things, `READ` processes the
//! databases, and `EXECUTE`, `ITERATE`, `REVERSE` and `SORT` run functions and produce
//! the output. The built-in functions are in `builtins.rs` and the name functions in
//! `names.rs`.

use crate::bib::{concat_value, BibFile, Item, Part, Resume};
use crate::chars::{is_white, lowered};
use crate::message::{codes, Message, Severity};
use crate::output::Output;
use crate::scan::{IdResult, Scanner};
use crate::{Citations, Options};
use std::collections::HashMap as StdHashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A small non-cryptographic hasher (`FxHash`) for the name tables.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FxHasher(u64);

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

type HashMap<K, V> = StdHashMap<K, V, BuildHasherDefault<FxHasher>>;
use std::rc::Rc;

/// A string value. Strings are bytes: BibTeX works on bytes, and a `substring$` may
/// cut a UTF-8 sequence.
pub(crate) type BStr = Rc<[u8]>;

/// Index into the function table.
pub(crate) type FnId = usize;

/// `(start, end)` of each name of a name list.
pub(crate) type NameBounds = Rc<[(usize, usize)]>;

/// A literal on the stack (`stk_int`, `stk_str`, `stk_fn`, `stk_field_missing`,
/// `stk_empty`).
#[derive(Clone, Debug)]
pub(crate) enum Lit {
    Int(i32),
    Str(BStr),
    Fn(FnId),
    /// A missing field; holds the field's function id (for its name).
    Missing(FnId),
    /// What popping an empty stack yields.
    Empty,
}

/// The built-in functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Builtin {
    Equals,
    Greater,
    Less,
    Plus,
    Minus,
    Concat,
    Gets,
    AddPeriod,
    CallType,
    ChangeCase,
    ChrToInt,
    Cite,
    Duplicate,
    Empty,
    FormatName,
    If,
    IntToChr,
    IntToStr,
    Missing,
    Newline,
    NumNames,
    Pop,
    Preamble,
    Purify,
    Quote,
    Skip,
    Stack,
    Substring,
    Swap,
    TextLength,
    TextPrefix,
    Top,
    Type,
    Warning,
    While,
    Width,
    Write,
}

const BUILTINS: &[(&str, Builtin)] = &[
    ("=", Builtin::Equals),
    (">", Builtin::Greater),
    ("<", Builtin::Less),
    ("+", Builtin::Plus),
    ("-", Builtin::Minus),
    ("*", Builtin::Concat),
    (":=", Builtin::Gets),
    ("add.period$", Builtin::AddPeriod),
    ("call.type$", Builtin::CallType),
    ("change.case$", Builtin::ChangeCase),
    ("chr.to.int$", Builtin::ChrToInt),
    ("cite$", Builtin::Cite),
    ("duplicate$", Builtin::Duplicate),
    ("empty$", Builtin::Empty),
    ("format.name$", Builtin::FormatName),
    ("if$", Builtin::If),
    ("int.to.chr$", Builtin::IntToChr),
    ("int.to.str$", Builtin::IntToStr),
    ("missing$", Builtin::Missing),
    ("newline$", Builtin::Newline),
    ("num.names$", Builtin::NumNames),
    ("pop$", Builtin::Pop),
    ("preamble$", Builtin::Preamble),
    ("purify$", Builtin::Purify),
    ("quote$", Builtin::Quote),
    ("skip$", Builtin::Skip),
    ("stack$", Builtin::Stack),
    ("substring$", Builtin::Substring),
    ("swap$", Builtin::Swap),
    ("text.length$", Builtin::TextLength),
    ("text.prefix$", Builtin::TextPrefix),
    ("top$", Builtin::Top),
    ("type$", Builtin::Type),
    ("warning$", Builtin::Warning),
    ("while$", Builtin::While),
    ("width$", Builtin::Width),
    ("write$", Builtin::Write),
];

/// One step of a wizard-defined function.
#[derive(Clone, Debug)]
pub(crate) enum Step {
    Int(i32),
    Str(BStr),
    Call(FnId),
    /// `'f` (and implicit `{..}` functions): push the function itself.
    Quote(FnId),
}

/// A function class (`fn_type`) with its data (`fn_info`).
#[derive(Clone, Debug)]
pub(crate) enum Class {
    Builtin(Builtin),
    Wiz(Rc<[Step]>),
    Field(usize),
    IntEntry(usize),
    StrEntry(usize),
    IntGlobal(i32),
    StrGlobal(usize),
}

impl Class {
    fn describe(&self) -> &'static str {
        match self {
            Class::Builtin(_) => "built-in",
            Class::Wiz(_) => "wizard-defined",
            Class::Field(_) => "field",
            Class::IntEntry(_) => "integer-entry-variable",
            Class::StrEntry(_) => "string-entry-variable",
            Class::IntGlobal(_) => "integer-global-variable",
            Class::StrGlobal(_) => "string-global-variable",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Func {
    pub name: BStr,
    pub class: Class,
}

/// `type_list` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryType {
    /// No database entry seen for this cite key.
    Empty,
    /// The entry type is not defined by the style.
    Undefined,
    /// The style function for the entry type.
    Fn(FnId),
}

/// Why execution or style reading stopped early.
#[derive(Debug)]
pub(crate) enum Stop {
    /// The style file ended (`bst_done`).
    Done,
    /// A step or depth limit was hit (fatal).
    Halt,
}

/// Database-reading state shared by the replays of one `read` (bibtex.web's
/// `old_num_cites`, `cite_info`, `entry_exists`, `cite_ptr`, `all_marker`).
struct ReadState {
    old_num_cites: usize,
    /// The cite keys saved before `\nocite{*}` may overwrite them.
    saved: Vec<BStr>,
    entry_exists: Vec<bool>,
    /// Cross-reference counts.
    xref: Vec<i32>,
    cite_ptr: usize,
    all_marker: usize,
}

const CROSSREF_NUM: usize = 0;
const NUM_PREDEFINED_FIELDS: usize = 1;
const SORT_KEY_NUM: usize = 0;

/// The interpreter state.
pub(crate) struct Interp<'a> {
    pub opts: &'a Options,
    bibs: &'a [BibFile],
    bst_name: String,
    // ---- functions and macros
    pub funcs: Vec<Func>,
    names: HashMap<Vec<u8>, FnId>,
    macros: HashMap<Vec<u8>, BStr>,
    num_fields: usize,
    num_ent_ints: usize,
    num_ent_strs: usize,
    pub glb_strs: Vec<BStr>,
    impl_fn_num: usize,
    /// The body of the first completed function definition (`wiz_functions[0..]`),
    /// which BibTeX runs for a function whose definition never completed.
    first_body: Option<Rc<[Step]>>,
    /// Functions defined before any definition completed.
    unfinished: Vec<FnId>,
    b_default: FnId,
    entry_seen: bool,
    read_seen: bool,
    // ---- citations and entries
    pub cite_list: Vec<BStr>,
    cite_map: HashMap<Vec<u8>, usize>,
    lc_map: HashMap<Vec<u8>, BStr>,
    all_entries: bool,
    all_marker: usize,
    pub types: Vec<EntryType>,
    pub fields: Vec<Option<BStr>>,
    pub ent_ints: Vec<i32>,
    pub ent_strs: Vec<BStr>,
    sorted: Vec<usize>,
    pub num_cites: usize,
    pub preambles: Vec<BStr>,
    // ---- execution
    pub stack: Vec<Lit>,
    pub mess_with_entries: bool,
    pub cite_ptr: usize,
    pub out: Output,
    pub messages: Vec<Message>,
    steps: u64,
    overflow: bool,
    depth: usize,
    pub prev_colon: bool,
    pub brace_level: i32,
    pub ex_buf_xptr: usize,
    pub name_sep_char: Vec<u8>,
    /// Name bounds of the last name list (see `names.rs`).
    pub name_cache: Option<(BStr, Option<NameBounds>)>,
    pub null: BStr,
    /// The `.bst` line of the command being executed (for messages).
    bst_line: usize,
}

impl<'a> Interp<'a> {
    pub fn new(opts: &'a Options, bibs: &'a [BibFile]) -> Interp<'a> {
        let mut it = Interp {
            opts,
            bibs,
            bst_name: opts.style_name.clone(),
            funcs: Vec::new(),
            names: HashMap::default(),
            macros: HashMap::default(),
            num_fields: 0,
            num_ent_ints: 0,
            num_ent_strs: 0,
            glb_strs: Vec::new(),
            impl_fn_num: 0,
            first_body: None,
            unfinished: Vec::new(),
            b_default: 0,
            entry_seen: false,
            read_seen: false,
            cite_list: Vec::new(),
            cite_map: HashMap::default(),
            lc_map: HashMap::default(),
            all_entries: false,
            all_marker: 0,
            types: Vec::new(),
            fields: Vec::new(),
            ent_ints: Vec::new(),
            ent_strs: Vec::new(),
            sorted: Vec::new(),
            num_cites: 0,
            preambles: Vec::new(),
            stack: Vec::new(),
            mess_with_entries: false,
            cite_ptr: 0,
            out: Output::new(opts.max_print_line),
            messages: Vec::new(),
            steps: 0,
            overflow: false,
            depth: 0,
            prev_colon: false,
            brace_level: 0,
            ex_buf_xptr: 0,
            name_sep_char: Vec::new(),
            name_cache: None,
            null: Rc::from(&b""[..]),
            bst_line: 0,
        };
        for &(name, b) in BUILTINS {
            it.define(name.as_bytes().to_vec(), Class::Builtin(b));
        }
        it.b_default = it.names[&b"skip$"[..]];
        it.define(b"crossref".to_vec(), Class::Field(CROSSREF_NUM));
        it.num_fields = NUM_PREDEFINED_FIELDS;
        it.define(b"sort.key$".to_vec(), Class::StrEntry(SORT_KEY_NUM));
        it.num_ent_strs = 1;
        let ent = i32::try_from(opts.ent_str_size).unwrap_or(i32::MAX);
        let glob = i32::try_from(opts.glob_str_size).unwrap_or(i32::MAX);
        it.define(b"entry.max$".to_vec(), Class::IntGlobal(ent));
        it.define(b"global.max$".to_vec(), Class::IntGlobal(glob));
        it
    }

    fn define(&mut self, name: Vec<u8>, class: Class) -> FnId {
        let id = self.funcs.len();
        self.funcs.push(Func {
            name: Rc::from(name.as_slice()),
            class,
        });
        self.names.insert(name, id);
        id
    }

    pub fn lookup(&self, name: &[u8]) -> Option<FnId> {
        self.names.get(name).copied()
    }

    // ---- messages ---------------------------------------------------------------------

    pub fn msg(&mut self, severity: Severity, code: &'static str, text: String) {
        self.messages.push(Message::new(severity, code, text));
    }

    fn bst_msg(&mut self, severity: Severity, code: &'static str, text: String, line: usize) {
        let m = Message::new(severity, code, text).at(&self.bst_name, line, None);
        self.messages.push(m);
    }

    /// `bst_ex_warn`: an error while executing a function.
    pub fn ex_err(&mut self, text: impl Into<String>) {
        let mut t = text.into();
        if self.mess_with_entries {
            t.push_str(" for entry ");
            t.push_str(&String::from_utf8_lossy(&self.cur_cite()));
        }
        let line = self.bst_line;
        self.bst_msg(Severity::Error, codes::BST_EXEC, t, line);
    }

    /// `bst_mild_ex_warn`: a warning while executing a function.
    pub fn ex_warn(&mut self, code: &'static str, text: impl Into<String>) {
        let mut t = text.into();
        if self.mess_with_entries {
            t.push_str(" for entry ");
            t.push_str(&String::from_utf8_lossy(&self.cur_cite()));
        }
        let line = self.bst_line;
        self.bst_msg(Severity::Warning, code, t, line);
    }

    pub fn cur_cite(&self) -> BStr {
        self.cite_list
            .get(self.cite_ptr)
            .cloned()
            .unwrap_or_else(|| self.null.clone())
    }

    /// `print_stk_lit`.
    pub fn describe(&self, l: &Lit) -> String {
        match l {
            Lit::Int(i) => format!("{i} is an integer literal"),
            Lit::Str(s) => format!("\"{}\" is a string literal", String::from_utf8_lossy(s)),
            Lit::Fn(f) => format!(
                "`{}' is a function literal",
                String::from_utf8_lossy(&self.funcs[*f].name)
            ),
            Lit::Missing(f) => format!(
                "`{}' is a missing field",
                String::from_utf8_lossy(&self.funcs[*f].name)
            ),
            Lit::Empty => String::new(),
        }
    }

    /// `print_wrong_stk_lit`.
    pub fn wrong(&mut self, l: &Lit, expected: &str) {
        if !matches!(l, Lit::Empty) {
            let d = self.describe(l);
            self.ex_err(format!("{d}, not {expected},"));
        }
    }

    // ---- stack ------------------------------------------------------------------------

    pub fn push(&mut self, l: Lit) {
        self.stack.push(l);
        self.check_stack();
    }

    /// BibTeX stops with "you've exceeded BibTeX's number of strings" when a style
    /// piles up strings; the literal stack size stands in for its string count.
    #[inline]
    fn check_stack(&mut self) {
        if self.stack.len() >= self.opts.max_strings {
            self.overflow = true;
        }
    }

    pub fn push_int(&mut self, i: i32) {
        self.stack.push(Lit::Int(i));
        self.check_stack();
    }

    pub fn push_str(&mut self, s: BStr) {
        self.stack.push(Lit::Str(s));
        self.check_stack();
    }

    pub fn push_bytes(&mut self, s: &[u8]) {
        self.stack.push(Lit::Str(Rc::from(s)));
        self.check_stack();
    }

    pub fn push_null(&mut self) {
        let n = self.null.clone();
        self.stack.push(Lit::Str(n));
        self.check_stack();
    }

    /// `pop_lit_stk`.
    pub fn pop(&mut self) -> Lit {
        if let Some(l) = self.stack.pop() {
            l
        } else {
            self.ex_err("You can't pop an empty literal stack");
            Lit::Empty
        }
    }

    pub fn print_lit(&self, l: &Lit) -> String {
        match l {
            Lit::Int(i) => i.to_string(),
            Lit::Str(s) => String::from_utf8_lossy(s).into_owned(),
            Lit::Fn(f) | Lit::Missing(f) => {
                String::from_utf8_lossy(&self.funcs[*f].name).into_owned()
            }
            Lit::Empty => "Empty literal".to_owned(),
        }
    }

    /// `pop_whole_stack` (to the log).
    pub fn pop_whole_stack(&mut self) {
        while let Some(l) = self.stack.pop() {
            let t = self.print_lit(&l);
            self.msg(Severity::Info, codes::BST_WARNING, t);
        }
    }

    // ---- citations (the `\citation` part of the .aux) ---------------------------------

    /// `aux_citation_command` for every key, in order.
    pub fn citations(&mut self, c: &Citations) {
        for key in c.keys() {
            let key = key.as_bytes();
            if key == b"*" {
                if self.all_entries {
                    self.msg(
                        Severity::Error,
                        codes::CITATION,
                        "Multiple inclusions of entire database".to_owned(),
                    );
                } else {
                    self.all_entries = true;
                    self.all_marker = self.cite_list.len();
                }
                continue;
            }
            let lc = lowered(key);
            if let Some(prev) = self.lc_map.get(&lc).cloned() {
                if !self.cite_map.contains_key(key) {
                    self.msg(
                        Severity::Error,
                        codes::CITATION,
                        format!(
                            "Case mismatch error between cite keys {} and {}",
                            String::from_utf8_lossy(key),
                            String::from_utf8_lossy(&prev)
                        ),
                    );
                }
                continue;
            }
            let s: BStr = Rc::from(key);
            self.cite_map.insert(key.to_vec(), self.cite_list.len());
            self.lc_map.insert(lc, s.clone());
            self.cite_list.push(s);
        }
        self.num_cites = self.cite_list.len();
    }

    // ---- the style file ---------------------------------------------------------------

    /// Reads and executes the whole style file.
    pub fn run_bst(&mut self, src: &[u8]) {
        let mut s = Scanner::new(src);
        loop {
            if !eat_bst_white(&mut s) {
                break;
            }
            match self.command(&mut s) {
                Ok(()) => {}
                Err(Stop::Done | Stop::Halt) => break,
            }
        }
        if !self.read_seen {
            self.msg(
                Severity::Error,
                codes::BST_STRUCTURE,
                format!("Illegal, no read command in style file {}", self.bst_name),
            );
        }
    }

    /// `bst_err`: reports a style-file syntax error and skips to the next blank line.
    #[allow(clippy::needless_pass_by_value)] // callers build the message with format!
    fn bst_err(&mut self, s: &mut Scanner<'_>, text: String) -> Result<(), Stop> {
        let (before, after) = s.bad_line();
        let line = s.line;
        self.bst_msg(
            Severity::Error,
            codes::BST_SYNTAX,
            format!("{text} : {before} : {after}"),
            line,
        );
        while s.last() != 0 {
            if !s.input_ln() {
                return Err(Stop::Done);
            }
        }
        s.p2 = s.last();
        Ok(())
    }

    fn bst_warn(&mut self, s: &Scanner<'_>, text: String) {
        let line = s.line;
        self.bst_msg(Severity::Warning, codes::BST_WARNING, text, line);
    }

    /// `eat_bst_white_and_eof_check`.
    fn eat_or_err(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<bool, Stop> {
        if eat_bst_white(s) {
            return Ok(true);
        }
        self.bst_err(s, format!("Illegal end of style file in command: {cmd}"))?;
        Ok(false)
    }

    /// `bst_identifier_scan`.
    fn ident(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<Option<Vec<u8>>, Stop> {
        let r = s.scan_identifier(b'}', b'%', b'%');
        match r {
            IdResult::WhiteAdjacent | IdResult::SpecifiedCharAdjacent => {
                Ok(Some(lowered(s.token())))
            }
            IdResult::Null => {
                let c = char::from(s.ch());
                self.bst_err(s, format!("\"{c}\" begins identifier, command: {cmd}"))?;
                Ok(None)
            }
            IdResult::OtherCharAdjacent => {
                let c = char::from(s.ch());
                self.bst_err(
                    s,
                    format!("\"{c}\" immediately follows identifier, command: {cmd}"),
                )?;
                Ok(None)
            }
        }
    }

    fn left_brace(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<bool, Stop> {
        if s.ch() != b'{' {
            self.bst_err(s, format!("\"{{\" is missing in command: {cmd}"))?;
            return Ok(false);
        }
        s.p2 += 1;
        Ok(true)
    }

    fn right_brace(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<bool, Stop> {
        if s.ch() != b'}' {
            self.bst_err(s, format!("\"}}\" is missing in command: {cmd}"))?;
            return Ok(false);
        }
        s.p2 += 1;
        Ok(true)
    }

    /// Inserts a new function name, complaining if it exists (`check_for_already_seen_function`).
    fn new_fn(
        &mut self,
        s: &mut Scanner<'_>,
        name: Vec<u8>,
        class: Class,
    ) -> Result<Option<FnId>, Stop> {
        if let Some(f) = self.lookup(&name) {
            let d = self.funcs[f].class.describe();
            self.bst_err(
                s,
                format!(
                    "{} is already a type \"{d}\" function name",
                    String::from_utf8_lossy(&name)
                ),
            )?;
            return Ok(None);
        }
        Ok(Some(self.define(name, class)))
    }

    /// `get_bst_command_and_process`.
    fn command(&mut self, s: &mut Scanner<'_>) -> Result<(), Stop> {
        if !s.scan_alpha() {
            let c = char::from(s.ch());
            return self.bst_err(s, format!("\"{c}\" can't start a style-file command"));
        }
        let name = lowered(s.token());
        self.bst_line = s.line;
        match name.as_slice() {
            b"entry" => self.cmd_entry(s),
            b"execute" => self.cmd_run(s, "execute"),
            b"function" => self.cmd_function(s),
            b"integers" => self.cmd_list(s, "integers"),
            b"iterate" => self.cmd_run(s, "iterate"),
            b"macro" => self.cmd_macro(s),
            b"read" => self.cmd_read(s),
            b"reverse" => self.cmd_run(s, "reverse"),
            b"sort" => {
                if !self.read_seen {
                    return self.bst_err(s, "Illegal, sort command before read command".to_owned());
                }
                self.sort();
                Ok(())
            }
            b"strings" => self.cmd_list(s, "strings"),
            _ => {
                let t = String::from_utf8_lossy(s.token()).into_owned();
                self.bst_err(s, format!("{t} is an illegal style-file command"))
            }
        }
    }

    fn cmd_entry(&mut self, s: &mut Scanner<'_>) -> Result<(), Stop> {
        if self.entry_seen {
            return self.bst_err(s, "Illegal, another entry command".to_owned());
        }
        self.entry_seen = true;
        for part in 0..3 {
            if !self.eat_or_err(s, "entry")? || !self.left_brace(s, "entry")? {
                return Ok(());
            }
            if !self.eat_or_err(s, "entry")? {
                return Ok(());
            }
            while s.ch() != b'}' {
                let Some(name) = self.ident(s, "entry")? else {
                    return Ok(());
                };
                let class = match part {
                    0 => Class::Field(self.num_fields),
                    1 => Class::IntEntry(self.num_ent_ints),
                    _ => Class::StrEntry(self.num_ent_strs),
                };
                if self.new_fn(s, name, class)?.is_none() {
                    return Ok(());
                }
                match part {
                    0 => self.num_fields += 1,
                    1 => self.num_ent_ints += 1,
                    _ => self.num_ent_strs += 1,
                }
                if !self.eat_or_err(s, "entry")? {
                    return Ok(());
                }
            }
            s.p2 += 1;
            if part == 0 && self.num_fields == NUM_PREDEFINED_FIELDS {
                self.bst_warn(s, "Warning--I didn't find any fields".to_owned());
            }
        }
        Ok(())
    }

    /// `integers` and `strings`.
    fn cmd_list(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<(), Stop> {
        if !self.eat_or_err(s, cmd)? || !self.left_brace(s, cmd)? || !self.eat_or_err(s, cmd)? {
            return Ok(());
        }
        while s.ch() != b'}' {
            let Some(name) = self.ident(s, cmd)? else {
                return Ok(());
            };
            let class = if cmd == "integers" {
                Class::IntGlobal(0)
            } else {
                Class::StrGlobal(self.glb_strs.len())
            };
            if self.new_fn(s, name, class)?.is_none() {
                return Ok(());
            }
            if cmd == "strings" {
                let n = self.null.clone();
                self.glb_strs.push(n);
            }
            if !self.eat_or_err(s, cmd)? {
                return Ok(());
            }
        }
        s.p2 += 1;
        Ok(())
    }

    fn cmd_macro(&mut self, s: &mut Scanner<'_>) -> Result<(), Stop> {
        if self.read_seen {
            return self.bst_err(s, "Illegal, macro command after read command".to_owned());
        }
        if !self.eat_or_err(s, "macro")?
            || !self.left_brace(s, "macro")?
            || !self.eat_or_err(s, "macro")?
        {
            return Ok(());
        }
        let Some(name) = self.ident(s, "macro")? else {
            return Ok(());
        };
        if self.macros.contains_key(&name) {
            let t = String::from_utf8_lossy(s.token()).into_owned();
            return self.bst_err(s, format!("{t} is already defined as a macro"));
        }
        let own: BStr = Rc::from(name.as_slice());
        self.macros.insert(name.clone(), own);
        if !self.eat_or_err(s, "macro")? || !self.right_brace(s, "macro")? {
            return Ok(());
        }
        if !self.eat_or_err(s, "macro")?
            || !self.left_brace(s, "macro")?
            || !self.eat_or_err(s, "macro")?
        {
            return Ok(());
        }
        if s.ch() != b'"' {
            return self.bst_err(s, "A macro definition must be \"-delimited".to_owned());
        }
        s.p2 += 1;
        if !s.scan1(b'"') {
            return self.bst_err(s, "There's no `\"' to end macro definition".to_owned());
        }
        let def: BStr = Rc::from(s.token());
        self.macros.insert(name, def);
        s.p2 += 1;
        if !self.eat_or_err(s, "macro")? || !self.right_brace(s, "macro")? {
            return Ok(());
        }
        Ok(())
    }

    fn cmd_function(&mut self, s: &mut Scanner<'_>) -> Result<(), Stop> {
        if !self.eat_or_err(s, "function")?
            || !self.left_brace(s, "function")?
            || !self.eat_or_err(s, "function")?
        {
            return Ok(());
        }
        let Some(name) = self.ident(s, "function")? else {
            return Ok(());
        };
        let is_default = name == b"default.type";
        let Some(wiz) = self.new_fn(s, name, self.unfinished_class())? else {
            return Ok(());
        };
        if self.first_body.is_none() {
            self.unfinished.push(wiz);
        }
        if is_default {
            self.b_default = wiz;
        }
        if !self.eat_or_err(s, "function")? || !self.right_brace(s, "function")? {
            return Ok(());
        }
        if !self.eat_or_err(s, "function")? || !self.left_brace(s, "function")? {
            return Ok(());
        }
        self.fn_def(s, wiz, wiz)
    }

    /// `skip_token_print`: reports a bad token and skips to its end.
    fn skip_token(&mut self, s: &mut Scanner<'_>, text: String) {
        let line = s.line;
        self.bst_msg(Severity::Error, codes::BST_SYNTAX, text, line);
        s.scan2_white(b'}', b'%');
    }

    /// `scan_fn_def`: the body of `target` up to its `}`; `wiz` is the function being
    /// defined by the enclosing `FUNCTION` command (it may not refer to itself).
    fn fn_def(&mut self, s: &mut Scanner<'_>, target: FnId, wiz: FnId) -> Result<(), Stop> {
        if !self.eat_or_err(s, "function")? {
            return Ok(());
        }
        let mut body: Vec<Step> = Vec::new();
        while s.ch() != b'}' {
            match s.ch() {
                b'#' => {
                    s.p2 += 1;
                    match s.scan_integer() {
                        None => self.skip_token(s, "Illegal integer in integer literal".to_owned()),
                        Some(v) => {
                            if after_literal_ok(s) {
                                body.push(Step::Int(v));
                            } else {
                                let c = char::from(s.ch());
                                self.skip_token(s, format!("\"{c}\" can't follow a literal"));
                            }
                        }
                    }
                }
                b'"' => {
                    s.p2 += 1;
                    if s.scan1(b'"') {
                        let lit: BStr = Rc::from(s.token());
                        s.p2 += 1;
                        if after_literal_ok(s) {
                            body.push(Step::Str(lit));
                        } else {
                            let c = char::from(s.ch());
                            self.skip_token(s, format!("\"{c}\" can't follow a literal"));
                        }
                    } else {
                        self.skip_token(s, "No `\"' to end string literal".to_owned());
                    }
                }
                b'\'' => {
                    s.p2 += 1;
                    s.scan2_white(b'}', b'%');
                    let name = lowered(s.token());
                    match self.lookup(&name) {
                        None => {
                            let t = String::from_utf8_lossy(s.token()).into_owned();
                            self.skip_token(s, format!("{t} is an unknown function"));
                        }
                        Some(f) if f == wiz => self.recursion(s),
                        Some(f) => body.push(Step::Quote(f)),
                    }
                }
                b'{' => {
                    let name = format!("'{}", self.impl_fn_num).into_bytes();
                    self.impl_fn_num += 1;
                    let class = self.unfinished_class();
                    let imp = self.define(name, class);
                    if self.first_body.is_none() {
                        self.unfinished.push(imp);
                    }
                    body.push(Step::Quote(imp));
                    s.p2 += 1;
                    self.fn_def(s, imp, wiz)?;
                }
                _ => {
                    s.scan2_white(b'}', b'%');
                    let name = lowered(s.token());
                    match self.lookup(&name) {
                        None => {
                            let t = String::from_utf8_lossy(s.token()).into_owned();
                            self.skip_token(s, format!("{t} is an unknown function"));
                        }
                        Some(f) if f == wiz => self.recursion(s),
                        Some(f) => body.push(Step::Call(f)),
                    }
                }
            }
            if !self.eat_or_err(s, "function")? {
                return Ok(());
            }
        }
        let body: Rc<[Step]> = Rc::from(body);
        if self.first_body.is_none() {
            // an unfinished definition's `fn_info` is 0: it runs this body
            for f in std::mem::take(&mut self.unfinished) {
                self.funcs[f].class = Class::Wiz(body.clone());
            }
            self.first_body = Some(body.clone());
        }
        self.funcs[target].class = Class::Wiz(body);
        s.p2 += 1;
        Ok(())
    }

    fn unfinished_class(&self) -> Class {
        Class::Wiz(
            self.first_body
                .clone()
                .unwrap_or_else(|| Rc::from(Vec::new())),
        )
    }

    fn recursion(&mut self, s: &mut Scanner<'_>) {
        let t = String::from_utf8_lossy(s.token()).into_owned();
        self.skip_token(
            s,
            format!(
                "Curse you, wizard, before you recurse me: function {t} is illegal in its own definition"
            ),
        );
    }

    /// `execute`, `iterate` and `reverse`.
    fn cmd_run(&mut self, s: &mut Scanner<'_>, cmd: &str) -> Result<(), Stop> {
        if !self.read_seen {
            return self.bst_err(s, format!("Illegal, {cmd} command before read command"));
        }
        if !self.eat_or_err(s, cmd)? || !self.left_brace(s, cmd)? || !self.eat_or_err(s, cmd)? {
            return Ok(());
        }
        let Some(name) = self.ident(s, cmd)? else {
            return Ok(());
        };
        let Some(f) = self.lookup(&name) else {
            let t = String::from_utf8_lossy(s.token()).into_owned();
            return self.bst_err(s, format!("{t} is an unknown function"));
        };
        if !matches!(self.funcs[f].class, Class::Builtin(_) | Class::Wiz(_)) {
            let t = String::from_utf8_lossy(s.token()).into_owned();
            let d = self.funcs[f].class.describe();
            return self.bst_err(s, format!("{t} has bad function type {d}"));
        }
        if !self.eat_or_err(s, cmd)? || !self.right_brace(s, cmd)? {
            return Ok(());
        }
        self.stack.clear();
        match cmd {
            "execute" => {
                self.mess_with_entries = false;
                self.exec(f)?;
                self.check_command_execution();
            }
            "iterate" => {
                self.mess_with_entries = true;
                for i in 0..self.num_cites {
                    self.cite_ptr = self.sorted[i];
                    self.exec(f)?;
                    self.check_command_execution();
                }
            }
            _ => {
                self.mess_with_entries = true;
                for i in (0..self.num_cites).rev() {
                    self.cite_ptr = self.sorted[i];
                    self.exec(f)?;
                    self.check_command_execution();
                }
            }
        }
        Ok(())
    }

    /// `check_command_execution`.
    fn check_command_execution(&mut self) {
        if !self.stack.is_empty() {
            let n = self.stack.len();
            self.msg(Severity::Info, codes::BST_EXEC, format!("ptr={n}, stack="));
            self.pop_whole_stack();
            self.ex_err("---the literal stack isn't empty");
        }
    }

    /// The `sort` command: by `sort.key$`, ties in cite order (BibTeX's quicksort is
    /// deterministic on this total order, so any correct sort gives its result).
    fn sort(&mut self) {
        let n = self.num_ent_strs;
        let strs = &self.ent_strs;
        self.sorted.sort_by(|&a, &b| {
            strs[a * n + SORT_KEY_NUM]
                .cmp(&strs[b * n + SORT_KEY_NUM])
                .then(a.cmp(&b))
        });
    }

    // ---- execution --------------------------------------------------------------------

    /// `execute_fn`.
    pub fn exec(&mut self, f: FnId) -> Result<(), Stop> {
        if self.overflow {
            self.msg(
                Severity::Fatal,
                codes::LIMIT,
                format!(
                    "Sorry---you've exceeded BibTeX's number of strings {}",
                    self.opts.max_strings
                ),
            );
            return Err(Stop::Halt);
        }
        self.steps += 1;
        if self.steps > self.opts.step_limit {
            self.msg(
                Severity::Fatal,
                codes::LIMIT,
                format!(
                    "the style exceeded {} execution steps; output stops here",
                    self.opts.step_limit
                ),
            );
            return Err(Stop::Halt);
        }
        match &self.funcs[f].class {
            Class::Builtin(b) => {
                let b = *b;
                self.builtin(b)
            }
            Class::Wiz(body) => {
                let body = body.clone();
                self.depth += 1;
                if self.depth > self.opts.depth_limit {
                    self.msg(
                        Severity::Fatal,
                        codes::LIMIT,
                        format!(
                            "the style nested function calls more than {} deep; output stops here",
                            self.opts.depth_limit
                        ),
                    );
                    return Err(Stop::Halt);
                }
                for step in body.iter() {
                    match step {
                        Step::Int(i) => self.push_int(*i),
                        Step::Str(s) => self.push_str(s.clone()),
                        Step::Quote(g) => self.push(Lit::Fn(*g)),
                        Step::Call(g) => self.exec(*g)?,
                    }
                }
                self.depth -= 1;
                Ok(())
            }
            Class::Field(i) => {
                let i = *i;
                if self.mess_with_entries {
                    match &self.fields[self.cite_ptr * self.num_fields + i] {
                        Some(v) => {
                            let v = v.clone();
                            self.push_str(v);
                        }
                        None => self.push(Lit::Missing(f)),
                    }
                } else {
                    self.ex_err("You can't mess with entries here");
                }
                Ok(())
            }
            Class::IntEntry(i) => {
                let i = *i;
                if self.mess_with_entries {
                    let v = self.ent_ints[self.cite_ptr * self.num_ent_ints + i];
                    self.push_int(v);
                } else {
                    self.ex_err("You can't mess with entries here");
                }
                Ok(())
            }
            Class::StrEntry(i) => {
                let i = *i;
                if self.mess_with_entries {
                    let v = self.ent_strs[self.cite_ptr * self.num_ent_strs + i].clone();
                    self.push_str(v);
                } else {
                    self.ex_err("You can't mess with entries here");
                }
                Ok(())
            }
            Class::IntGlobal(v) => {
                let v = *v;
                self.push_int(v);
                Ok(())
            }
            Class::StrGlobal(i) => {
                let v = self.glb_strs[*i].clone();
                self.push_str(v);
                Ok(())
            }
        }
    }

    /// `:=` into variable `f`.
    pub fn assign(&mut self, f: FnId, value: &Lit) {
        match self.funcs[f].class.clone() {
            Class::IntEntry(i) => match value {
                Lit::Int(v) => self.ent_ints[self.cite_ptr * self.num_ent_ints + i] = *v,
                _ => self.wrong(value, "an integer"),
            },
            Class::StrEntry(i) => match value {
                Lit::Str(v) => {
                    let max = self.opts.ent_str_size;
                    let v = if v.len() > max {
                        self.ex_warn(
                            codes::STRING_SIZE,
                            format!("Warning--you've exceeded {max}, the entry-string-size,"),
                        );
                        Rc::from(&v[..max])
                    } else {
                        v.clone()
                    };
                    // byte 127 is BibTeX's end-of-string marker in entry strings
                    let v = match v.iter().position(|&c| c == 127) {
                        Some(k) => Rc::from(&v[..k]),
                        None => v,
                    };
                    self.ent_strs[self.cite_ptr * self.num_ent_strs + i] = v;
                }
                _ => self.wrong(value, "a string"),
            },
            Class::IntGlobal(_) => match value {
                Lit::Int(v) => self.funcs[f].class = Class::IntGlobal(*v),
                _ => self.wrong(value, "an integer"),
            },
            Class::StrGlobal(i) => match value {
                Lit::Str(v) => {
                    let max = self.opts.glob_str_size;
                    let v = if v.len() > max {
                        self.ex_warn(
                            codes::STRING_SIZE,
                            format!("Warning--you've exceeded {max}, the global-string-size,"),
                        );
                        Rc::from(&v[..max])
                    } else {
                        v.clone()
                    };
                    self.glb_strs[i] = v;
                }
                _ => self.wrong(value, "a string"),
            },
            c => {
                let d = c.describe();
                self.ex_err(format!(
                    "You can't assign to type {d}, a nonvariable function class"
                ));
            }
        }
    }

    pub fn is_entry_var(&self, f: FnId) -> bool {
        matches!(self.funcs[f].class, Class::IntEntry(_) | Class::StrEntry(_))
    }

    /// `call.type$`.
    pub fn call_type(&mut self) -> Result<(), Stop> {
        if !self.mess_with_entries {
            self.ex_err("You can't mess with entries here");
            return Ok(());
        }
        match self.types[self.cite_ptr] {
            EntryType::Undefined => self.exec(self.b_default),
            EntryType::Empty => Ok(()),
            EntryType::Fn(f) => self.exec(f),
        }
    }

    /// `type$`.
    pub fn entry_type_name(&self) -> BStr {
        match self.types[self.cite_ptr] {
            EntryType::Fn(f) => self.funcs[f].name.clone(),
            _ => self.null.clone(),
        }
    }

    // ---- the database (`read`) --------------------------------------------------------

    fn cmd_read(&mut self, s: &mut Scanner<'_>) -> Result<(), Stop> {
        if self.read_seen {
            return self.bst_err(s, "Illegal, another read command".to_owned());
        }
        self.read_seen = true;
        if !self.entry_seen {
            return self.bst_err(s, "Illegal, read command before entry command".to_owned());
        }
        self.read_database();
        Ok(())
    }

    fn grow(&mut self, cites: usize) {
        if self.types.len() < cites {
            self.types.resize(cites, EntryType::Empty);
        }
        let nf = cites * self.num_fields;
        if self.fields.len() < nf {
            self.fields.resize(nf, None);
        }
    }

    /// `add_database_cite`: puts `key` at cite position `*ptr` and advances it.
    fn add_database_cite(&mut self, ptr: &mut usize, key: BStr, lc: Vec<u8>) {
        let i = *ptr;
        if self.cite_list.len() <= i {
            self.cite_list.resize(i + 1, self.null.clone());
        }
        self.grow(i + 1);
        self.cite_list[i] = key.clone();
        self.cite_map.insert(key.to_vec(), i);
        self.lc_map.insert(lc, key);
        *ptr += 1;
    }

    /// Expands a value: `at_command` for `@string`/`@preamble` (no trimming);
    /// `own` is the macro being defined by a `@string`.
    fn expand(
        &mut self,
        value: &crate::bib::Value,
        file: &str,
        at_command: bool,
        own: Option<&[u8]>,
    ) -> BStr {
        let mut warn: Vec<(String, &'static str, usize, std::ops::Range<usize>)> = Vec::new();
        let macros = &self.macros;
        let mut v = concat_value(value, |lc, part| {
            let (name, line, span) = match part {
                Part::Macro { name, line, span } => (
                    String::from_utf8_lossy(name).into_owned(),
                    *line,
                    span.clone(),
                ),
                _ => (String::new(), 0, 0..0),
            };
            if own == Some(lc) {
                warn.push((
                    format!("Warning--string name \"{name}\" is used in its own definition"),
                    codes::RECURSIVE_STRING,
                    line,
                    span,
                ));
                return None;
            }
            if let Some(m) = macros.get(lc) {
                Some(m.clone())
            } else {
                warn.push((
                    format!("Warning--string name \"{name}\" is undefined"),
                    codes::UNDEFINED_STRING,
                    line,
                    span,
                ));
                None
            }
        });
        for (t, code, line, span) in warn {
            self.messages
                .push(Message::new(Severity::Warning, code, t).at(file, line, Some(span)));
        }
        if !at_command {
            if v.last() == Some(&b' ') {
                v.pop();
            }
            if v.first() == Some(&b' ') {
                v.remove(0);
            }
        }
        Rc::from(v)
    }

    /// Replays database items in order (bibtex.web §223–§284). Returns the resume
    /// point of a repeated entry: BibTeX abandons it there and rescans the rest of the
    /// file from that position.
    #[allow(clippy::too_many_lines)]
    fn replay_items(
        &mut self,
        file: &BibFile,
        items: &[Item],
        st: &mut ReadState,
    ) -> Option<Resume> {
        for item in items {
            match item {
                Item::String(d) => {
                    let lc = lowered(&d.name);
                    let v = match &d.value {
                        Some(v) => self.expand(v, &file.name, true, Some(&lc)),
                        None => Rc::from(lc.as_slice()),
                    };
                    self.macros.insert(lc, v);
                }
                Item::Preamble(p) => {
                    let v = self.expand(&p.value, &file.name, true, None);
                    self.preambles.push(v);
                }
                Item::Entry(e) => {
                    let Some(key) = &e.key else { continue };
                    let key = key.as_slice();
                    let ty = lowered(&e.entry_type);
                    let type_fn = self
                        .lookup(&ty)
                        .filter(|&f| matches!(self.funcs[f].class, Class::Wiz(_)));
                    let lc = lowered(key);
                    let found = self.lc_map.get(&lc).cloned();
                    let mut entry_cite_ptr = 0usize;
                    if let Some(exact) = &found {
                        entry_cite_ptr = self.cite_map.get(&exact[..]).copied().unwrap_or(0);
                        let ecp = entry_cite_ptr;
                        let mut first_time = false;
                        if !self.all_entries || ecp < st.all_marker || ecp >= st.old_num_cites {
                            if self.types.get(ecp) == Some(&EntryType::Empty) {
                                if !self.all_entries
                                    && ecp >= st.old_num_cites
                                    && !self.cite_map.contains_key(key)
                                {
                                    // on the list only by crossref: use the database key
                                    let k: BStr = Rc::from(key);
                                    self.lc_map.insert(lc.clone(), k.clone());
                                    self.cite_map.insert(key.to_vec(), ecp);
                                    self.cite_list[ecp] = k;
                                }
                                first_time = true;
                            }
                        } else if !st.entry_exists.get(ecp).copied().unwrap_or(true)
                            && lowered(&st.saved[ecp]) == lc
                        {
                            first_time = true;
                        }
                        if !first_time {
                            self.messages.push(
                                Message::new(
                                    Severity::Error,
                                    codes::REPEATED_ENTRY,
                                    format!("Repeated entry \"{}\"", String::from_utf8_lossy(key)),
                                )
                                .at(
                                    &file.name,
                                    e.key_line,
                                    Some(e.span.clone()),
                                ),
                            );
                            return Some(e.resume);
                        }
                    }
                    let store_entry = if self.all_entries {
                        match &found {
                            Some(_) if entry_cite_ptr < st.all_marker => {}
                            Some(exact) => {
                                st.entry_exists[entry_cite_ptr] = true;
                                let exact = exact.clone();
                                entry_cite_ptr = st.cite_ptr;
                                self.add_database_cite(&mut st.cite_ptr, exact, lc.clone());
                            }
                            None => {
                                entry_cite_ptr = st.cite_ptr;
                                self.add_database_cite(&mut st.cite_ptr, Rc::from(key), lc.clone());
                            }
                        }
                        true
                    } else {
                        found.is_some()
                    };
                    if !store_entry {
                        continue;
                    }
                    if let Some(f) = type_fn {
                        self.types[entry_cite_ptr] = EntryType::Fn(f);
                    } else {
                        self.types[entry_cite_ptr] = EntryType::Undefined;
                        self.messages.push(
                            Message::new(
                                Severity::Warning,
                                codes::UNKNOWN_ENTRY_TYPE,
                                format!(
                                    "Warning--entry type for \"{}\" isn't style-file defined",
                                    String::from_utf8_lossy(key)
                                ),
                            )
                            .at(
                                &file.name,
                                e.key_line,
                                Some(e.span.clone()),
                            ),
                        );
                    }
                    for field in &e.fields {
                        let fname = lowered(&field.name);
                        let Some(fidx) =
                            self.lookup(&fname).and_then(|f| match self.funcs[f].class {
                                Class::Field(i) => Some(i),
                                _ => None,
                            })
                        else {
                            continue;
                        };
                        let v = self.expand(&field.value, &file.name, false, None);
                        let fp = entry_cite_ptr * self.num_fields + fidx;
                        if self.fields[fp].is_some() {
                            self.messages.push(
                                Message::new(
                                    Severity::Warning,
                                    codes::EXTRA_FIELD,
                                    format!(
                                        "Warning--I'm ignoring {}'s extra \"{}\" field",
                                        String::from_utf8_lossy(&self.cite_list[entry_cite_ptr]),
                                        String::from_utf8_lossy(&fname)
                                    ),
                                )
                                .at(
                                    &file.name,
                                    field.line,
                                    Some(field.span.clone()),
                                ),
                            );
                            continue;
                        }
                        self.fields[fp] = Some(v.clone());
                        if fidx == CROSSREF_NUM && !self.all_entries {
                            let xlc = lowered(&v);
                            if let Some(exact) = self.lc_map.get(&xlc).cloned() {
                                let idx = self.cite_map.get(&exact[..]).copied().unwrap_or(0);
                                if idx >= st.old_num_cites {
                                    if st.xref.len() <= idx {
                                        st.xref.resize(idx + 1, 0);
                                    }
                                    st.xref[idx] += 1;
                                }
                            } else {
                                let idx = st.cite_ptr;
                                self.add_database_cite(&mut st.cite_ptr, v.clone(), xlc);
                                if st.xref.len() <= idx {
                                    st.xref.resize(idx + 1, 0);
                                }
                                st.xref[idx] = 1;
                            }
                        }
                    }
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_lines)] // one long replay of bibtex.web §223–§300
    fn read_database(&mut self) {
        let bibs = self.bibs;
        let old_num_cites = self.cite_list.len();
        let saved: Vec<BStr> = self.cite_list.clone();
        let entry_exists = vec![false; old_num_cites];
        let xref: Vec<i32> = Vec::new();
        self.grow(old_num_cites);
        let cite_ptr = if self.all_entries {
            self.all_marker
        } else {
            old_num_cites
        };
        let all_marker = self.all_marker;
        let mut st = ReadState {
            old_num_cites,
            saved,
            entry_exists,
            xref,
            cite_ptr,
            all_marker,
        };
        for file in bibs {
            let mut pending: Vec<Message> = file.messages.clone();
            let mut next = self.replay_items(file, &file.items, &mut st);
            while let Some(r) = next {
                let at = r.line_start + r.p2;
                pending.retain(|m| {
                    m.location
                        .as_ref()
                        .and_then(|l| l.span.as_ref())
                        .is_none_or(|sp| sp.start < at)
                });
                let (items, msgs) = file.reparse_from(r);
                pending.extend(msgs);
                next = self.replay_items(file, &items, &mut st);
            }
            self.messages.extend(pending);
        }
        let ReadState {
            saved,
            entry_exists,
            mut xref,
            cite_ptr,
            ..
        } = st;
        let mut saved = saved;
        // ---- final initialization (§285–§300)
        let num_cites = cite_ptr;
        self.grow(num_cites);
        if self.cite_list.len() < num_cites {
            self.cite_list.resize(num_cites, self.null.clone());
        }
        if saved.len() < num_cites {
            saved.resize(num_cites, self.null.clone());
        }
        if xref.len() < num_cites {
            xref.resize(num_cites, 0);
        }
        let nf = self.num_fields;
        // add cross-reference information
        for c in 0..num_cites {
            let Some(x) = self.fields[c * nf + CROSSREF_NUM].clone() else {
                continue;
            };
            let Some(exact) = self.lc_map.get(&lowered(&x)).cloned() else {
                continue;
            };
            self.fields[c * nf + CROSSREF_NUM] = Some(exact.clone());
            let parent = self.cite_map.get(&exact[..]).copied().unwrap_or(0);
            for f in NUM_PREDEFINED_FIELDS..nf {
                if self.fields[c * nf + f].is_none() {
                    self.fields[c * nf + f] = self.fields.get(parent * nf + f).cloned().flatten();
                }
            }
        }
        // subtract cross-reference information
        for c in 0..num_cites {
            let Some(x) = self.fields[c * nf + CROSSREF_NUM].clone() else {
                continue;
            };
            let parent = self
                .lc_map
                .get(&lowered(&x))
                .and_then(|exact| self.cite_map.get(&exact[..]).copied());
            let bad = match parent {
                None => true,
                Some(p) => self.types.get(p).is_none_or(|t| *t == EntryType::Empty),
            };
            if bad {
                self.msg(
                    Severity::Error,
                    codes::BAD_CROSSREF,
                    format!(
                        "A bad cross reference--entry \"{}\" refers to entry \"{}\", which doesn't exist",
                        String::from_utf8_lossy(&self.cite_list[c]),
                        String::from_utf8_lossy(&x)
                    ),
                );
                self.fields[c * nf + CROSSREF_NUM] = None;
                continue;
            }
            let p = parent.unwrap_or(0);
            if self.fields[p * nf + CROSSREF_NUM].is_some() {
                self.msg(
                    Severity::Warning,
                    codes::NESTED_CROSSREF,
                    format!(
                        "Warning--you've nested cross references--entry \"{}\" refers to entry \"{}\", which also refers to something",
                        String::from_utf8_lossy(&self.cite_list[c]),
                        String::from_utf8_lossy(&self.cite_list[p])
                    ),
                );
            }
            if !self.all_entries && p >= old_num_cites && xref[p] < self.opts.min_crossrefs {
                self.fields[c * nf + CROSSREF_NUM] = None;
            }
        }
        // remove missing entries and those cross-referenced too few times
        let mut xptr = 0usize;
        #[allow(clippy::needless_range_loop)] // entries move down while iterating
        for c in 0..num_cites {
            if self.types[c] == EntryType::Empty {
                self.msg(
                    Severity::Warning,
                    codes::MISSING_ENTRY,
                    format!(
                        "Warning--I didn't find a database entry for \"{}\"",
                        String::from_utf8_lossy(&self.cite_list[c])
                    ),
                );
            } else if self.all_entries || c < old_num_cites || xref[c] >= self.opts.min_crossrefs {
                if c > xptr {
                    let k = self.cite_list[c].clone();
                    self.cite_list[xptr].clone_from(&k);
                    self.types[xptr] = self.types[c];
                    self.cite_map.insert(self.cite_list[c].to_vec(), xptr);
                    for f in 0..nf {
                        let v = self.fields[c * nf + f].clone();
                        self.fields[xptr * nf + f] = v;
                    }
                }
                xptr += 1;
            }
        }
        if self.all_entries {
            for (c, s) in saved
                .iter()
                .enumerate()
                .take(old_num_cites)
                .skip(all_marker)
            {
                if !entry_exists[c] {
                    self.msg(
                        Severity::Warning,
                        codes::MISSING_ENTRY,
                        format!(
                            "Warning--I didn't find a database entry for \"{}\"",
                            String::from_utf8_lossy(s)
                        ),
                    );
                }
            }
        }
        self.num_cites = xptr;
        self.cite_list.truncate(xptr);
        self.types.truncate(xptr);
        self.fields.truncate(xptr * nf);
        self.ent_ints = vec![0; self.num_ent_ints * xptr];
        self.ent_strs = vec![self.null.clone(); self.num_ent_strs * xptr];
        self.sorted = (0..xptr).collect();
    }
}

/// After an integer or string literal: white space, the end of the line, `}` or `%`.
fn after_literal_ok(s: &Scanner<'_>) -> bool {
    !s.more() || is_white(s.ch()) || s.ch() == b'}' || s.ch() == b'%'
}

/// `eat_bst_white_space`: skips white space, line ends and `%` comments.
fn eat_bst_white(s: &mut Scanner<'_>) -> bool {
    loop {
        if s.scan_white_space() && s.ch() != b'%' {
            return true;
        }
        if !s.input_ln() {
            return false;
        }
        s.p2 = 0;
    }
}
