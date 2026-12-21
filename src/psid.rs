//! PSID/RSID tunes (`.sid` files), started the way VICE's vsid starts them.
//!
//! Derived from VICE 3.10's `src/c64/psid.c` and `psiddrv.a65` (the PSID player by Dag Lem),
//! GPL-2.0-or-later: the header rules, where the driver goes, and the driver itself,
//! transcribed instruction by instruction. vsid writes the driver, the tune and a "CBM80"
//! cartridge signature into RAM at power-on; the KERNAL's reset finds the signature and
//! jumps into the driver, which silences the interrupts, sets CIA 1's timer to 60 Hz and
//! the raster interrupt to line 0, calls INIT with the song number, and then PLAY from
//! the raster (VBI) or timer (CIA) interrupt, as the header's speed bit for that song says.
//!
//! vsid runs this on VICE's older x64 CPU core; r65 runs it on its x64sc-exact machine, so
//! the tune plays as on x64sc, not cycle for cycle as in vsid.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use crate::sid::Model;

/// A parsed `.sid` file.
#[derive(Debug, Clone)]
pub struct Psid {
    /// "RSID": needs a real C64 environment (the driver still starts it).
    pub rsid: bool,
    pub version: u16,
    pub load: u16,
    pub init: u16,
    /// 0: the tune installs its own interrupt.
    pub play: u16,
    pub songs: u16,
    pub start_song: u16,
    /// Bit n set: song n+1 is played from CIA 1's timer, else from the raster interrupt.
    pub speed: u32,
    pub flags: u16,
    /// Where the driver goes (page), and how many free pages there are.
    pub start_page: u8,
    pub max_pages: u8,
    pub name: String,
    pub author: String,
    pub released: String,
    pub data: Vec<u8>,
}

fn word(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end].iter().map(|&c| if (32..127).contains(&c) { c as char } else { '?' }).collect()
}

impl Psid {
    /// Parse a `.sid` file as vsid does (`psid_load_file`): the header is 0x76 bytes
    /// (version 1) or 0x7c (2-4) and the data follows it (the header's data offset is not
    /// used, as in vsid). Refused: MUS files, BASIC RSIDs, tunes for two or three SIDs
    /// (r65 has one), the 0x4e multi-SID extension.
    pub fn parse(f: &[u8]) -> Result<Psid, String> {
        if f.len() < 6 || !(f.starts_with(b"PSID") || f.starts_with(b"RSID")) {
            return Err("not a PSID/RSID file".into());
        }
        let rsid = f[0] == b'R';
        let version = word(f, 4);
        if !(1..=4).contains(&version) {
            return Err(format!("PSID version {version:#x} is not supported (1-4)"));
        }
        let offset = if version == 1 { 0x76 } else { 0x7c };
        if f.len() < offset {
            return Err(format!("the header is cut short ({} of {offset:#x} bytes)", f.len()));
        }
        let (flags, start_page, max_pages, reserved) =
            if version >= 2 { (word(f, 0x76), f[0x78], f[0x79], word(f, 0x7a)) } else { (0, 0, 0, 0) };
        if flags & 1 != 0 {
            return Err("a Compute! Sidplayer MUS tune (flag bit 0): not supported".into());
        }
        if rsid && flags & 2 != 0 {
            return Err("an RSID tune that runs from BASIC (flag bit 1): not supported".into());
        }
        // a second and third SID as vsid takes them (psid.c): an address in $D420-$D7FF
        // or $DE00 on, bit 4 clear; other values are ignored
        let extra = |loc: u16| ((0xd420..0xd800).contains(&loc) || loc >= 0xde00) && loc & 0x10 == 0;
        let (sid2, sid3) = (0xd000 | ((reserved >> 4) & 0x0ff0), 0xd000 | ((reserved << 4) & 0x0ff0));
        if version >= 3 && (extra(sid2) || (sid3 != 0xd000 && extra(sid3))) {
            return Err("a tune for two or three SIDs: r65 has one".into());
        }
        let mut load = word(f, 8);
        let mut data = &f[offset..];
        if load == 0 {
            if data.len() < 2 {
                return Err("no load address in the data".into());
            }
            load = u16::from_le_bytes([data[0], data[1]]);
            data = &data[2..];
        }
        if data.is_empty() || data.len() > 0x10000 - load as usize {
            return Err(format!("{} bytes of data do not fit at ${load:04x}", data.len()));
        }
        let mut init = word(f, 0x0a);
        if init == 0 {
            init = load;
        }
        let songs = word(f, 0x0e);
        let mut start_song = word(f, 0x10);
        if start_song < 1 || start_song > songs {
            start_song = 1;
        }
        let speed = (word(f, 0x12) as u32) << 16 | word(f, 0x14) as u32;
        let mut p = Psid {
            rsid,
            version,
            load,
            init,
            play: word(f, 0x0c),
            songs,
            start_song,
            speed,
            flags,
            start_page,
            max_pages,
            name: text(&f[0x16..0x36]),
            author: text(&f[0x36..0x56]),
            released: text(&f[0x56..0x76]),
            data: data.to_vec(),
        };
        p.place_driver()?;
        Ok(p)
    }

    /// The last byte of the tune.
    pub fn load_end(&self) -> u16 {
        (self.load as usize + self.data.len() - 1) as u16
    }

    /// With start page 0 the driver goes into the largest free range of pages, outside
    /// zero page to $03xx, $A000-$BFFF, $D000-$FFFF and the tune (`psid_load_file`).
    fn place_driver(&mut self) -> Result<(), String> {
        if self.start_page == 0 {
            let used = [(0x00, 0x03), (0xa0, 0xbf), (0xd0, 0xff), (self.load >> 8, self.load_end() >> 8)];
            let mut pages = [false; 256];
            for (a, b) in used {
                for p in a..=b {
                    pages[p as usize] = true;
                }
            }
            self.max_pages = 0;
            let mut last = 0usize;
            for (page, &u) in pages.iter().enumerate() {
                if !u {
                    continue;
                }
                let n = page - last;
                if n > self.max_pages as usize {
                    self.start_page = last as u8;
                    self.max_pages = n as u8;
                }
                last = page + 1;
            }
            if self.max_pages == 0 {
                self.start_page = 0xff;
            }
        }
        if self.start_page == 0xff || self.max_pages < 2 {
            return Err("no free memory for the driver (start page $ff or fewer than 2 pages)".into());
        }
        Ok(())
    }

    /// The SID the header asks for (bits 4-5 of the flags; vsid switches to it).
    pub fn model(&self) -> Option<Model> {
        match (self.flags >> 4) & 3 {
            1 => Some(Model::Mos6581),
            2 => Some(Model::Mos8580),
            _ => None,
        }
    }

    /// The header asks for NTSC (r65 is a PAL C64 only).
    pub fn ntsc(&self) -> bool {
        (self.flags >> 2) & 3 == 2
    }

    /// Song n (1-based) is played from CIA 1's timer.
    pub fn cia_speed(&self, song: u16) -> bool {
        let bit = (song.clamp(1, 32) - 1) as u32;
        self.speed & (1 << bit) != 0
    }

    pub fn driver_address(&self) -> u16 {
        (self.start_page as u16) << 8
    }

    /// Write driver, tune and CBM80 signature into RAM at power-on, as vsid's reset does
    /// (`psid_init_driver`, then `psid_init_tune`). `song` 0 = the header's start song.
    /// Returns the song that plays: the driver keeps the song count in a byte, so a tune
    /// of 256 songs (or 0) plays song 1 whatever is asked, as in vsid.
    pub fn install(&self, ram: &mut [u8; 0x10000], song: u16) -> u16 {
        // psid_init_driver
        ram[..0x800].fill(0);
        let base = self.driver_address();
        let driver = driver(base);
        ram[base as usize..base as usize + driver.len()].copy_from_slice(&driver);
        let load = self.load as usize;
        ram[load..load + self.data.len()].copy_from_slice(&self.data);
        let le = |v: u16| v.to_le_bytes();
        let params: Vec<u8> = [0, self.songs as u8]
            .into_iter()
            .chain(le(self.load))
            .chain(le(self.init))
            .chain(le(self.play))
            .chain(self.speed.to_le_bytes())
            .chain([1]) // PAL
            .chain(le(self.load_end()))
            .collect();
        let at = base as usize + 3 + 9 + 9;
        ram[at..at + params.len()].copy_from_slice(&params);
        // psid_init_tune
        let song = if song == 0 || song > self.songs { self.start_song } else { song };
        let mut cbm80 = [0, 0, 0, 0, 0xc3, 0xc2, 0xcd, 0x38, 0x30];
        cbm80[..2].copy_from_slice(&le(base + 9));
        let backup = base as usize + 3 + 9;
        for (i, b) in cbm80.into_iter().enumerate() {
            ram[backup + i] = ram[0x8000 + i];
            ram[0x8000 + i] = b;
        }
        ram[backup + 9] = song as u8;
        ram[780..783].fill((song - 1) as u8);
        ram[0x2a6] = 1; // PAL
        // the driver: LDY playnum; DEY; CPY playmax; BCC set; LDY #0
        if (song as u8).wrapping_sub(1) < self.songs as u8 { song } else { 1 }
    }
}

/// A two-pass emitter for the driver: labels, absolute and relative references.
struct Asm {
    base: u16,
    code: Vec<u8>,
    labels: Vec<(&'static str, u16)>,
    fixups: Vec<(usize, &'static str, bool)>, // (position, label, relative)
}

impl Asm {
    fn l(&mut self, name: &'static str) {
        self.labels.push((name, self.base + self.code.len() as u16));
    }
    fn b(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    /// An instruction with an absolute address (a label).
    fn abs(&mut self, op: u8, label: &'static str) {
        self.code.push(op);
        self.fixups.push((self.code.len(), label, false));
        self.code.extend_from_slice(&[0, 0]);
    }
    /// A branch to a label.
    fn br(&mut self, op: u8, label: &'static str) {
        self.code.push(op);
        self.fixups.push((self.code.len(), label, true));
        self.code.push(0);
    }
    fn word_of(&mut self, label: &'static str) {
        self.fixups.push((self.code.len(), label, false));
        self.code.extend_from_slice(&[0, 0]);
    }
    fn finish(mut self) -> Vec<u8> {
        for &(at, name, rel) in &self.fixups {
            let target = self.labels.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no label {name}")).1;
            if rel {
                let from = self.base as i32 + at as i32 + 1;
                let d = target as i32 - from;
                assert!((-128..128).contains(&d), "branch to {name} too far");
                self.code[at] = d as i8 as u8;
            } else {
                self.code[at..at + 2].copy_from_slice(&target.to_le_bytes());
            }
        }
        self.code
    }
}

/// VICE's PSID driver (`psiddrv.a65`) assembled for `base` (a page start).
pub fn driver(base: u16) -> Vec<u8> {
    let mut a = Asm { base, code: Vec::new(), labels: Vec::new(), fixups: Vec::new() };
    // labels that point inside the parameter block, by offset
    const PLAYVEC_HI: &str = "playvec+1";
    const LOADVEC_HI: &str = "loadvec+1";
    const INITVEC_HI: &str = "initvec+1";
    const LOADEND_HI: &str = "loadend+1";
    a.b(&[0; 9]); // space for the CBM80 signature
    a.l("start");
    a.abs(0x4c, "cold"); // jmp cold
    a.l("cbm80");
    a.b(&[0; 9]); // backup of $8000-$8008
    a.l("playnum");
    a.b(&[0]);
    a.l("playmax");
    a.b(&[0]);
    a.l("loadvec");
    a.b(&[0]);
    a.l(LOADVEC_HI);
    a.b(&[0]);
    a.l("initvec");
    a.b(&[0]);
    a.l(INITVEC_HI);
    a.b(&[0]);
    a.l("playvec");
    a.b(&[0]);
    a.l(PLAYVEC_HI);
    a.b(&[0]);
    a.l("speed");
    a.b(&[0; 4]);
    a.l("palflag");
    a.b(&[0]);
    a.l("loadend");
    a.b(&[0]);
    a.l(LOADEND_HI);
    a.b(&[0]);
    a.l("iomap");
    a.b(&[0]);
    a.l("irqusr");
    a.word_of("irqjob");
    a.word_of("irqexit"); // brkusr
    a.word_of("nmijob"); // nmiusr

    // cold start: interrupts off
    a.l("cold");
    a.b(&[0xa9, 0x00, 0x8d, 0x1a, 0xd0]); // lda #0; sta $d01a
    a.b(&[0xad, 0x19, 0xd0, 0x8d, 0x19, 0xd0]); // lda $d019; sta $d019
    a.b(&[0xa9, 0x7f, 0x8d, 0x0d, 0xdc, 0x8d, 0x0d, 0xdd]); // lda #$7f; sta $dc0d; sta $dd0d
    a.b(&[0xad, 0x0d, 0xdc, 0xad, 0x0d, 0xdd]); // lda $dc0d; lda $dd0d
    // restore CBM80
    a.b(&[0xa2, 0x08]); // ldx #8
    a.l("store80");
    a.abs(0xbd, "cbm80"); // lda cbm80,x
    a.b(&[0x9d, 0x00, 0x80, 0xca]); // sta $8000,x; dex
    a.br(0x10, "store80"); // bpl
    // interrupt vectors, unless the tune covers them
    a.abs(0xad, LOADVEC_HI);
    a.b(&[0xc9, 0x03]); // cmp #3
    a.br(0x90, "vicras"); // bcc
    a.br(0xd0, "initirq"); // bne
    a.abs(0xad, "loadvec");
    a.b(&[0xc9, 0x1a]); // cmp #$1a
    a.br(0x90, "vicras");
    a.l("initirq");
    a.b(&[0xa2, 0x05]); // ldx #5
    a.l("store03");
    a.abs(0xbd, "irqusr"); // lda irqusr,x
    a.b(&[0x9d, 0x14, 0x03, 0xca]); // sta $0314,x; dex
    a.br(0x10, "store03");
    // raster line 0
    a.l("vicras");
    a.b(&[0xa9, 0x1b, 0xa2, 0x00, 0x8d, 0x11, 0xd0, 0x8e, 0x12, 0xd0]);
    // CIA 1 timer A to 60 Hz
    a.abs(0xad, "palflag");
    a.br(0xf0, "ntsc");
    a.b(&[0xa9, 0x25, 0xa2, 0x40]); // pal: lda #$25; ldx #$40
    a.br(0xd0, "timer");
    a.l("ntsc");
    a.b(&[0xa9, 0x95, 0xa2, 0x42]);
    a.l("timer");
    a.b(&[0x8d, 0x04, 0xdc, 0x8e, 0x05, 0xdc]); // sta $dc04; stx $dc05
    a.b(&[0xa9, 0x0f, 0x8d, 0x18, 0xd4]); // volume 15
    // song number
    a.abs(0xac, "playnum"); // ldy
    a.b(&[0x88]); // dey
    a.abs(0xcc, "playmax"); // cpy
    a.br(0x90, "songset");
    a.b(&[0xa0, 0x00]);
    a.l("songset");
    a.b(&[0x98, 0x48]); // tya; pha
    // no PLAY: the tune sets up its interrupt (CIA 1 running)
    a.abs(0xad, PLAYVEC_HI);
    a.br(0xf0, "ciainit");
    a.abs(0xae, PLAYVEC_HI); // ldx
    a.abs(0x20, "getmap");
    a.abs(0x8d, "iomap");
    // the speed bit for this song
    a.b(&[0xc0, 0x20]); // cpy #32
    a.br(0x90, "shftset");
    a.b(&[0xa0, 0x1f]);
    a.l("shftset");
    a.b(&[0xa9, 0x00, 0xaa, 0x38]); // lda #0; tax; sec
    a.l("shift");
    a.b(&[0x2a]); // rol
    a.br(0x90, "nxtshft");
    a.b(&[0x2a, 0xe8]); // rol; inx
    a.l("nxtshft");
    a.b(&[0x88]); // dey
    a.br(0x10, "shift");
    a.abs(0x3d, "speed"); // and speed,x
    a.br(0xd0, "ciainit");
    // raster interrupt
    a.b(&[0xa9, 0x81, 0x8d, 0x1a, 0xd0]);
    a.br(0xd0, "doinit");
    // CIA 1 timer A interrupt
    a.l("ciainit");
    a.b(&[0xa9, 0x81, 0xa2, 0x01, 0x8d, 0x0d, 0xdc, 0x8e, 0x0e, 0xdc]);
    // memory map, INIT
    a.l("doinit");
    a.b(&[0xa9, 0x2f, 0x85, 0x00]); // lda #$2f; sta $00
    a.abs(0xad, INITVEC_HI);
    a.abs(0xae, LOADEND_HI);
    a.abs(0x20, "getmap");
    a.b(&[0x85, 0x01, 0x68, 0xaa, 0xa8]); // sta $01; pla; tax; tay
    a.abs(0x20, "init");
    a.abs(0xad, PLAYVEC_HI);
    a.br(0xf0, "run");
    a.b(&[0xa9, 0x36, 0x85, 0x01]);
    a.l("run");
    a.b(&[0x58]); // cli
    a.l("idle");
    a.abs(0x4c, "idle");
    a.l("init");
    a.abs(0x6c, "initvec"); // jmp (initvec)
    a.l("play");
    a.abs(0x6c, "playvec");
    // the $01 value that reaches an address
    a.l("getmap");
    a.b(&[0xc9, 0xe0]);
    a.br(0x90, "kern_on");
    a.b(&[0xa9, 0x35, 0x60]);
    a.l("kern_on");
    a.b(&[0xc9, 0xd0]);
    a.br(0x90, "io_on");
    a.b(&[0xa9, 0x34, 0x60]);
    a.l("io_on");
    a.b(&[0xe0, 0xa0]); // cpx #$a0
    a.br(0x90, "bas_on");
    a.b(&[0xa9, 0x36, 0x60]);
    a.l("bas_on");
    a.b(&[0xa9, 0x37, 0x60]);
    // IRQ handler
    a.l("irqjob");
    a.abs(0xad, PLAYVEC_HI);
    a.br(0xf0, "noplay");
    a.abs(0xad, "iomap");
    a.b(&[0x85, 0x01]);
    a.abs(0x20, "play");
    a.b(&[0xa9, 0x36, 0x85, 0x01]);
    a.l("noplay");
    a.b(&[0xad, 0x19, 0xd0, 0x8d, 0x19, 0xd0, 0xad, 0x0d, 0xdc]);
    a.l("irqexit");
    a.b(&[0x68, 0xa8, 0x68, 0xaa, 0x68, 0x40]); // pla; tay; pla; tax; pla; rti
    a.l("nmijob");
    a.b(&[0x2c, 0x0d, 0xdd, 0x40]); // bit $dd0d; rti
    a.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(load: u16, init: u16, play: u16, songs: u16, speed: u32, flags: u16) -> Vec<u8> {
        let mut h = vec![0u8; 0x7c];
        h[..4].copy_from_slice(b"PSID");
        h[4..6].copy_from_slice(&2u16.to_be_bytes());
        h[6..8].copy_from_slice(&0x7cu16.to_be_bytes());
        h[8..10].copy_from_slice(&load.to_be_bytes());
        h[10..12].copy_from_slice(&init.to_be_bytes());
        h[12..14].copy_from_slice(&play.to_be_bytes());
        h[14..16].copy_from_slice(&songs.to_be_bytes());
        h[16..18].copy_from_slice(&1u16.to_be_bytes());
        h[18..22].copy_from_slice(&speed.to_be_bytes());
        h[0x16..0x1a].copy_from_slice(b"Test");
        h[0x76..0x78].copy_from_slice(&flags.to_be_bytes());
        h
    }

    #[test]
    fn the_driver_goes_into_the_largest_free_range() {
        let mut f = header(0x1000, 0x1000, 0x1003, 3, 0, 0x10);
        f.extend(vec![0x60; 0x0800]); // $1000-$17ff
        let p = Psid::parse(&f).unwrap();
        // free: $04-$0f (12 pages) and $18-$9f (136) and $c0-$cf (16)
        assert_eq!((p.start_page, p.max_pages), (0x18, 0x88));
        assert_eq!(p.model(), Some(Model::Mos6581));
        assert_eq!(p.name, "Test");
    }

    #[test]
    fn the_driver_is_vices_and_fits_in_its_pages() {
        let d = driver(0x1800);
        assert!(d.len() <= 0x200, "{} bytes", d.len());
        assert_eq!(&d[9..12], &[0x4c, 43, 0x18], "start: jmp cold, cold at offset 43");
        // the IRQ vectors in the parameter block point into the driver
        let irq = u16::from_le_bytes([d[37], d[38]]) as usize - 0x1800;
        assert_eq!(&d[irq..irq + 3], &[0xad, 28, 0x18], "irqjob: lda playvec+1");
        let nmi = u16::from_le_bytes([d[41], d[42]]) as usize - 0x1800;
        assert_eq!(&d[nmi..], &[0x2c, 0x0d, 0xdd, 0x40]);
    }

    #[test]
    fn install_writes_the_parameters_and_the_cbm80_signature() {
        let mut f = header(0, 0, 0x1003, 3, 0b10, 0);
        f.extend([0x00, 0x10]);
        f.extend(vec![0x60; 16]);
        let p = Psid::parse(&f).unwrap();
        assert_eq!((p.load, p.init), (0x1000, 0x1000));
        let mut ram = Box::new([0x55u8; 0x10000]);
        assert_eq!(p.install(&mut ram, 2), 2);
        let b = p.driver_address() as usize;
        assert_eq!(&ram[0x8000..0x8009], &[(b + 9) as u8, ((b + 9) >> 8) as u8, 0, 0, 0xc3, 0xc2, 0xcd, 0x38, 0x30]);
        assert_eq!(&ram[b + 12..b + 21], &[0x55; 9], "what was at $8000");
        assert_eq!(ram[b + 21], 2, "playnum");
        assert_eq!(ram[b + 22], 3, "playmax");
        assert_eq!(&ram[b + 27..b + 29], &[0x03, 0x10], "play");
        assert_eq!(ram[b + 29], 0b10, "speed, lowest byte first");
        assert_eq!(&ram[780..783], &[1, 1, 1]);
        assert!(p.cia_speed(2) && !p.cia_speed(1));
        assert_eq!(ram[0x7ff], 0, "low memory cleared");
    }

    #[test]
    fn refused_tunes() {
        let mut two = header(0x1000, 0x1000, 0x1003, 1, 0, 0);
        two[4..6].copy_from_slice(&3u16.to_be_bytes());
        two[0x7a] = 0x42; // a second SID at $d420
        two.extend([0x60]);
        assert!(Psid::parse(&two).unwrap_err().contains("two or three SIDs"));
        // vsid's address checks: $0042 is a third SID at $D420, $4300 an invalid second
        // one ($D430, bit 4 set) that vsid ignores
        two[0x7a..0x7c].copy_from_slice(&[0x00, 0x42]);
        assert!(Psid::parse(&two).unwrap_err().contains("two or three SIDs"));
        two[0x7a..0x7c].copy_from_slice(&[0x43, 0x00]);
        assert!(Psid::parse(&two).is_ok());
        assert!(Psid::parse(b"PRG").is_err());
        // a version 2 header cut short
        let mut cut = header(0x1000, 0x1000, 0x1003, 1, 0, 0);
        cut.truncate(0x77);
        assert!(Psid::parse(&cut).unwrap_err().contains("cut short"));
    }

    #[test]
    fn the_data_follows_the_header_whatever_its_offset_says() {
        // vsid reads the data right after the 0x7c bytes of a version 2 header
        let mut f = header(0, 0x1000, 0x1003, 1, 0, 0);
        f[6..8].copy_from_slice(&0x7eu16.to_be_bytes());
        f.extend([0x00, 0x10, 0xea, 0x60]);
        let p = Psid::parse(&f).unwrap();
        assert_eq!((p.load, p.data.as_slice()), (0x1000, &[0xea, 0x60][..]));
    }

    #[test]
    fn a_tune_of_256_songs_plays_song_one_as_in_vsid() {
        let mut f = header(0x1000, 0x1000, 0x1003, 256, 0, 0);
        f.extend([0x60]);
        let p = Psid::parse(&f).unwrap();
        let mut ram = [0u8; 0x10000];
        assert_eq!(p.install(&mut ram, 42), 1);
        let mut f = header(0x1000, 0x1000, 0x1003, 255, 0, 0);
        f.extend([0x60]);
        assert_eq!(Psid::parse(&f).unwrap().install(&mut ram, 42), 42);
    }
}
