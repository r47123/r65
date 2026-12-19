# reSID's combined-waveform samples

`wave6581_*.dat` and `wave8580_*.dat` are the output of real 6581 and 8580 chips for the
four waveform combinations (sawtooth+triangle `__ST`, pulse+triangle `P_T`,
pulse+sawtooth `PS_`, all three `PST`), one byte per value of the upper 12 accumulator
bits, sampled by Dag Lem for reSID. They are copied unchanged from VICE's copy of reSID
(github.com/VICE-Team/svn-mirror, `vice/src/resid/`, 2026-12-17); `SHA256SUMS` pins them.

Licence: reSID is GPL-2.0-or-later ("Copyright (C) 2010 Dag Lem"). Using these data
makes `src/sid.rs` a derivative of GPL work, and `src/sidsound.rs` is a port of reSID's
DAC, filter (`filter8580new`), external filter and resampler code; r65 is therefore
GPL-2.0-or-later as a whole (see NOTICE).
