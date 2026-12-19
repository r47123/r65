//! r65's assembler, disassembler and address parser against py65's (tests/data/py65_asm.txt,
//! recorded by tools/py65_asm_oracle.py): every result and every error, line by line.

use r65::addressing::{AddressError, AddressParser};
use r65::assembler::{AsmError, Assembler};
use r65::disassembler::{Disassembler, MPU6502};

/// The fixture's string encoding: printable ASCII except `%` as is, the rest as %XX per
/// UTF-8 byte.
fn enc(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if (' '..='~').contains(&ch) && ch != '%' {
            out.push(ch);
        } else {
            let mut buf = [0; 4];
            for b in ch.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn address_error(e: &AddressError) -> String {
    match e {
        AddressError::NotFound(_) => format!("K:{}", enc(&e.to_string())),
        AddressError::Overflow(v) => format!("O:{v}"),
        AddressError::Width(w) => panic!("width {w} in the fixture"),
    }
}

fn number(r: Result<i128, AddressError>) -> String {
    match r {
        Ok(v) => format!("={v:x}"),
        Err(e) => address_error(&e),
    }
}

#[test]
fn assembler_disassembler_and_parser_are_py65s() {
    let data = include_str!("data/py65_asm.txt");
    let mut parser = AddressParser::new();
    let (mut checked, mut wrong) = (0, Vec::new());
    let first = data.lines().next().unwrap();
    let cases: usize = first.rsplit_once("cases ").expect("the header gives the number of cases").1.parse().unwrap();
    for (n, line) in data.lines().enumerate().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let (got, want) = match f[0] {
            "P" => {
                let labels: Vec<(String, i128)> = f[3]
                    .split(',')
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        let (name, a) = l.split_once('=').unwrap();
                        (dec(name), i128::from_str_radix(a, 16).unwrap())
                    })
                    .collect();
                let refs: Vec<(&str, i128)> = labels.iter().map(|(n, a)| (n.as_str(), *a)).collect();
                parser = AddressParser::with(f[1].parse().unwrap(), f[2].parse().unwrap(), &refs).unwrap();
                continue;
            }
            "N" => (number(parser.number(&dec(f[1]))), f[2].to_string()),
            "R" => {
                let got = match parser.range(&dec(f[1])) {
                    Ok((lo, hi)) => format!("={lo:x},{hi:x}"),
                    Err(e) => address_error(&e),
                };
                (got, f[2].to_string())
            }
            "D" => {
                let pc = u16::from_str_radix(f[1], 16).unwrap();
                let bytes: Vec<u8> = (0..3).map(|i| u8::from_str_radix(&f[2][i * 2..i * 2 + 2], 16).unwrap()).collect();
                let dis = Disassembler::with(MPU6502, parser.clone());
                let mut reads = Vec::new();
                let (len, text) = dis.instruction_at(
                    |a| {
                        reads.push(format!("{a:x}"));
                        bytes[a.wrapping_sub(pc) as usize]
                    },
                    pc,
                );
                (format!("{len}\t{}\t{}", enc(&text), reads.join(",")), format!("{}\t{}\t{}", f[3], f[4], f[5]))
            }
            "A" => {
                let pc = u32::from_str_radix(f[1], 16).unwrap();
                let asm = Assembler::with(MPU6502, parser.clone());
                let got = match asm.assemble(&dec(f[2]), pc) {
                    Ok(b) => format!("={}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
                    Err(AsmError::Syntax(s)) => format!("S:{}", enc(&s)),
                    Err(AsmError::Overflow) => "O".to_string(),
                    Err(AsmError::Address(e)) => address_error(&e),
                };
                (got, f[3].to_string())
            }
            k => panic!("line {}: unknown kind {k:?}", n + 1),
        };
        checked += 1;
        if got != want {
            wrong.push(format!("line {}: {line}\n   r65: {got}", n + 1));
        }
    }
    assert_eq!(checked, cases, "the fixture says {cases} cases");
    assert!(wrong.is_empty(), "{} of {checked} differ from py65:\n{}", wrong.len(), wrong[..wrong.len().min(25)].join("\n"));
}
