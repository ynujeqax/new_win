//! Colours for programs and settings, line by line. It only looks for words,
//! strings, numbers and comments: a wrong guess is a wrong colour, no more.
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Plain,
    Comment,
    Word,
    Text,
    Number,
    /// A key of the settings, a variable, an attribute.
    Name,
}

#[derive(PartialEq)]
pub struct Language {
    /// What makes the rest of a line a comment.
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// Strings that can go on in the next line, and whether they know escapes.
    long: &'static [(&'static str, &'static str, bool)],
    /// Strings that end with their line.
    quotes: &'static str,
    escape: char,
    words: &'static str,
    kin: Kin,
}

#[derive(Clone, Copy, PartialEq)]
enum Kin {
    Usual,
    /// `'a` is no string.
    Rust,
    /// Large and small letters are the same, `$name` is a variable.
    Shell,
    /// A string before a colon is a name.
    Json,
    /// The line begins with a name before one of these.
    Keys(char),
    Tags,
}

/// What a line leaves for the next one.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Open {
    #[default]
    Nothing,
    Until(&'static str, Kind, bool),
    Tag,
}

const USUAL: Language = Language {
    line: &["//"],
    block: Some(("/*", "*/")),
    long: &[],
    quotes: "\"'",
    escape: '\\',
    words: "",
    kin: Kin::Usual,
};

static RUST: Language = Language {
    long: &[
        ("r#\"", "\"#", false),
        ("r\"", "\"", false),
        ("\"", "\"", true),
    ],
    quotes: "'",
    words: "as async await break const continue crate dyn else enum extern false fn for if impl in \
            let loop match mod move mut pub ref return self Self static struct super trait true \
            type unsafe use where while",
    kin: Kin::Rust,
    ..USUAL
};

static C: Language = Language {
    words: "#define #elif #else #endif #error #if #ifdef #ifndef #include #pragma #undef #version \
            alignas auto bool break case catch char class const constexpr continue default delete \
            do double else enum explicit extern false float for friend goto if inline int long \
            namespace new noexcept nullptr operator override private protected public return short \
            signed sizeof static struct switch template this throw true try typedef typename union \
            unsigned using virtual void volatile while NULL in out inout uniform varying vec2 vec3 \
            vec4 mat3 mat4 float2 float3 float4 float4x4 cbuffer",
    ..USUAL
};

/// C#, Java, Kotlin, Swift and Dart.
static SHARP: Language = Language {
    long: &[("\"\"\"", "\"\"\"", true), ("@\"", "\"", false)],
    words: "#if #else #endif #region #endregion abstract as async await base bool break byte case \
            catch char class const continue decimal default delegate do double else enum event \
            explicit extends extension extern false final finally fixed float for foreach fun func \
            get goto guard if implements implicit import in init instanceof int interface internal \
            is let lock long namespace new null nil object open operator out override package \
            params private protected public readonly record ref return sealed self set short sizeof \
            static string struct super switch synchronized this throw throws true try typeof uint \
            ulong unsafe using val var virtual void volatile when where while yield",
    ..USUAL
};

static SCRIPT: Language = Language {
    long: &[("`", "`", true)],
    words: "abstract any as async await boolean break case catch class const continue debugger \
            declare default delete do else enum export extends false finally for from function get \
            if implements import in instanceof interface keyof let namespace never new null number \
            of private protected public readonly return set static string super switch this throw \
            true try type typeof undefined unknown var void while with yield",
    ..USUAL
};

static GO: Language = Language {
    long: &[("`", "`", false)],
    words: "bool break byte case chan const continue default defer else error fallthrough false \
            float32 float64 for func go goto if import int int32 int64 interface iota map nil \
            package range return rune select string struct switch true type uint uint32 uint64 var",
    ..USUAL
};

/// And the language of Godot.
static PYTHON: Language = Language {
    line: &["#"],
    block: None,
    long: &[("\"\"\"", "\"\"\"", true), ("'''", "'''", true)],
    words: "False None True and as assert async await break case class class_name const continue \
            def del elif else enum except extends false finally for from func global if import in \
            is lambda match nonlocal not null onready or pass raise return self signal static true \
            try var while with yield",
    ..USUAL
};

static SHELL: Language = Language {
    line: &["#"],
    block: None,
    long: &[("\"", "\"", true), ("'", "'", false)],
    words: "case do done echo elif else esac exit export fi for function if in local readonly \
            return set shift source then unset until while",
    kin: Kin::Shell,
    ..USUAL
};

static POWER: Language = Language {
    line: &["#"],
    block: Some(("<#", "#>")),
    long: &[
        ("@\"", "\"@", false),
        ("@'", "'@", false),
        ("\"", "\"", true),
        ("'", "'", false),
    ],
    escape: '`',
    words: "begin break catch class continue data do else elseif end enum exit filter finally for \
            foreach function if in param process return switch throw trap try until using while",
    kin: Kin::Shell,
    ..USUAL
};

static BATCH: Language = Language {
    line: &["rem ", "::"],
    block: None,
    quotes: "\"",
    escape: '\0',
    words: "call cd copy defined del do echo else endlocal equ errorlevel exist exit for geq goto \
            gtr if in leq lss mkdir neq not off on pause popd pushd rd set setlocal shift start \
            xcopy",
    kin: Kin::Shell,
    ..USUAL
};

static SQL: Language = Language {
    line: &["--"],
    escape: '\0',
    long: &[("'", "'", false)],
    words: "add all alter and as asc begin between by case check column commit constraint create \
            cross database declare default delete desc distinct drop else end exists foreign from \
            full function group having if in index inner insert into is join key left like limit \
            not null offset on or order outer primary procedure references return right rollback \
            select set table then top transaction trigger truncate union unique update use using \
            values view when where while with",
    kin: Kin::Shell,
    ..USUAL
};

static LUA: Language = Language {
    line: &["--"],
    block: Some(("--[[", "]]")),
    long: &[("[[", "]]", false)],
    words: "and break do else elseif end false for function goto if in local nil not or repeat \
            return then true until while",
    ..USUAL
};

static JSON: Language = Language {
    quotes: "\"",
    words: "false null true",
    kin: Kin::Json,
    ..USUAL
};

static TOML: Language = Language {
    line: &["#"],
    block: None,
    long: &[("\"\"\"", "\"\"\"", true), ("'''", "'''", false)],
    words: "false true",
    kin: Kin::Keys('='),
    ..USUAL
};

static INI: Language = Language {
    line: &[";", "#"],
    block: None,
    quotes: "\"",
    escape: '\0',
    kin: Kin::Keys('='),
    ..USUAL
};

static YAML: Language = Language {
    line: &["#"],
    block: None,
    words: "false no null off on true yes",
    kin: Kin::Keys(':'),
    ..USUAL
};

static CSS: Language = Language {
    kin: Kin::Keys(':'),
    ..USUAL
};

static TAGS: Language = Language {
    line: &[],
    block: Some(("<!--", "-->")),
    escape: '\0',
    kin: Kin::Tags,
    ..USUAL
};

/// Where the text ends, together with its end.
fn until(text: &str, close: &str, escape: Option<char>) -> Option<usize> {
    let mut skip = false;
    for (at, c) in text.char_indices() {
        if std::mem::take(&mut skip) {
            continue;
        }
        if text[at..].starts_with(close) {
            return Some(at + close.len());
        }
        skip = Some(c) == escape;
    }
    None
}

fn within(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The pieces of one line, one after another.
struct Pieces<'a> {
    line: &'a str,
    at: usize,
    all: Vec<(Kind, Range<usize>)>,
}

impl<'a> Pieces<'a> {
    fn rest(&self) -> &'a str {
        &self.line[self.at..]
    }

    fn take(&mut self, kind: Kind, length: usize) {
        let to = self.at + length;
        match self.all.last_mut() {
            Some((last, range)) if *last == kind => range.end = to,
            _ if length > 0 => self.all.push((kind, self.at..to)),
            _ => {}
        }
        self.at = to;
    }

    /// The length of what `good` lets through.
    fn run(&self, good: impl Fn(char) -> bool) -> usize {
        let rest = self.rest();
        rest.find(|c| !good(c)).unwrap_or(rest.len())
    }
}

impl Language {
    pub fn of(extension: &str) -> Option<&'static Self> {
        Some(match extension.to_ascii_lowercase().as_str() {
            "rs" => &RUST,
            "c" | "h" | "cpp" | "hpp" | "cc" | "cxx" | "hh" | "inl" | "ino" | "glsl" | "hlsl"
            | "vert" | "frag" | "shader" => &C,
            "cs" | "java" | "kt" | "kts" | "swift" | "dart" => &SHARP,
            "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" => &SCRIPT,
            "go" => &GO,
            "py" | "pyw" | "gd" => &PYTHON,
            "sh" | "bash" | "zsh" => &SHELL,
            "ps1" | "psm1" | "psd1" => &POWER,
            "bat" | "cmd" => &BATCH,
            "sql" => &SQL,
            "lua" => &LUA,
            "json" | "jsonc" | "ipynb" => &JSON,
            "toml" => &TOML,
            "ini" | "cfg" | "conf" | "inf" | "reg" | "properties" | "env" | "editorconfig"
            | "gitconfig" => &INI,
            "yaml" | "yml" => &YAML,
            "css" | "scss" | "less" => &CSS,
            "xml" | "html" | "htm" | "xaml" | "csproj" | "vcxproj" | "props" | "targets"
            | "plist" | "config" | "resx" | "vue" | "svelte" => &TAGS,
            _ => return None,
        })
    }

    /// Every part of a line with its kind. Together they are the whole line.
    pub fn pieces(&self, line: &str, open: &mut Open) -> Vec<(Kind, Range<usize>)> {
        let mut out = Pieces {
            line,
            at: 0,
            all: Vec::new(),
        };
        if let (Kin::Keys(mark), Open::Nothing) = (self.kin, *open) {
            key(&mut out, mark);
        }
        let shell = self.kin == Kin::Shell;
        while let Some(c) = out.rest().chars().next() {
            let rest = out.rest();
            if let Open::Until(close, kind, escapes) = *open {
                let end = until(rest, close, escapes.then_some(self.escape));
                out.take(kind, end.unwrap_or(rest.len()));
                if end.is_some() {
                    *open = Open::Nothing;
                }
                continue;
            }
            if let Some((begin, end)) = self.block.filter(|b| rest.starts_with(b.0)) {
                out.take(Kind::Comment, begin.len());
                *open = Open::Until(end, Kind::Comment, false);
                continue;
            }
            if self.kin == Kin::Tags {
                tag(&mut out, c, open);
                continue;
            }
            let before = line[..out.at].chars().next_back();
            let comment = |mark: &&str| {
                let here = rest.get(..mark.len());
                here.is_some_and(|here| here.eq_ignore_ascii_case(mark))
                    && match *mark {
                        // Part of a word or an address.
                        "#" | ";" | "rem " => before.is_none_or(char::is_whitespace),
                        "//" => before != Some(':'),
                        _ => true,
                    }
            };
            if self.line.iter().any(comment) {
                out.take(Kind::Comment, rest.len());
                break;
            }
            // A letter before it would make it another word.
            let begins = |open: &str| {
                rest.starts_with(open) && !(open.starts_with('r') && before.is_some_and(within))
            };
            if let Some(&(begin, end, escapes)) = self.long.iter().find(|l| begins(l.0)) {
                out.take(Kind::Text, begin.len());
                *open = Open::Until(end, Kind::Text, escapes);
                continue;
            }
            if self.quotes.contains(c) {
                let mut after = rest[1..].chars();
                if self.kin == Kin::Rust && after.next() != Some('\\') && after.next() != Some('\'')
                {
                    out.take(Kind::Plain, 1);
                    continue;
                }
                let close = &rest[..1];
                let end = until(&rest[1..], close, Some(self.escape));
                let end = end.map_or(rest.len(), |end| end + 1);
                let name = self.kin == Kin::Json && rest[end..].trim_start().starts_with(':');
                out.take(if name { Kind::Name } else { Kind::Text }, end);
            } else if c.is_ascii_digit() {
                let mut length = out.run(within);
                // A range of numbers has two points.
                if rest[length..].starts_with('.')
                    && rest[length + 1..].starts_with(|c: char| c.is_ascii_digit())
                {
                    length += 1;
                    length += rest[length..]
                        .find(|c| !within(c))
                        .unwrap_or(rest.len() - length);
                }
                out.take(Kind::Number, length);
            } else if within(c) || matches!(c, '#' | '@') || shell && c == '$' {
                let length = c.len_utf8();
                let length = length
                    + rest[length..]
                        .find(|c| !within(c))
                        .unwrap_or(rest.len() - length);
                let word = &rest[..length];
                let known = self
                    .words
                    .split_ascii_whitespace()
                    .any(|known| match shell {
                        true => known.eq_ignore_ascii_case(word),
                        false => known == word,
                    });
                out.take(
                    match c {
                        _ if known => Kind::Word,
                        '$' | '@' if length > 1 => Kind::Name,
                        _ => Kind::Plain,
                    },
                    length,
                );
            } else {
                out.take(Kind::Plain, c.len_utf8());
            }
        }
        out.all
    }
}

/// "[section]", "name = value" and "- name: value".
fn key(out: &mut Pieces, mark: char) {
    let indent = out.run(|c| c.is_whitespace() || mark == ':' && c == '-');
    out.take(Kind::Plain, indent);
    let rest = out.rest();
    if mark == '=' && rest.starts_with('[') {
        let end = until(rest, "]", None).unwrap_or(rest.len());
        // Two of them are a list of sections.
        let twice = usize::from(rest[end..].starts_with(']'));
        return out.take(Kind::Word, end + twice);
    }
    let Some(at) = rest.find(mark) else { return };
    let name = &rest[..at];
    let ends = mark == '='
        || rest[at + 1..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace);
    if ends && !name.contains(['"', '\'', '#', ';', '{', '(', '/']) {
        out.take(Kind::Name, name.trim_end().len());
    }
}

/// One step through markup, inside of a tag and between them.
fn tag(out: &mut Pieces, c: char, open: &mut Open) {
    let rest = out.rest();
    if *open != Open::Tag {
        if c != '<' {
            return out.take(Kind::Plain, rest.find('<').unwrap_or(rest.len()));
        }
        out.take(Kind::Plain, 1);
        let mark = out.run(|c| matches!(c, '/' | '?' | '!'));
        out.take(Kind::Plain, mark);
        // A sign of comparison in a text is no tag.
        if out.rest().starts_with(|c: char| c.is_alphabetic()) {
            let name = out.run(|c| within(c) || matches!(c, '-' | ':' | '.'));
            out.take(Kind::Word, name);
            *open = Open::Tag;
        }
        return;
    }
    match c {
        '"' | '\'' => {
            let end = until(&rest[1..], &rest[..1], None);
            out.take(Kind::Text, end.map_or(rest.len(), |end| end + 1));
        }
        '>' => {
            out.take(Kind::Plain, 1);
            *open = Open::Nothing;
        }
        _ => {
            let name = out.run(|c| within(c) || matches!(c, '-' | ':' | '.' | '@'));
            match name {
                0 => out.take(Kind::Plain, c.len_utf8()),
                _ => out.take(Kind::Name, name),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kinds as letters under the text.
    fn look(extension: &str, text: &str) -> String {
        let language = Language::of(extension).unwrap();
        let mut open = Open::default();
        let mut out = Vec::new();
        for line in text.split('\n') {
            let mut kinds = String::new();
            let mut at = 0;
            for (kind, range) in language.pieces(line, &mut open) {
                assert_eq!(range.start, at, "{line}");
                at = range.end;
                let letter = match kind {
                    Kind::Plain => ' ',
                    Kind::Comment => 'c',
                    Kind::Word => 'w',
                    Kind::Text => 't',
                    Kind::Number => 'n',
                    Kind::Name => 'k',
                };
                kinds.extend(line[range].chars().map(|_| letter));
            }
            assert_eq!(at, line.len(), "{line}");
            out.push(kinds.trim_end().to_owned());
        }
        out.join("\n")
    }

    #[test]
    fn code_has_its_words_strings_numbers_and_comments() {
        for (extension, text, kinds) in [
            (
                "rs",
                "let a: &'a str = \"b\\\"c\"; // d\nfor c in ['x', '\\''] {} /* one\ntwo */ 1..2.5f32",
                "www              tttttt  cccc\nwww   ww  ttt  tttt     cccccc\ncccccc n  nnnnnn",
            ),
            (
                "RS",
                "r#\"a\"b\nc\"# \"d\ne\" for_ r\"\\\" x",
                "tttttt\nttt tt\ntt      tttt",
            ),
            (
                "cpp",
                "#include <a>\nint n = 0xFFu; // http://",
                "wwwwwwww\nwww     nnnnn  cccccccccc",
            ),
            ("js", "`a\n${b}` + 'c\nif", "tt\nttttt   tt\nww"),
            (
                "py",
                "@x\ndef f(): # c\n    \"\"\"d\n#e\"\"\" None",
                "kk\nwww      ccc\n    tttt\nttttt wwww",
            ),
            (
                "ps1",
                "IF ($a -eq \"b`\"c\") { <# d\n#> 5 }",
                "ww  kk     tttttt    cccc\ncc n",
            ),
            (
                "bat",
                "@echo off\nREM one\nset b=\"c:\\\" 1",
                "kkkkk www\nccccccc\nwww   ttttt n",
            ),
            (
                "sql",
                "SELECT 'it''s' FROM t -- c",
                "wwwwww ttttttt wwww   cccc",
            ),
            (
                "lua",
                "--[[ a\nb ]] local x -- c",
                "cccccc\ncccc wwwww   cccc",
            ),
            (
                "css",
                ".a { }\n  color: #fff; /* b */",
                "\n  kkkkk        ccccccc",
            ),
        ] {
            assert_eq!(look(extension, text), kinds, "{extension}");
        }
    }

    #[test]
    fn settings_have_names_before_their_values() {
        for (extension, text, kinds) in [
            (
                "json",
                "{\"a\" : \"b\", \"c\": [1.5, true]}",
                " kkk   ttt  kkk   nnn  wwww",
            ),
            (
                "toml",
                "[[bin]]\nname = \"a=b\" # c\n\"x\" = 1\n  \"y=z\",",
                "wwwwwww\nkkkk   ttttt ccc\nttt   n\n  ttttt",
            ),
            ("ini", "; a\nPath=C:\\a#b;c\n[s] ; d", "ccc\nkkkk\nwww ccc"),
            (
                "yaml",
                "- name: x # c\n  url: http://a:80",
                "  kkkk    ccc\n  kkk           nn",
            ),
            (
                "html",
                "<!-- a\n--> <a href=\"b\"\n  id='c'>1 < 2</a>",
                "cccccc\nccc  w kkkk ttt\n  kk ttt        w",
            ),
        ] {
            assert_eq!(look(extension, text), kinds, "{extension}");
        }
        assert!(Language::of("txt").is_none() && Language::of("md").is_none());
    }

    #[test]
    fn any_text_comes_back_whole() {
        let odd = "Ж'\\\"🙂r#\"<a Ї='<!--[[@\"$\u{a0}:/*#\t1.é..`[x]=\"\"\"<#--rem ::";
        for extension in [
            "rs", "c", "cs", "js", "go", "py", "sh", "ps1", "bat", "sql", "lua", "json", "toml",
            "ini", "yml", "css", "xml",
        ] {
            for (from, _) in odd.char_indices() {
                for (to, _) in odd.char_indices().filter(|(to, _)| *to >= from) {
                    look(extension, &format!("{}\n{}", &odd[from..to], &odd[to..]));
                }
            }
        }
    }
}
