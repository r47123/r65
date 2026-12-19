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
//! for every access in py65's order; a `bytearray` of 64 KiB is read and written
//! directly, without a Python call. Differences from py65:
//! - `MPU()` without memory makes a `bytearray(0x10000)`, not a list.
//! - Registers are masked when set (`mpu.pc = 0x10000` gives 0, py65 keeps 0x10000).
//! - An exception raised by the memory object stops the instruction at that access, as
//!   it does in py65: what the instruction changed before it stays (`LDA $D012` failing
//!   on its read leaves PC past the opcode and counts no cycles), and the exception
//!   comes out of `step()`.
//! - `real_chip` and `rmw_double_write` (r65's real NMOS 6502 behaviour) are there too.

use pyo3::prelude::*;
use pyo3::types::PyByteArray;
use r65::{Bus, Mpu};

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
            Ok(v) => v as u8,
            Err(e) => self.fault(e),
        }
    }
    fn write(&mut self, addr: u16, value: u8) {
        if let Err(e) = self.obj.set_item(addr, value) {
            self.fault(e);
        }
    }
}

/// Run `f` on the CPU with `memory` as its bus: a 64 KiB bytearray directly, anything
/// else through Python calls.
fn with_bus<R>(memory: &Bound<'_, PyAny>, f: impl FnOnce(&mut dyn Bus) -> R) -> PyResult<R> {
    if let Ok(ba) = memory.cast::<PyByteArray>()
        && ba.len() >= 0x10000
    {
        // SAFETY: no Python code runs while `f` holds the slice (the bus makes no
        // calls back into Python), so the bytearray cannot be resized or freed.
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

/// py65's `MPU` (`py65.devices.mpu6502.MPU`), run by r65.
#[pyclass(module = "r65py", subclass)]
#[allow(clippy::upper_case_acronyms)] // py65's name
struct MPU {
    cpu: Mpu,
    #[pyo3(get, set)]
    memory: Py<PyAny>,
    #[pyo3(get)]
    name: &'static str,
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

    /// `MPU(memory=None, pc=0x0000)`; `pc=None` takes the PC from the reset vector.
    #[new]
    #[pyo3(signature = (memory=None, pc=Some(0)))]
    fn new(py: Python<'_>, memory: Option<Py<PyAny>>, pc: Option<i64>) -> PyResult<Self> {
        let memory = match memory {
            Some(m) => m,
            None => PyByteArray::new(py, &[0u8; 0x10000]).into_any().unbind(),
        };
        let start = pc.map(|v| v as u16);
        let cpu = with_bus(memory.bind(py), |bus| Mpu::with_start_pc(bus, start))?;
        Ok(MPU { cpu, memory, name: "6502" })
    }

    /// Everything happens in `__new__`; this lets a subclass call `super().__init__(...)`
    /// with py65's arguments.
    #[pyo3(signature = (*_args, **_kwargs))]
    fn __init__(&self, _args: &Bound<'_, pyo3::types::PyTuple>, _kwargs: Option<&Bound<'_, pyo3::types::PyDict>>) {}

    /// One instruction; returns the MPU, as py65 does.
    fn step(slf: Bound<'_, Self>) -> PyResult<Bound<'_, Self>> {
        {
            let mut me = slf.borrow_mut();
            let memory = me.memory.clone_ref(slf.py());
            let cpu = &mut me.cpu;
            with_bus(memory.bind(slf.py()), |bus| {
                cpu.step(bus);
            })?;
        }
        Ok(slf)
    }

    /// Not in py65: `n` instructions in one call, stopping early before an instruction at
    /// one of the addresses in `until` (any iterable of ints). Returns how many ran.
    #[pyo3(signature = (n, until=None))]
    fn run(&mut self, py: Python<'_>, n: u64, until: Option<Vec<u16>>) -> PyResult<u64> {
        let mut stop = vec![false; 0x10000];
        for a in until.unwrap_or_default() {
            stop[a as usize] = true;
        }
        let memory = self.memory.clone_ref(py);
        let cpu = &mut self.cpu;
        with_bus(memory.bind(py), |bus| {
            let mut i = 0;
            while i < n && !stop[cpu.pc as usize] {
                cpu.step(bus);
                i += 1;
            }
            i
        })
    }

    fn reset(&mut self, py: Python<'_>) -> PyResult<()> {
        let memory = self.memory.clone_ref(py);
        let cpu = &mut self.cpu;
        with_bus(memory.bind(py), |bus| cpu.reset(bus))
    }

    fn irq(&mut self, py: Python<'_>) -> PyResult<()> {
        let memory = self.memory.clone_ref(py);
        let cpu = &mut self.cpu;
        with_bus(memory.bind(py), |bus| cpu.irq(bus))
    }

    fn nmi(&mut self, py: Python<'_>) -> PyResult<()> {
        let memory = self.memory.clone_ref(py);
        let cpu = &mut self.cpu;
        with_bus(memory.bind(py), |bus| cpu.nmi(bus))
    }

    #[allow(non_snake_case)]
    fn ByteAt(&self, py: Python<'_>, addr: i64) -> PyResult<u8> {
        self.memory.bind(py).get_item(addr)?.extract::<i64>().map(|v| v as u8)
    }

    #[allow(non_snake_case)]
    fn WordAt(&self, py: Python<'_>, addr: i64) -> PyResult<u16> {
        Ok(self.ByteAt(py, addr)? as u16 | (self.ByteAt(py, addr + 1)? as u16) << 8)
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
    fn set_a(&mut self, v: i64) {
        self.cpu.a = v as u8;
    }
    #[getter]
    fn x(&self) -> u8 {
        self.cpu.x
    }
    #[setter]
    fn set_x(&mut self, v: i64) {
        self.cpu.x = v as u8;
    }
    #[getter]
    fn y(&self) -> u8 {
        self.cpu.y
    }
    #[setter]
    fn set_y(&mut self, v: i64) {
        self.cpu.y = v as u8;
    }
    #[getter]
    fn sp(&self) -> u8 {
        self.cpu.sp
    }
    #[setter]
    fn set_sp(&mut self, v: i64) {
        self.cpu.sp = v as u8;
    }
    #[getter]
    fn p(&self) -> u8 {
        self.cpu.p
    }
    #[setter]
    fn set_p(&mut self, v: i64) {
        self.cpu.p = v as u8;
    }
    #[getter]
    fn pc(&self) -> u16 {
        self.cpu.pc
    }
    #[setter]
    fn set_pc(&mut self, v: i64) {
        self.cpu.pc = v as u16;
    }
    #[getter(processorCycles)]
    fn processor_cycles(&self) -> u64 {
        self.cpu.processor_cycles
    }
    #[setter(processorCycles)]
    fn set_processor_cycles(&mut self, v: u64) {
        self.cpu.processor_cycles = v;
    }
    #[getter]
    fn excycles(&self) -> u32 {
        self.cpu.excycles
    }
    #[setter]
    fn set_excycles(&mut self, v: u32) {
        self.cpu.excycles = v;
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
    fn set_start_pc(&mut self, v: Option<i64>) {
        self.cpu.start_pc = v.map(|v| v as u16);
    }
    #[getter]
    fn real_chip(&self) -> bool {
        self.cpu.real_chip
    }
    #[setter]
    fn set_real_chip(&mut self, v: bool) {
        self.cpu.real_chip = v;
    }
    #[getter]
    fn rmw_double_write(&self) -> bool {
        self.cpu.rmw_double_write
    }
    #[setter]
    fn set_rmw_double_write(&mut self, v: bool) {
        self.cpu.rmw_double_write = v;
    }
}

// The bytearray path holds a mutable slice while the CPU runs: the GIL must keep other
// threads out (PyO3 0.28+ would otherwise declare the module free-threading safe).
#[pymodule(gil_used = true)]
fn r65py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MPU>()?;
    m.add("__doc__", "r65's 6502 with py65's MPU interface: `from r65py import MPU`.")?;
    Ok(())
}
