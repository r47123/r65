//! py65's disassembler (py65/disassembler.py): one instruction as text, with labels.
//!
//! The text is py65's to the character: upper-case mnemonics, lower-case hex
//! (`LDA $c000,X`, `LDA #$0a`), `???` for opcodes py65 does not implement, and a label
//! in place of an address where the `AddressParser` has one. Only the bytes the
//! instruction has are read, in py65's order (opcode, then operand low and high), so a
//! reader with side effects sees what py65's would. Operand bytes beyond $FFFF wrap to
//! $0000 (py65 raises IndexError there).

use crate::addressing::AddressParser;
use crate::tables;

/// py65's addressing-mode names: the ones its disassembler and assembler know.
pub const MODES: [&str; 15] =
    ["acc", "abs", "abx", "aby", "imm", "imp", "ind", "iny", "inx", "iax", "rel", "zpi", "zpg", "zpx", "zpy"];

/// An instruction set: mnemonic and py65 addressing-mode name per opcode. Every mode is
/// one of `MODES` (checked by `new`), so disassembling never meets an unknown one
/// (py65 raises NotImplementedError there).
#[derive(Clone, Copy, Debug)]
pub struct InstructionSet {
    mnemonic: &'static [&'static str; 256],
    mode: &'static [&'static str; 256],
}

/// py65's NMOS 6502 (`py65.devices.mpu6502`).
pub const MPU6502: InstructionSet = InstructionSet { mnemonic: &tables::MNEMONIC, mode: &tables::MODE };

impl InstructionSet {
    /// An instruction set of your own; Err names the first opcode with an unknown mode.
    pub fn new(mnemonic: &'static [&'static str; 256], mode: &'static [&'static str; 256]) -> Result<Self, String> {
        match mode.iter().position(|m| !MODES.contains(m)) {
            Some(op) => Err(format!("opcode ${op:02x}: addressing mode {:?}", mode[op])),
            None => Ok(InstructionSet { mnemonic, mode }),
        }
    }

    pub fn mnemonic(&self, op: u8) -> &'static str {
        self.mnemonic[op as usize]
    }

    pub fn mode(&self, op: u8) -> &'static str {
        self.mode[op as usize]
    }

    /// The first opcode with this mnemonic and mode (py65's `disassemble.index`).
    pub fn opcode(&self, mnemonic: &str, mode: &str) -> Option<u8> {
        (0..256).find(|&i| self.mnemonic[i] == mnemonic && self.mode[i] == mode).map(|i| i as u8)
    }
}

pub struct Disassembler {
    pub set: InstructionSet,
    pub labels: AddressParser,
}

impl Default for Disassembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Disassembler {
    /// The 6502, no labels.
    pub fn new() -> Self {
        Disassembler { set: MPU6502, labels: AddressParser::new() }
    }

    pub fn with(set: InstructionSet, labels: AddressParser) -> Self {
        Disassembler { set, labels }
    }

    /// The instruction at `pc`: (length in bytes, text). `mem` reads one byte; it is
    /// called for the opcode and then only for the operand bytes the mode has.
    pub fn instruction_at(&self, mut mem: impl FnMut(u16) -> u8, pc: u16) -> (u16, String) {
        let op = mem(pc);
        let name = self.set.mnemonic(op);
        let mode = self.set.mode(op);
        let (len, operand) = match mode {
            "acc" => (1, " A".to_string()),
            "imp" => (1, String::new()),
            "abs" | "abx" | "aby" | "ind" | "iax" => {
                let lo = mem(pc.wrapping_add(1));
                let hi = mem(pc.wrapping_add(2));
                let a = self.label_or(u16::from_le_bytes([lo, hi]) as i128, 4);
                let text = match mode {
                    "abs" => format!(" {a}"),
                    "abx" => format!(" {a},X"),
                    "aby" => format!(" {a},Y"),
                    "ind" => format!(" ({a})"),
                    _ => format!(" ({a},X)"),
                };
                (3, text)
            }
            _ => {
                let byte = mem(pc.wrapping_add(1));
                let zp = || self.label_or(byte as i128, 2);
                let text = match mode {
                    "imm" => format!(" #${byte:02x}"),
                    "iny" => format!(" ({}),Y", zp()),
                    "inx" => format!(" ({},X)", zp()),
                    "zpi" => format!(" ({})", zp()),
                    "zpg" => format!(" {}", zp()),
                    "zpx" => format!(" {},X", zp()),
                    "zpy" => format!(" {},Y", zp()),
                    // rel: `InstructionSet::new` lets no other mode in
                    _ => {
                        let target = pc.wrapping_add(2).wrapping_add(byte as i8 as u16);
                        format!(" {}", self.label_or(target as i128, 4))
                    }
                };
                (2, text)
            }
        };
        (len, format!("{name}{operand}"))
    }

    /// The label at an address, or `$` and the address in `digits` lower-case hex digits.
    fn label_or(&self, address: i128, digits: usize) -> String {
        match self.labels.label_for(address) {
            Some(l) => l.to_string(),
            None => format!("${address:0digits$x}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_of_your_own_are_checked() {
        static MN: [&str; 256] = ["NOP"; 256];
        static GOOD: [&str; 256] = ["imp"; 256];
        assert!(InstructionSet::new(&MN, &GOOD).is_ok());
        let mut bad = ["imp"; 256];
        bad[0x42] = "xyz";
        let bad: &'static [&str; 256] = Box::leak(Box::new(bad));
        assert_eq!(InstructionSet::new(&MN, bad).unwrap_err(), "opcode $42: addressing mode \"xyz\"");
    }
}
