//! The text on the screen, also when the picture is split, and what to look for in it.
//!
//! ```no_run
//! # let mut m = r65::c64::C64::new(r65::c64::Roms::find().unwrap());
//! use r65::screen::Pattern;
//! let both: Pattern = "GAME OVER & SCORE".parse()?; // both, at the same moment
//! if m.screen().has(&both) {
//!     print!("{}", m.screen());
//! }
//! # Ok::<(), String>(())
//! ```
//!
//! [`C64::screen`] reads the 1000 cells the VIC's registers point at now, as
//! [`C64::screen_text`] does. A program that shows different screens above each other (a
//! status panel below a map, a picture above text) changes those registers while the
//! picture is drawn, so what they say now is only one of the parts. If the last drawn
//! picture had more than one screen address in it, or bitmap rows beside text, its rows are
//! read as well, each from the characters the VIC fetched for it. Bitmap rows have no text.

use crate::c64::{C64, LINES_PER_FRAME};
use std::fmt;
use std::str::FromStr;

/// The character sets' glyphs that differ from both of the character ROM's (one bit a code).
type OwnGlyphs = u128;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The matrix bytes as the VIC read them.
    codes: [u8; 40],
    /// Where the row's screen begins.
    screen: u16,
    bitmap: bool,
    /// Extended colour mode: codes 0-63 only.
    ecm: bool,
    /// The set the VIC shows is the upper-case one.
    upper: bool,
    own: OwnGlyphs,
}

/// How a row's codes are read: by set, both ways counting for a match.
pub(crate) fn read(code: u8, ecm: bool, upper: bool) -> char {
    match if ecm { code & 0x3f } else { code & 0x7f } {
        0 => '@',
        c @ 1..=26 => (if upper { b'A' } else { b'a' } + c - 1) as char,
        27 => '[',
        29 => ']',
        c @ 32..=63 => c as char,
        c @ 65..=90 if !upper => c as char,
        _ => '.',
    }
}

impl Row {
    fn matches(&self, at: usize, cells: &[Cell], upper: bool) -> bool {
        cells.iter().zip(&self.codes[at..]).all(|(want, &code)| {
            let c = read(code, self.ecm, upper);
            match want {
                Cell::Char(w) => *w == c,
                Cell::Code(w) => *w == code,
                Cell::Own => {
                    let n = code & if self.ecm { 0x3f } else { 0x7f };
                    !c.is_ascii_alphanumeric() && c != ' ' && self.own >> n & 1 != 0
                }
            }
        })
    }

    fn has(&self, cells: &[Cell]) -> bool {
        !self.bitmap
            && cells.len() <= 40
            && (0..=40 - cells.len()).any(|at| self.matches(at, cells, false) || self.matches(at, cells, self.upper))
    }

    fn text(&self) -> String {
        self.codes.iter().map(|&c| read(c, self.ecm, self.upper)).collect()
    }
}

/// The text screen at one moment ([`C64::screen`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    /// The 25 rows the registers point at.
    now: Vec<Row>,
    /// The rows of the last drawn picture, if it was split.
    drawn: Vec<Row>,
}

impl Screen {
    /// Is it on the screen: each of the pattern's parts within one row?
    pub fn has(&self, p: &Pattern) -> bool {
        p.parts.iter().all(|cells| self.now.iter().chain(&self.drawn).any(|r| r.has(cells)))
    }

    /// Did the last drawn picture have more than one part (screen addresses, or a bitmap
    /// beside text)?
    pub fn split(&self) -> bool {
        !self.drawn.is_empty()
    }

    /// Where the text was read, in words: `rows 0-19 from $0400, 20-24 from $3c00`, with
    /// the bitmap rows named. Rows count from 0.
    pub fn whence(&self) -> String {
        let rows = if self.split() { &self.drawn } else { &self.now };
        let part = |r: &Row| (r.screen, r.bitmap);
        let mut out = Vec::new();
        let mut from = 0;
        while from < rows.len() {
            let (screen, bitmap) = part(&rows[from]);
            let to = (from..rows.len()).take_while(|&i| part(&rows[i]) == (screen, bitmap)).last().unwrap();
            let word = if from == to { "row" } else { "rows" };
            let which = if from == to { from.to_string() } else { format!("{from}-{to}") };
            out.push(match bitmap {
                true if self.split() => format!("{word} {which} a bitmap (no text; its colours at ${screen:04x})"),
                true => format!("the VIC shows a bitmap: this is its colour memory at ${screen:04x}, not text"),
                false => format!("{word} {which} from ${screen:04x}"),
            });
            from = to + 1;
        }
        let s = out.join(", ");
        if self.split() { format!("split screen, as last drawn: {s}") } else { s }
    }

    /// Is it one text screen at $0400, where BASIC has it?
    pub fn plain(&self) -> bool {
        !self.split() && self.now.iter().all(|r| r.screen == 0x0400 && !r.bitmap)
    }
}

/// The rows as they look (`C64::screen_text_shown`); of a split screen each row as it was
/// drawn, a bitmap row as an empty line.
impl fmt::Display for Screen {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for r in if self.split() { &self.drawn } else { &self.now } {
            let blank = self.split() && r.bitmap;
            writeln!(f, "{}", if blank { String::new() } else { r.text() })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Cell {
    Char(char),
    /// A screen code as it stands in memory.
    Code(u8),
    /// A character of the program's own: an umlaut.
    Own,
}

/// A text to look for. `&` joins texts that have to be there at the same moment, each
/// within one row, anywhere (`GAME OVER & SCORE`, spaces around the `&` do not count; `\&`
/// is the character itself). `{$xx}` is a screen code, bit 7 (reversed) included. An umlaut
/// or `ß` stands for any character that the program's own character set has drawn anew and
/// that is no letter, digit or space: which code a game puts its umlauts at is its own
/// affair. Letters are found in either set, `.` stands for any character without a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    source: String,
    parts: Vec<Vec<Cell>>,
}

impl Pattern {
    /// As written.
    pub fn as_str(&self) -> &str {
        &self.source
    }
}

impl FromStr for Pattern {
    type Err = String;

    fn from_str(text: &str) -> Result<Pattern, String> {
        let bad = |why: String| format!("{why}: {text:?}");
        let mut parts = vec![Vec::new()];
        let mut rest = text.chars();
        while let Some(c) = rest.next() {
            let cell = match c {
                '&' => {
                    parts.push(Vec::new());
                    continue;
                }
                '\\' if rest.as_str().starts_with('&') => {
                    rest.next();
                    Cell::Char('&')
                }
                '{' if rest.as_str().starts_with('$') => {
                    let (code, after) = rest.as_str()[1..].split_once('}').ok_or_else(|| bad("{$ without its }".into()))?;
                    let code = u8::from_str_radix(code, 16).map_err(|_| bad(format!("{{${code}}} is no screen code")))?;
                    rest = after.chars();
                    Cell::Code(code)
                }
                'ä' | 'ö' | 'ü' | 'Ä' | 'Ö' | 'Ü' | 'ß' => Cell::Own,
                c if c.is_ascii() => Cell::Char(c),
                c => return Err(bad(format!("{c:?} is not on a C64's screen as such: write its screen code as {{$xx}}"))),
            };
            parts.last_mut().unwrap().push(cell);
        }
        if parts.len() > 1 {
            for p in &mut parts {
                let blank = |c: &Cell| *c == Cell::Char(' ');
                p.truncate(p.iter().rposition(|c| !blank(c)).map_or(0, |i| i + 1));
                p.drain(..p.iter().take_while(|c| blank(c)).count());
            }
        }
        if parts.iter().any(Vec::is_empty) {
            return Err(bad(if parts.len() > 1 { "nothing on one side of the & (\\& is the character)" } else { "no text to look for" }.into()));
        }
        if parts.iter().any(|p| p.len() > 40) {
            return Err(bad("a text to look for is at most a screen row, 40 characters".into()));
        }
        Ok(Pattern { source: text.to_string(), parts })
    }
}

impl C64 {
    /// The text on the screen now, the rows of a split screen included (`r65::screen`).
    pub fn screen(&self) -> Screen {
        let bus = &self.bus;
        // the sets seen, so that each is compared with the ROM's once
        let mut sets: Vec<(u16, bool, OwnGlyphs)> = Vec::new();
        let mut set = |bank: u16, d018: u8| {
            let base = bank + (((d018 & 0x0e) as u16) << 10);
            if let Some(&(_, upper, own)) = sets.iter().find(|s| s.0 == base) {
                return (upper, own);
            }
            let (mut upper, mut own) = (0, 0);
            for c in 0..128 {
                let glyph = |r| bus.vic_read_in(bank, (base & 0x3fff) + c * 8 + r);
                let is = |rom: u16| (0..8).all(|r| glyph(r) == bus.rom_glyph(rom + c * 8 + r));
                let in_upper = is(0);
                upper += (in_upper && (1..=26).contains(&c)) as u32;
                own |= ((!in_upper && !is(0x800)) as OwnGlyphs) << c;
            }
            sets.push((base, upper > 13, own));
            (upper > 13, own)
        };
        let vic = |r: usize| bus.vic_register(r);
        let (d011, d018, bank) = (vic(0x11), vic(0x18), bus.vic_bank());
        let screen = ((d018 >> 4) as u16) << 10;
        let (upper, own) = set(bank, d018);
        let now = (0..25)
            .map(|row| Row {
                codes: std::array::from_fn(|i| bus.vic_read(screen + row * 40 + i as u16)),
                screen: bank + screen,
                bitmap: d011 & 0x20 != 0,
                ecm: d011 & 0x40 != 0,
                upper,
                own,
            })
            .collect();

        // the rows of the last picture: each begins on the first badline that fetched it
        let mut drawn: Vec<Row> = Vec::new();
        let mut fetched = None;
        for line in 0x30..=0xf7 {
            let rec = bus.drawn_line(line);
            let Some(at) = rec.matrix_at() else { continue };
            if fetched == Some(at & 0x3ff) {
                continue; // more badlines for the same row (FLI)
            }
            fetched = Some(at & 0x3ff);
            // the modes of its middle: a split's writes come around its first lines
            let r = &bus.drawn_line((line + 3).min(LINES_PER_FRAME as u16 - 1)).regs;
            let (upper, own) = set(at & 0xc000, r[0x18]);
            drawn.push(Row {
                codes: rec.codes,
                screen: at & 0xfc00,
                bitmap: r[0x11] & 0x20 != 0,
                ecm: r[0x11] & 0x40 != 0,
                upper,
                own,
            });
        }
        let part = |r: &Row| (r.screen, r.bitmap);
        if drawn.iter().all(|r| part(r) == part(&drawn[0])) {
            drawn.clear();
        }
        Screen { now, drawn }
    }
}
