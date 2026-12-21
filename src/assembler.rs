//! py65's one-line assembler (py65/assembler.py): `LDA ($10),Y` to bytes.
//!
//! Faithful to py65, quirks included:
//! - operands are numbers or labels as the `AddressParser` reads them (`$1F`, `+31`,
//!   `%11111`, the default radix, `label+2`); `#'A'` is the character's code;
//! - an immediate operand drops whatever follows it (`LDA #$10,X` is `LDA #$10`), and
//!   text after a second space is dropped (`LDA $10 ,X` is `LDA $10`);
//! - a zero-page form is taken where the opcode has one (`LDA $0010` is `A5 10`);
//! - a branch out of reach wraps without an error;
//! - `???` assembles to $02, the first opcode py65 has no instruction for.
//!
//! ```
//! use r65::assembler::Assembler;
//! use r65::disassembler::Disassembler;
//!
//! let mut asm = Assembler::new();
//! asm.labels.set_label("chrout", 0xffd2);
//! assert_eq!(asm.assemble("JSR chrout", 0xc000).unwrap(), [0x20, 0xd2, 0xff]);
//! assert_eq!(asm.assemble("bne $c000", 0xc010).unwrap(), [0xd0, 0xee]);
//!
//! let mut dis = Disassembler::new();
//! dis.labels = asm.labels.clone();
//! let mem = [0x20, 0xd2, 0xff];
//! assert_eq!(dis.instruction_at(|a| mem[(a - 0xc000) as usize], 0xc000), (3, "JSR chrout".into()));
//! ```

use std::fmt;

use crate::addressing::{AddressError, AddressParser, py_isspace};
use crate::disassembler::{InstructionSet, MPU6502};

/// Why a statement did not assemble.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AsmError {
    /// py65's SyntaxError (with the statement).
    Syntax(String),
    /// py65's OverflowError from the assembler: an immediate above $FF, or bytes past the
    /// top of memory.
    Overflow,
    /// The operand's number or label (py65's KeyError / OverflowError from the parser).
    Address(AddressError),
}

impl fmt::Display for AsmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AsmError::Syntax(s) => write!(f, "syntax error: {s}"),
            AsmError::Overflow => write!(f, "overflow"),
            AsmError::Address(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AsmError {}

impl From<AddressError> for AsmError {
    fn from(e: AddressError) -> Self {
        AsmError::Address(e)
    }
}

/// py65's operand formats per addressing mode, in the order they are tried. `FF` stands
/// for two hex digits (a captured byte), everything else is literal.
const ADDRESSING: [(&str, &str); 16] = [
    ("zpi", "($00FF)"),
    ("zpx", "$00FF,X"),
    ("zpy", "$00FF,Y"),
    ("zpg", "$00FF"),
    ("inx", "($00FF,X)"),
    ("iax", "($FFFF,X)"),
    ("iny", "($00FF),Y"),
    ("ind", "($FFFF)"),
    ("abx", "$FFFF,X"),
    ("aby", "$FFFF,Y"),
    ("abs", "$FFFF"),
    ("rel", "$FFFF"),
    ("imp", ""),
    ("acc", ""),
    ("acc", "A"),
    ("imm", "#$FF"),
];

pub struct Assembler {
    pub set: InstructionSet,
    pub labels: AddressParser,
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Assembler {
    /// The 6502, no labels.
    pub fn new() -> Self {
        Assembler { set: MPU6502, labels: AddressParser::new() }
    }

    pub fn with(set: InstructionSet, labels: AddressParser) -> Self {
        Assembler { set, labels }
    }

    /// Assemble one statement at `pc` (needed for branches).
    pub fn assemble(&self, statement: &str, pc: u32) -> Result<Vec<u8>, AsmError> {
        let (opcode, operand) = self.normalize_and_split(statement)?;
        for (mode, format) in ADDRESSING {
            let Some(groups) = match_format(format, &operand) else { continue };
            let Some(op) = self.set.opcode(&opcode, mode) else { continue };
            let mut bytes = vec![op];
            if mode == "rel" {
                let absolute = (groups[0] as i64) << 8 | groups[1] as i64;
                bytes.push((absolute - pc as i64 - 2) as u8);
            } else {
                bytes.extend(groups.iter().rev());
            }
            if pc as u64 + bytes.len() as u64 > 1 << 16 {
                return Err(AsmError::Overflow);
            }
            return Ok(bytes);
        }
        Err(AsmError::Syntax(statement.to_string()))
    }

    /// py65's `normalize_and_split`: white space collapsed, the operand's number or label
    /// written as `$hhhh` (`#$hh` for an immediate), then (mnemonic, operand) in upper case.
    pub fn normalize_and_split(&self, statement: &str) -> Result<(String, String), AsmError> {
        let mut statement = statement.split(py_isspace).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        if let Some((before, target, after)) = split_statement(&statement) {
            let t: Vec<char> = target.chars().collect();
            if t[0] == '#' {
                let syntax = || AsmError::Syntax(statement.clone());
                let number = match t.get(1) {
                    None => return Err(syntax()),
                    Some('\'' | '"') => *t.get(2).ok_or_else(syntax)? as i128,
                    Some(_) => self.labels.number(&target[1..])?,
                };
                if !(0..=0xff).contains(&number) {
                    return Err(AsmError::Overflow);
                }
                statement = format!("{before}#${number:02x}");
            } else if target != "a" && target != "A" {
                let address = self.labels.number(&target)?;
                statement = format!("{before}${address:04x}{after}");
            }
        }
        let mut parts = statement.splitn(3, ' ');
        let opcode = parts.next().unwrap_or("").trim_matches(py_isspace).to_uppercase();
        let operand = parts.next().unwrap_or("").trim_matches(py_isspace).to_uppercase();
        Ok((opcode, operand))
    }
}

/// `^([A-z]{3}[0-7]?\s+\(?\s*)([^,\s\)]+)(\s*[,xXyY\s]*\)?[,xXyY\s]*)$`, trying the
/// alternatives in the order Python's backtracking does; (before, target, after).
fn split_statement(s: &str) -> Option<(String, String, String)> {
    let c: Vec<char> = s.chars().collect();
    let text = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    // [A-z] is the ASCII range A..z, which includes [ \ ] ^ _ and `
    if c.len() < 3 || !c[..3].iter().all(|&ch| ('A'..='z').contains(&ch)) {
        return None;
    }
    let spaces = |from: usize| c[from.min(c.len())..].iter().take_while(|&&ch| py_isspace(ch)).count();
    // tail_ok(i): c[i..] is only `,xXyY`, blanks and at most one `)`; counted once from
    // the end, so trying every split stays linear
    let mut parens_from = vec![0usize; c.len() + 1];
    let mut clean_from = vec![true; c.len() + 1];
    for i in (0..c.len()).rev() {
        let ch = c[i];
        parens_from[i] = parens_from[i + 1] + (ch == ')') as usize;
        clean_from[i] = clean_from[i + 1] && (matches!(ch, ')' | ',' | 'x' | 'X' | 'y' | 'Y') || py_isspace(ch));
    }
    let tail_ok = |from: usize| clean_from[from] && parens_from[from] <= 1;
    let digit = matches!(c.get(3), Some('0'..='7'));
    for p in if digit { vec![4, 3] } else { vec![3] } {
        for k in (1..=spaces(p)).rev() {
            let q = p + k;
            for r in if c.get(q) == Some(&'(') { vec![q + 1, q] } else { vec![q] } {
                for j in (0..=spaces(r)).rev() {
                    let t0 = r + j;
                    let run = c[t0..].iter().take_while(|&&ch| ch != ',' && ch != ')' && !py_isspace(ch)).count();
                    for len in (1..=run).rev() {
                        if tail_ok(t0 + len) {
                            return Some((text(0, t0), text(t0, t0 + len), text(t0 + len, c.len())));
                        }
                    }
                }
            }
        }
    }
    None
}

/// The operand against one of py65's formats; the captured bytes.
fn match_format(format: &str, operand: &str) -> Option<Vec<u8>> {
    let (f, o) = (format.as_bytes(), operand.as_bytes());
    let (mut i, mut j) = (0, 0);
    let mut groups = Vec::new();
    while i < f.len() {
        if f[i..].starts_with(b"FF") {
            let hex = o.get(j..j + 2)?;
            if !hex.iter().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b)) {
                return None;
            }
            groups.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 2;
            j += 2;
        } else {
            if o.get(j) != Some(&f[i]) {
                return None;
            }
            i += 1;
            j += 1;
        }
    }
    (j == o.len()).then_some(groups)
}
