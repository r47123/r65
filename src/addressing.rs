//! py65's `AddressParser` (py65/utils/addressing.py): numbers, labels and address ranges
//! as the monitor, the assembler and the disassembler read them.
//!
//! - `$1F` hexadecimal, `+31` decimal, `%11111` binary; anything else in the default
//!   radix (16 unless changed), or a label, or `label+N` / `label-N`.
//! - Numbers are read as Python's `int()` reads them: surrounding white space, a sign,
//!   `0x`/`0b`/`0o` prefixes in their own base and `_` between digits are accepted
//!   (`$0x1F` is 31, `$-1` is out of range). Only ASCII digits: Python would also take
//!   other scripts' decimal digits.
//! - Labels keep the order they were added in (a Python dict): `label_for` returns the
//!   first label with that address.
//! - Out of range (below 0 or above 2^maxwidth - 1) is `Overflow`; anything unreadable
//!   is `NotFound` ("Label not found: ..."), as py65 raises OverflowError and KeyError.
//!   `Overflow` carries the value as Python prints it: a number typed in can be wider
//!   than any Rust integer.
//! - Any radix Python's `int()` takes: 2 to 36, and 0 (`0x10`, `0o17`, `0b101` by their
//!   prefix, decimal otherwise); 1 and above 36 read nothing (py65's KeyError).
//! - Addresses are 0 to 64 bits wide (py65 allows any width; its own CPUs use 16 and 32).

use std::fmt;

/// Why a number or label could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// py65's KeyError: no such label and not a number in that radix.
    NotFound(String),
    /// py65's OverflowError: the value (in decimal, as Python prints it) is outside
    /// 0..=2^maxwidth-1.
    Overflow(String),
    /// An address width r65 does not handle (above 64 bits).
    Width(u32),
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddressError::NotFound(s) => write!(f, "Label not found: {s}"),
            AddressError::Overflow(v) => write!(f, "{v}"),
            AddressError::Width(w) => write!(f, "address width {w}: 0 to 64 bits"),
        }
    }
}

impl std::error::Error for AddressError {}

/// Python's `str.isspace()` for one character (also what `str.split()`, `str.strip()`
/// and `\s` in `re` use): Unicode white space plus the separators U+001C-U+001F.
pub(crate) fn py_isspace(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// A number read by `py_int`: an i128, or its decimal text when it is wider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PyInt {
    Small(i128),
    Big(String),
}

/// Python's `int(s, base)` (ASCII digits only); None where Python raises ValueError,
/// as for a base of 1 or above 36. `int()` strips ASCII white space and Unicode spaces,
/// not U+001C-U+001F: `char::is_whitespace` exactly.
pub(crate) fn py_int(s: &str, base: u32) -> Option<PyInt> {
    if base == 1 || base > 36 {
        return None;
    }
    let s = s.trim_matches(char::is_whitespace);
    let (neg, s) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut chars: Vec<char> = s.chars().collect();
    // a prefix in the same base (or, in base 0, any prefix) may come first, and an
    // underscore may follow it
    let prefix_base = match chars.get(..2) {
        Some(['0', 'x' | 'X']) => Some(16),
        Some(['0', 'o' | 'O']) => Some(8),
        Some(['0', 'b' | 'B']) => Some(2),
        _ => None,
    };
    let mut base = base;
    let mut after_prefix = false;
    if let Some(pb) = prefix_base
        && (base == 0 || base == pb)
    {
        chars.drain(..2);
        after_prefix = true;
        base = pb;
    }
    if base == 0 {
        // decimal; a leading zero only in a number that is all zeros
        base = 10;
        if chars.first() == Some(&'0') && chars.iter().any(|&c| c != '0' && c != '_') {
            return None;
        }
    }
    if after_prefix && chars.first() == Some(&'_') {
        chars.remove(0);
    }
    if chars.is_empty() {
        return None;
    }
    let mut digits = Vec::new();
    let mut last_underscore = true; // no underscore first (one after a prefix is gone)
    for c in chars {
        if c == '_' {
            if last_underscore {
                return None;
            }
            last_underscore = true;
            continue;
        }
        digits.push(c.to_digit(base)?);
        last_underscore = false;
    }
    if last_underscore {
        return None; // trailing underscore
    }
    // Python refuses more than 4,300 digits (`sys.int_info.default_max_str_digits`)
    // except in bases that are powers of two
    if !base.is_power_of_two() && digits.len() > PY_MAX_STR_DIGITS {
        return None;
    }
    let mut value: Option<i128> = Some(0);
    for &d in &digits {
        value = value.and_then(|v| v.checked_mul(base as i128)).and_then(|v| v.checked_add(d as i128));
    }
    Some(match value {
        Some(v) => PyInt::Small(if neg { -v } else { v }),
        // Python cannot print a number of more decimal digits than its limit either
        None if (digits.len() as f64) * (base as f64).log10() > PY_MAX_STR_DIGITS as f64 + 1.0 => {
            PyInt::Big(format!("(a number of more than {PY_MAX_STR_DIGITS} decimal digits)"))
        }
        None => PyInt::Big(format!("{}{}", if neg { "-" } else { "" }, to_decimal(&digits, base))),
    })
}

/// Python's limit on the digits of an int read or printed in a base that is not a power
/// of two.
const PY_MAX_STR_DIGITS: usize = 4300;

/// Digits in a base as decimal text, of any length.
fn to_decimal(digits: &[u32], base: u32) -> String {
    let mut limbs: Vec<u64> = vec![0]; // base 10^9, least significant first
    for &d in digits {
        let mut carry = d as u64;
        for l in limbs.iter_mut() {
            let v = *l * base as u64 + carry;
            *l = v % 1_000_000_000;
            carry = v / 1_000_000_000;
        }
        while carry > 0 {
            limbs.push(carry % 1_000_000_000);
            carry /= 1_000_000_000;
        }
    }
    let mut s = limbs.last().unwrap().to_string();
    for l in limbs.iter().rev().skip(1) {
        s.push_str(&format!("{l:09}"));
    }
    s
}

/// Reads addresses, numbers and ranges; holds the labels.
#[derive(Clone, Debug)]
pub struct AddressParser {
    /// The radix of numbers without a prefix (py65's monitor sets 2, 8, 10 or 16; any
    /// value is safe, see the module doc).
    pub radix: u32,
    maxwidth: u32,
    labels: Vec<(String, i128)>,
    /// Index into `labels` by name, and of the first label at each address.
    by_name: std::collections::HashMap<String, usize>,
    by_address: std::collections::HashMap<i128, usize>,
}

impl Default for AddressParser {
    fn default() -> Self {
        Self::new()
    }
}

impl AddressParser {
    /// 16-bit addresses, radix 16, no labels (py65's defaults).
    pub fn new() -> Self {
        AddressParser {
            radix: 16,
            maxwidth: 16,
            labels: Vec::new(),
            by_name: Default::default(),
            by_address: Default::default(),
        }
    }

    /// py65's `AddressParser(maxwidth, radix, labels)`: every label's address is checked
    /// against `maxwidth` (0 to 64).
    pub fn with(maxwidth: u32, radix: u32, labels: &[(&str, i128)]) -> Result<Self, AddressError> {
        let mut p = AddressParser::new();
        p.radix = radix;
        p.set_maxwidth(maxwidth)?;
        for &(name, address) in labels {
            let a = p.constrain(address)?;
            p.set_label(name, a as u64);
        }
        Ok(p)
    }

    /// Address width in bits.
    pub fn maxwidth(&self) -> u32 {
        self.maxwidth
    }

    /// 0 to 64 bits.
    pub fn set_maxwidth(&mut self, width: u32) -> Result<(), AddressError> {
        if width > 64 {
            return Err(AddressError::Width(width));
        }
        self.maxwidth = width;
        Ok(())
    }

    fn maxaddr(&self) -> i128 {
        (1i128 << self.maxwidth) - 1
    }

    /// The labels in the order they were added.
    pub fn labels(&self) -> impl Iterator<Item = (&str, i128)> {
        self.labels.iter().map(|(n, a)| (n.as_str(), *a))
    }

    /// Add a label, or move an existing one to a new address (it keeps its place in the
    /// order, as a Python dict entry does). Not checked against `maxwidth`.
    pub fn set_label(&mut self, name: &str, address: u64) {
        let address = address as i128;
        match self.by_name.get(name) {
            Some(&i) => {
                self.labels[i].1 = address;
                self.reindex();
            }
            None => {
                let i = self.labels.len();
                self.labels.push((name.to_string(), address));
                self.by_name.insert(name.to_string(), i);
                self.by_address.entry(address).or_insert(i);
            }
        }
    }

    /// Remove a label; false if there was none.
    pub fn remove_label(&mut self, name: &str) -> bool {
        let Some(i) = self.by_name.get(name).copied() else {
            return false;
        };
        self.labels.remove(i);
        self.reindex();
        true
    }

    fn reindex(&mut self) {
        self.by_name.clear();
        self.by_address.clear();
        for (i, (n, a)) in self.labels.iter().enumerate() {
            self.by_name.insert(n.clone(), i);
            self.by_address.entry(*a).or_insert(i);
        }
    }

    /// The address of a label.
    pub fn address_for(&self, label: &str) -> Option<i128> {
        self.by_name.get(label).map(|&i| self.labels[i].1)
    }

    /// The first label (in the order added) at an address.
    pub fn label_for(&self, address: i128) -> Option<&str> {
        self.by_address.get(&address).map(|&i| self.labels[i].0.as_str())
    }

    /// A label or number as an address (py65's `number`).
    pub fn number(&self, num: &str) -> Result<i128, AddressError> {
        let not_found = || AddressError::NotFound(num.to_string());
        let read = |s: &str, base: u32| match py_int(s, base).ok_or_else(not_found)? {
            PyInt::Small(v) => self.constrain(v),
            PyInt::Big(text) => Err(AddressError::Overflow(text)),
        };
        if let Some(rest) = num.strip_prefix('$') {
            return read(rest, 16);
        }
        if let Some(rest) = num.strip_prefix('+') {
            return read(rest, 10);
        }
        if let Some(rest) = num.strip_prefix('%') {
            return read(rest, 2);
        }
        if let Some(a) = self.address_for(num) {
            return Ok(a);
        }
        if let Some((label, sign, offset)) = label_offset(num) {
            let Some(base) = self.address_for(label) else {
                return Err(AddressError::NotFound(label.to_string()));
            };
            // both below 2^64: the sum is exact
            let offset = self.number(offset)?;
            let address = if sign == '+' { base + offset } else { base - offset };
            return self.constrain(address);
        }
        read(num, self.radix)
    }

    /// `START:END`, `START,END` (any run of `:` and `,`) or a single address, as
    /// (low, high) (py65's `range`).
    pub fn range(&self, addresses: &str) -> Result<(i128, i128), AddressError> {
        let (start, end) = match split_range(addresses) {
            Some((a, b)) => (self.number(a)?, self.number(b)?),
            None => {
                let a = self.number(addresses)?;
                (a, a)
            }
        };
        Ok(if start > end { (end, start) } else { (start, end) })
    }

    fn constrain(&self, address: i128) -> Result<i128, AddressError> {
        if address < 0 || address > self.maxaddr() {
            Err(AddressError::Overflow(address.to_string()))
        } else {
            Ok(address)
        }
    }
}

/// `^([^\s+-]+)\s*([+\-])\s*([$+%]?\d+)$` (ASCII digits; `$` also matches before one
/// final newline).
fn label_offset(s: &str) -> Option<(&str, char, &str)> {
    // the label runs up to the first white space or sign; a shorter one would be followed
    // by something else
    let label_end = s.find(|c: char| py_isspace(c) || c == '+' || c == '-')?;
    if label_end == 0 {
        return None;
    }
    let rest = s[label_end..].trim_start_matches(py_isspace);
    let sign = rest.chars().next().filter(|&c| c == '+' || c == '-')?;
    let offset = rest[1..].trim_start_matches(py_isspace);
    let offset = offset.strip_suffix('\n').unwrap_or(offset);
    let digits = offset.strip_prefix(['$', '+', '%']).unwrap_or(offset);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((&s[..label_end], sign, offset))
}

/// `^([^:,]+)\s*[:,]+\s*([^:,]+)$`, as Python's backtracking matches it.
fn split_range(s: &str) -> Option<(&str, &str)> {
    let sep = s.find([':', ','])?;
    if sep == 0 {
        return None;
    }
    let after = &s[sep..];
    let run = after.len() - after.trim_start_matches([':', ',']).len();
    let rest = &after[run..];
    if rest.is_empty() || rest.contains([':', ',']) {
        return None;
    }
    // \s* takes the white space, but leaves at least one character for the second group
    let trimmed = rest.trim_start_matches(py_isspace);
    let second = if trimmed.is_empty() {
        let last = rest.char_indices().last().map(|(i, _)| i).unwrap_or(0);
        &rest[last..]
    } else {
        trimmed
    };
    Some((&s[..sep], second))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_int() {
        let small = |v| Some(PyInt::Small(v));
        assert_eq!(py_int("1f", 16), small(31));
        assert_eq!(py_int(" 0x1F ", 16), small(31));
        assert_eq!(py_int("0x_1f", 16), small(31));
        assert_eq!(py_int("1_0", 10), small(10));
        assert_eq!(py_int("-5", 10), small(-5));
        assert_eq!(py_int("0010", 10), small(10));
        for bad in ["", "_1", "1_", "1__0", "0x", "0x__1", "x", "+", "1 0"] {
            assert_eq!(py_int(bad, 16), None, "{bad:?}");
        }
        assert_eq!(py_int("0b1", 16), small(0xb1));
        assert_eq!(py_int("0b101", 2), small(5));
        assert_eq!(py_int("0x10", 10), None);
        assert_eq!(py_int("0x10", 0), small(16));
        assert_eq!(py_int("0o17", 0), small(15));
        assert_eq!(py_int("10", 0), small(10));
        assert_eq!(py_int("0_0", 0), small(0));
        assert_eq!(py_int("010", 0), None);
        assert_eq!(py_int("10", 1), None);
        assert_eq!(py_int("10", 37), None);
        assert_eq!(py_int("zz", 36), small(35 * 36 + 35));
        assert_eq!(py_int("\u{1c}10", 16), None);
        assert_eq!(py_int("\u{a0}10", 16), small(16));
        let mut p = AddressParser::new();
        assert_eq!(p.set_maxwidth(65), Err(AddressError::Width(65)));
        p.set_maxwidth(64).unwrap();
        assert_eq!(p.number("$ffffffffffffffff"), Ok(u64::MAX as i128));
        assert_eq!(p.number("$10000000000000000"), Err(AddressError::Overflow("18446744073709551616".into())));
        p.set_label("top", u64::MAX);
        assert_eq!(p.number("top+1"), Err(AddressError::Overflow("18446744073709551616".into())));
        assert_eq!(p.number("top-$10"), Ok(u64::MAX as i128 - 16));
        assert_eq!(py_int("-123456789012345678901234567890123456789", 16), Some(PyInt::Big("-6495562831695638750381182724034531561381914505".into())));
    }

    #[test]
    fn long_inputs_stay_linear_and_follow_pythons_digit_limit() {
        let mut p = AddressParser::new();
        for i in 0..40_000 {
            p.set_label(&format!("l{i:05}"), i);
        }
        assert_eq!(p.address_for("l39999"), Some(39_999));
        assert_eq!(p.label_for(7), Some("l00007"));
        p.set_label("l00007", 9);
        assert_eq!(p.label_for(7), None);
        assert_eq!(p.label_for(9), Some("l00007"), "the first label in the order added");
        assert!(p.remove_label("l00007"));
        assert_eq!(p.label_for(9), Some("l00009"));
        // 4,300 decimal digits are read, 4,301 are not (powers of two have no limit)
        assert_eq!(py_int(&"0".repeat(4300), 10), Some(PyInt::Small(0)));
        assert_eq!(py_int(&"0".repeat(4301), 10), None);
        assert!(matches!(py_int(&"f".repeat(40_000), 16), Some(PyInt::Big(_))));
        let a = crate::assembler::Assembler::new();
        assert!(a.assemble(&format!("LDA {},Z", "x".repeat(40_000)), 0).is_err());
    }
}
