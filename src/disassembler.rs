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

/// The real chip (`Mpu::real_chip`, c64run's CPU): `MPU6502` with the undocumented opcodes,
/// named as VICE's monitor names them, so a disassembly keeps in step where py65's shows
/// `???` and steps one byte.
pub const NMOS6502: InstructionSet = InstructionSet { mnemonic: &NMOS_MNEMONIC, mode: &NMOS_MODE };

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

/// The real NMOS 6502's mnemonics: py65's, and for the opcodes py65 leaves out
/// ("???") the undocumented instructions under the names VICE's monitor gives them
/// (`monitor/asm6502.c`: JAM, NOOP, SLO, LAX, USBC …).
#[rustfmt::skip]
const NMOS_MNEMONIC: [&str; 256] = [
    "BRK", "ORA", "JAM", "SLO", "NOOP", "ORA", "ASL", "SLO", "PHP", "ORA", "ASL", "ANC", "NOOP", "ORA", "ASL", "SLO",
    "BPL", "ORA", "JAM", "SLO", "NOOP", "ORA", "ASL", "SLO", "CLC", "ORA", "NOOP", "SLO", "NOOP", "ORA", "ASL", "SLO",
    "JSR", "AND", "JAM", "RLA", "BIT", "AND", "ROL", "RLA", "PLP", "AND", "ROL", "ANC", "BIT", "AND", "ROL", "RLA",
    "BMI", "AND", "JAM", "RLA", "NOOP", "AND", "ROL", "RLA", "SEC", "AND", "NOOP", "RLA", "NOOP", "AND", "ROL", "RLA",
    "RTI", "EOR", "JAM", "SRE", "NOOP", "EOR", "LSR", "SRE", "PHA", "EOR", "LSR", "ASR", "JMP", "EOR", "LSR", "SRE",
    "BVC", "EOR", "JAM", "SRE", "NOOP", "EOR", "LSR", "SRE", "CLI", "EOR", "NOOP", "SRE", "NOOP", "EOR", "LSR", "SRE",
    "RTS", "ADC", "JAM", "RRA", "NOOP", "ADC", "ROR", "RRA", "PLA", "ADC", "ROR", "ARR", "JMP", "ADC", "ROR", "RRA",
    "BVS", "ADC", "JAM", "RRA", "NOOP", "ADC", "ROR", "RRA", "SEI", "ADC", "NOOP", "RRA", "NOOP", "ADC", "ROR", "RRA",
    "NOOP", "STA", "NOOP", "SAX", "STY", "STA", "STX", "SAX", "DEY", "NOOP", "TXA", "ANE", "STY", "STA", "STX", "SAX",
    "BCC", "STA", "JAM", "SHA", "STY", "STA", "STX", "SAX", "TYA", "STA", "TXS", "SHS", "SHY", "STA", "SHX", "SHA",
    "LDY", "LDA", "LDX", "LAX", "LDY", "LDA", "LDX", "LAX", "TAY", "LDA", "TAX", "LXA", "LDY", "LDA", "LDX", "LAX",
    "BCS", "LDA", "JAM", "LAX", "LDY", "LDA", "LDX", "LAX", "CLV", "LDA", "TSX", "LAS", "LDY", "LDA", "LDX", "LAX",
    "CPY", "CMP", "NOOP", "DCP", "CPY", "CMP", "DEC", "DCP", "INY", "CMP", "DEX", "SBX", "CPY", "CMP", "DEC", "DCP",
    "BNE", "CMP", "JAM", "DCP", "NOOP", "CMP", "DEC", "DCP", "CLD", "CMP", "NOOP", "DCP", "NOOP", "CMP", "DEC", "DCP",
    "CPX", "SBC", "NOOP", "ISB", "CPX", "SBC", "INC", "ISB", "INX", "SBC", "NOP", "USBC", "CPX", "SBC", "INC", "ISB",
    "BEQ", "SBC", "JAM", "ISB", "NOOP", "SBC", "INC", "ISB", "SED", "SBC", "NOOP", "ISB", "NOOP", "SBC", "INC", "ISB",
];

/// The addressing modes to `NMOS_MNEMONIC` (py65's mode names).
#[rustfmt::skip]
const NMOS_MODE: [&str; 256] = [
    "imp", "inx", "imp", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "acc", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
    "abs", "inx", "imp", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "acc", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
    "imp", "inx", "imp", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "acc", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
    "imp", "inx", "imp", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "acc", "imm", "ind", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
    "imm", "inx", "imm", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "imp", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpy", "zpy", "imp", "aby", "imp", "aby", "abx", "abx", "aby", "aby",
    "imm", "inx", "imm", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "imp", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpy", "zpy", "imp", "aby", "imp", "aby", "abx", "abx", "aby", "aby",
    "imm", "inx", "imm", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "imp", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
    "imm", "inx", "imm", "inx", "zpg", "zpg", "zpg", "zpg", "imp", "imm", "imp", "imm", "abs", "abs", "abs", "abs",
    "rel", "iny", "imp", "iny", "zpx", "zpx", "zpx", "zpx", "imp", "aby", "imp", "aby", "abx", "abx", "abx", "abx",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_chip_keeps_in_step_over_undocumented_opcodes() {
        let d = Disassembler::with(NMOS6502, AddressParser::new());
        let mem = [0xaf, 0x34, 0x12, 0x4c, 0x10, 0x08];
        assert_eq!(d.instruction_at(|a| mem[a as usize], 0), (3, "LAX $1234".to_string()));
        assert_eq!(d.instruction_at(|a| mem[a as usize], 3), (3, "JMP $0810".to_string()));
        // py65's own opcodes are unchanged; none is left without a name
        for op in 0..=255u8 {
            if MPU6502.mnemonic(op) != "???" {
                assert_eq!((NMOS6502.mnemonic(op), NMOS6502.mode(op)), (MPU6502.mnemonic(op), MPU6502.mode(op)));
            }
            assert_ne!(NMOS6502.mnemonic(op), "???");
            assert!(MODES.contains(&NMOS6502.mode(op)));
        }
    }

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
