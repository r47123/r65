//! r65py: r65's 6502 for Python, with py65's `MPU` interface.
//!
//! A py65 script switches with one line:
//!
//! ```python
//! from py65.devices.mpu6502 import MPU   # before
//! from r65py import MPU                  # after
//! ```
//!
//! The same registers, cycles and memory accesses as py65 (r65's default mode is py65's
//! behaviour, quirks included), step for step. `memory` may be anything py65 accepts:
//! an object with `__getitem__`/`__setitem__` (for example a script's I/O class) is called
//! for every access in py65's order; a plain `bytearray` (not a subclass) of 64 KiB is read
//! and written directly, without a Python call. py65's assembler and disassembler work
//! with it (`disassemble`, `cycletime`, `extracycles`, `ByteAt`, `WordAt` and the format
//! constants are there); py65's other helpers (stack, addressing modes, the opcode
//! methods) are not. Differences from py65:
//! - `MPU()` without memory makes a `bytearray(0x10000)`, not a list.
//! - Registers are masked when set (`mpu.pc = 0x10000` gives 0, py65 keeps 0x10000), and a
//!   memory value outside 0-255 raises ValueError (py65 would use it as it is).
//! - While an instruction runs (in a memory object's `__getitem__`/`__setitem__`) the
//!   registers read as they were before it: `processorCycles` as in py65, which adds an
//!   instruction's cycles at its end, but `pc`, `a`, ... without what the instruction has
//!   changed so far. Setting a register or starting another instruction there raises
//!   RuntimeError.
//! - An exception raised by the memory object stops the instruction at that access, as
//!   it does in py65: what the instruction changed before it stays (`LDA $D012` failing
//!   on its read leaves PC past the opcode and counts no cycles), and the exception
//!   comes out of `step()`. A reset whose vector read fails keeps the old PC (py65's is
//!   then `None`).
//! - `real_chip`, `rmw_double_write`, `jammed` (r65's real NMOS 6502 behaviour) and
//!   `run()` are there too.

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyByteArray;
use pyo3::{PyTraverseError, PyVisit};
use r65::{Bus, Mpu};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the interpreter runs with the GIL (decided at import): the direct bytearray
/// path holds a mutable slice of the bytearray and needs it to keep other threads out.
static GIL_ON: AtomicBool = AtomicBool::new(true);

/// Memory as a Python object: one `__getitem__`/`__setitem__` call per access.
/// An exception is kept and the instruction is left at that access, by unwinding to
/// `with_bus` (as a Python exception leaves py65's instruction there).
struct ObjBus<'a, 'py> {
    obj: &'a Bound<'py, PyAny>,
    err: Option<PyErr>,
}

/// The unwind payload that carries a memory object's exception out of the CPU.
struct MemoryFault;

impl ObjBus<'_, '_> {
    fn fault(&mut self, e: PyErr) -> ! {
        self.err = Some(e);
        // resume_unwind: no panic message, the hook is not called
        std::panic::resume_unwind(Box::new(MemoryFault))
    }
}

impl Bus for ObjBus<'_, '_> {
    fn read(&mut self, addr: u16) -> u8 {
        match self.obj.get_item(addr).and_then(|v| v.extract::<i64>()) {
            Ok(v) if (0..=255).contains(&v) => v as u8,
            Ok(v) => self.fault(PyValueError::new_err(format!("memory[{addr}] is {v}, not a byte (0-255)"))),
            Err(e) => self.fault(e),
        }
    }
    fn write(&mut self, addr: u16, value: u8) {
        if let Err(e) = self.obj.set_item(addr, value) {
            self.fault(e);
        }
    }
}

/// A plain bytearray of 64 KiB or more, which the CPU may read and write directly.
fn direct(memory: &Bound<'_, PyAny>) -> bool {
    GIL_ON.load(Ordering::Relaxed) && memory.cast_exact::<PyByteArray>().is_ok_and(|b| b.len() >= 0x10000)
}

/// Run `f` on the CPU with `memory` as its bus: a plain 64 KiB bytearray directly,
/// anything else through Python calls.
fn with_bus<R>(memory: &Bound<'_, PyAny>, f: impl FnOnce(&mut dyn Bus) -> R) -> PyResult<R> {
    if direct(memory) {
        let ba = memory.cast_exact::<PyByteArray>().expect("checked by direct()");
        // SAFETY: with the GIL on, no other thread runs Python, and no Python code runs
        // while `f` holds the slice (this bus makes no calls back into Python), so the
        // bytearray can be neither resized nor freed nor reached another way meanwhile.
        let data: &mut [u8; 0x10000] = unsafe { (&mut ba.as_bytes_mut()[..0x10000]).try_into().unwrap() };
        return Ok(f(data));
    }
    let mut bus = ObjBus { obj: memory, err: None };
    // the CPU's state is plain data: unwinding out of an instruction leaves it as the
    // instruction left it at the failing access, which is what py65 leaves
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut bus))) {
        Ok(r) => Ok(r),
        Err(payload) if payload.is::<MemoryFault>() => Err(bus.err.take().expect("a fault carries its exception")),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn running_error() -> PyErr {
    PyRuntimeError::new_err("the MPU is running an instruction (called from its memory): not now")
}

/// py65's `MPU` (`py65.devices.mpu6502.MPU`), run by r65.
#[pyclass(module = "r65py", subclass)]
#[allow(clippy::upper_case_acronyms)] // py65's name
struct MPU {
    cpu: Mpu,
    /// None only after the garbage collector broke a cycle through it.
    memory: Option<Py<PyAny>>,
    #[pyo3(get)]
    name: &'static str,
    /// An instruction is running on a copy of `cpu`, which goes back when it is done.
    running: bool,
}

impl MPU {
    /// Run `f` on a copy of the CPU, with no borrow of the object held, so that the
    /// memory object's calls can read the registers (as they were before) and a nested
    /// call gets an ordinary exception. The copy goes back however `f` ends.
    fn exec<R>(slf: &Bound<'_, Self>, f: impl FnOnce(&mut Mpu, &mut dyn Bus) -> R) -> PyResult<R> {
        let py = slf.py();
        let (mut cpu, memory) = {
            let mut me = slf.try_borrow_mut().map_err(|_| running_error())?;
            if me.running {
                return Err(running_error());
            }
            let memory = me.memory.as_ref().map(|m| m.clone_ref(py));
            let memory = memory.ok_or_else(|| PyRuntimeError::new_err("the MPU has no memory"))?;
            me.running = true;
            (me.cpu.clone(), memory)
        };
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| with_bus(memory.bind(py), |bus| f(&mut cpu, bus))));
        {
            let mut me = slf.borrow_mut();
            me.cpu = cpu;
            me.running = false;
        }
        outcome.unwrap_or_else(|p| std::panic::resume_unwind(p))
    }

    /// A register setter: not while an instruction runs (its copy would overwrite it).
    fn set(&mut self, f: impl FnOnce(&mut Mpu)) -> PyResult<()> {
        if self.running {
            return Err(running_error());
        }
        f(&mut self.cpu);
        Ok(())
    }
}

#[pymethods]
#[allow(non_upper_case_globals)] // py65's names
impl MPU {
    #[classattr]
    const RESET: u16 = 0xfffc;
    #[classattr]
    const NMI: u16 = 0xfffa;
    #[classattr]
    const IRQ: u16 = 0xfffe;
    #[classattr]
    const NEGATIVE: u8 = 128;
    #[classattr]
    const OVERFLOW: u8 = 64;
    #[classattr]
    const UNUSED: u8 = 32;
    #[classattr]
    const BREAK: u8 = 16;
    #[classattr]
    const DECIMAL: u8 = 8;
    #[classattr]
    const INTERRUPT: u8 = 4;
    #[classattr]
    const ZERO: u8 = 2;
    #[classattr]
    const CARRY: u8 = 1;
    #[classattr]
    const BYTE_WIDTH: u32 = 8;
    #[classattr]
    const BYTE_FORMAT: &'static str = "%02x";
    #[classattr]
    const ADDR_WIDTH: u32 = 16;
    #[classattr]
    const ADDR_FORMAT: &'static str = "%04x";
    #[classattr]
    const byteMask: u32 = 0xff;
    #[classattr]
    const addrMask: u32 = 0xffff;
    #[classattr]
    const addrHighMask: u32 = 0xff00;
    #[classattr]
    const spBase: u32 = 0x100;

    /// py65's table of (mnemonic, addressing mode) by opcode, which its assembler and
    /// disassembler read.
    #[classattr]
    fn disassemble() -> Vec<(&'static str, &'static str)> {
        (0..256).map(|op| (r65::tables::MNEMONIC[op], r65::tables::MODE[op])).collect()
    }
    /// py65's cycles per opcode (before page-crossing and branch extras).
    #[classattr]
    fn cycletime() -> Vec<u32> {
        r65::tables::CYCLES.iter().map(|&c| c as u32).collect() // a list of ints, not bytes
    }
    /// py65's extra cycle per opcode for a page crossing.
    #[classattr]
    fn extracycles() -> Vec<u32> {
        r65::tables::EXTRA.iter().map(|&c| c as u32).collect() // a list of ints, not bytes
    }

    /// The object is made here; `__init__` gives it its memory and PC, as py65's does
    /// (so a subclass's own `__init__` arguments pass through).
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, pyo3::types::PyTuple>, _kwargs: Option<&Bound<'_, pyo3::types::PyDict>>) -> Self {
        MPU { cpu: Mpu::with_start_pc(&mut [0u8; 0x10000], Some(0)), memory: None, name: "6502", running: false }
    }

    /// `MPU(memory=None, pc=0x0000)`; `pc=None` takes the PC from the reset vector.
    #[pyo3(signature = (memory=None, pc=Some(0)))]
    fn __init__(slf: &Bound<'_, Self>, memory: Option<Py<PyAny>>, pc: Option<i64>) -> PyResult<()> {
        let py = slf.py();
        let memory = match memory {
            Some(m) => m,
            None => PyByteArray::new(py, &[0u8; 0x10000]).into_any().unbind(),
        };
        {
            let mut me = slf.try_borrow_mut().map_err(|_| running_error())?;
            if me.running {
                return Err(running_error());
            }
            me.memory = Some(memory);
        }
        let start = pc.map(|v| v as u16);
        Self::exec(slf, |cpu, bus| *cpu = Mpu::with_start_pc(bus, start))
    }

    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        if let Some(m) = &self.memory {
            visit.call(m)?;
        }
        Ok(())
    }

    fn __clear__(&mut self) {
        self.memory = None;
    }

    #[getter]
    fn memory(&self, py: Python<'_>) -> Option<Py<PyAny>> {
        self.memory.as_ref().map(|m| m.clone_ref(py))
    }
    #[setter]
    fn set_memory(&mut self, m: Py<PyAny>) {
        self.memory = Some(m);
    }

    /// One instruction; returns the MPU, as py65 does.
    fn step(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        Self::exec(&slf, |cpu, bus| {
            cpu.step(bus);
        })?;
        Ok(slf)
    }

    /// Not in py65: up to `n` instructions in one call, stopping early before an
    /// instruction at one of the addresses in `until` (any iterable of ints) and after a
    /// JAM (real-chip mode). Returns how many ran. Ctrl-C and other signals get through.
    #[pyo3(signature = (n, until=None))]
    fn run(slf: &Bound<'_, Self>, n: u64, until: Option<&Bound<'_, PyAny>>) -> PyResult<u64> {
        let py = slf.py();
        let mut stop = vec![false; 0x10000];
        if let Some(u) = until {
            for a in u.try_iter()? {
                stop[a?.extract::<u16>()? as usize] = true;
            }
        }
        let fast = slf.borrow().memory.as_ref().is_some_and(|m| direct(m.bind(py)));
        // a bytearray runs in batches, with a look for signals between them; a memory
        // object instruction by instruction, so that it sees each one's registers
        let batch = if fast { 100_000 } else { 1 };
        let mut done = 0;
        while done < n {
            let want = batch.min(n - done);
            let (ran, finished) = Self::exec(slf, |cpu, bus| {
                let mut k = 0;
                while k < want && !stop[cpu.pc as usize] && !cpu.jammed {
                    cpu.step(bus);
                    k += 1;
                }
                (k, k < want)
            })?;
            done += ran;
            if finished {
                break;
            }
            if fast {
                py.check_signals()?;
            }
        }
        Ok(done)
    }

    fn reset(slf: &Bound<'_, Self>) -> PyResult<()> {
        Self::exec(slf, |cpu, bus| cpu.reset(bus))
    }

    fn irq(slf: &Bound<'_, Self>) -> PyResult<()> {
        Self::exec(slf, |cpu, bus| cpu.irq(bus))
    }

    fn nmi(slf: &Bound<'_, Self>) -> PyResult<()> {
        Self::exec(slf, |cpu, bus| cpu.nmi(bus))
    }

    /// `self.memory[addr]`, as it is (py65's).
    #[allow(non_snake_case)]
    fn ByteAt<'py>(slf: &Bound<'py, Self>, addr: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let memory = slf.borrow().memory.as_ref().map(|m| m.clone_ref(slf.py()));
        let memory = memory.ok_or_else(|| PyRuntimeError::new_err("the MPU has no memory"))?;
        memory.bind(slf.py()).get_item(addr)
    }

    /// `ByteAt(addr) + (ByteAt(addr + 1) << 8)` in Python's arithmetic (py65's).
    #[allow(non_snake_case)]
    fn WordAt<'py>(slf: &Bound<'py, Self>, addr: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let lo = slf.call_method1("ByteAt", (addr,))?;
        let hi = slf.call_method1("ByteAt", (addr.add(1)?,))?;
        lo.add(hi.lshift(8)?)
    }

    #[allow(non_snake_case)]
    fn ProgramCounter(&self) -> u16 {
        self.cpu.pc
    }

    fn reprformat(&self) -> &'static str {
        "%s PC  AC XR YR SP NV-BDIZC\n%s: %04x %02x %02x %02x %02x %s"
    }

    fn __repr__(&self) -> String {
        let c = &self.cpu;
        format!(
            "{} PC  AC XR YR SP NV-BDIZC\n{}: {:04x} {:02x} {:02x} {:02x} {:02x} {:08b}",
            " ".repeat(self.name.len() + 2),
            self.name,
            c.pc,
            c.a,
            c.x,
            c.y,
            c.sp,
            c.p
        )
    }

    #[getter]
    fn a(&self) -> u8 {
        self.cpu.a
    }
    #[setter]
    fn set_a(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.a = v as u8)
    }
    #[getter]
    fn x(&self) -> u8 {
        self.cpu.x
    }
    #[setter]
    fn set_x(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.x = v as u8)
    }
    #[getter]
    fn y(&self) -> u8 {
        self.cpu.y
    }
    #[setter]
    fn set_y(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.y = v as u8)
    }
    #[getter]
    fn sp(&self) -> u8 {
        self.cpu.sp
    }
    #[setter]
    fn set_sp(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.sp = v as u8)
    }
    #[getter]
    fn p(&self) -> u8 {
        self.cpu.p
    }
    #[setter]
    fn set_p(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.p = v as u8)
    }
    #[getter]
    fn pc(&self) -> u16 {
        self.cpu.pc
    }
    #[setter]
    fn set_pc(&mut self, v: i64) -> PyResult<()> {
        self.set(|c| c.pc = v as u16)
    }
    #[getter(processorCycles)]
    fn processor_cycles(&self) -> u64 {
        self.cpu.processor_cycles
    }
    #[setter(processorCycles)]
    fn set_processor_cycles(&mut self, v: u64) -> PyResult<()> {
        self.set(|c| c.processor_cycles = v)
    }
    #[getter]
    fn excycles(&self) -> u32 {
        self.cpu.excycles
    }
    #[setter]
    fn set_excycles(&mut self, v: u32) -> PyResult<()> {
        self.set(|c| c.excycles = v)
    }
    #[getter]
    fn addcycles(&self) -> u8 {
        self.cpu.addcycles
    }
    #[getter]
    fn start_pc(&self) -> Option<u16> {
        self.cpu.start_pc
    }
    #[setter]
    fn set_start_pc(&mut self, v: Option<i64>) -> PyResult<()> {
        self.set(|c| c.start_pc = v.map(|v| v as u16))
    }
    #[getter]
    fn real_chip(&self) -> bool {
        self.cpu.real_chip
    }
    #[setter]
    /// Leaving real-chip mode on a jammed CPU is refused: the stopped chip waits for a
    /// reset in either mode.
    fn set_real_chip(&mut self, v: bool) -> PyResult<()> {
        if !v && self.cpu.jammed {
            return Err(PyValueError::new_err("the CPU is jammed: reset it before leaving real-chip mode"));
        }
        self.set(|c| c.real_chip = v)
    }
    /// Real-chip mode: a JAM opcode has stopped the CPU (until `reset`).
    #[getter]
    fn jammed(&self) -> bool {
        self.cpu.jammed
    }
    #[getter]
    fn rmw_double_write(&self) -> bool {
        self.cpu.rmw_double_write
    }
    #[setter]
    fn set_rmw_double_write(&mut self, v: bool) -> PyResult<()> {
        self.set(|c| c.rmw_double_write = v)
    }
}

// The bytearray path holds a mutable slice while the CPU runs: the GIL must keep other
// threads out (PyO3 0.28+ would otherwise declare the module free-threading safe).
#[pymodule(gil_used = true)]
fn r65py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    // a free-threaded Python started with -Xgil=0 keeps the GIL off despite gil_used:
    // then every bytearray goes through Python calls
    let sys = m.py().import("sys")?;
    if let Ok(f) = sys.getattr("_is_gil_enabled") {
        GIL_ON.store(f.call0()?.extract::<bool>()?, Ordering::Relaxed);
    }
    m.add_class::<MPU>()?;
    m.add("__doc__", "r65's 6502 with py65's MPU interface: `from r65py import MPU`.")?;
    Ok(())
}
