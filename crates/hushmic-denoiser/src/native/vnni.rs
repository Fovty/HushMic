// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! AVX-VNNI for a processor that has none, for the tests on Windows.
//!
//! The AVX-VNNI kernels run on most newer Intel processors, but not on the
//! computers that build and test HushMic, and on Windows they are built by
//! another compiler and called in another way than on Linux. The one
//! instruction they add is an illegal one elsewhere; here an exception
//! handler does what it would have done. An exception takes microseconds, so
//! this is for a few hops.

use std::ffi::c_int;
use std::marker::PhantomData;
use windows_sys::Win32::Foundation::EXCEPTION_ILLEGAL_INSTRUCTION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, GetXStateFeaturesMask, LocateXStateFeature,
    RemoveVectoredExceptionHandler, SetXStateFeaturesMask, CONTEXT, EXCEPTION_POINTERS, M128A,
};

extern "C" {
    /// What `cpu.c` answers this thread about AVX-VNNI: 1 yes, 0 no, -1 what
    /// the processor says.
    fn hushmic_cpu_avx_vnni_is(answer: c_int);
}

/// The upper halves of the AVX registers, among what a thread's state holds.
const AVX: u32 = 2;

/// Models that this thread creates while this lives run on the AVX-VNNI
/// kernels, or on the AVX2 ones.
pub struct Kernels {
    handler: *mut std::ffi::c_void,
    /// The answer is this thread's.
    _thread: PhantomData<*const ()>,
}

impl Kernels {
    pub fn vnni() -> Kernels {
        Kernels::answer(1)
    }

    pub fn avx2() -> Kernels {
        Kernels::answer(0)
    }

    fn answer(answer: c_int) -> Kernels {
        // SAFETY: a handler that lives as long as the program, and a flag of
        // this thread.
        unsafe {
            let handler = AddVectoredExceptionHandler(1, Some(illegal_instruction));
            assert!(!handler.is_null(), "AddVectoredExceptionHandler");
            hushmic_cpu_avx_vnni_is(answer);
            Kernels {
                handler,
                _thread: PhantomData,
            }
        }
    }
}

impl Drop for Kernels {
    fn drop(&mut self) {
        // SAFETY: the handler `answer` added, and a flag of this thread.
        unsafe {
            hushmic_cpu_avx_vnni_is(-1);
            RemoveVectoredExceptionHandler(self.handler);
        }
    }
}

unsafe extern "system" fn illegal_instruction(e: *mut EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_EXECUTION: i32 = -1;
    const CONTINUE_SEARCH: i32 = 0;
    let mut done = CONTINUE_SEARCH;
    // SAFETY: Windows hands over the exception and the state of the thread at
    // it, both writable until this returns.
    unsafe {
        if (*(*e).ExceptionRecord).ExceptionCode == EXCEPTION_ILLEGAL_INSTRUCTION {
            // The kernels have up to eight in a row: one exception for all.
            while vpdpbusd(&mut *(*e).ContextRecord) {
                done = CONTINUE_EXECUTION;
            }
        }
    }
    done
}

/// Carry out the instruction at `Rip` and step over it, if it is `vpdpbusd
/// ymm, ymm, ymm/m256` in its AVX form. Otherwise `c` stays as it is.
///
/// # Safety
/// `c` is the state of a thread that stopped at an instruction, with its AVX
/// registers.
unsafe fn vpdpbusd(c: &mut CONTEXT) -> bool {
    // SAFETY: the bytes read at `Rip` are those of the instruction there, the
    // general registers lie in the context in their hardware order, and the
    // memory read is the one the instruction names.
    unsafe {
        let mut at = c.Rip as *const u8;
        let mut byte = || {
            let b = at.read();
            at = at.add(1);
            b
        };
        // VEX.256.66.0F38.W0 50 /r
        if byte() != 0xc4 {
            return false;
        }
        let (map, fields, opcode) = (byte(), byte(), byte());
        if map & 0x1f != 2 || fields & 0x87 != 0x05 || opcode != 0x50 {
            return false;
        }
        let extra = |bit: u8| usize::from(map & bit == 0) * 8;
        let modrm = byte();
        let (mode, rm) = (modrm >> 6, usize::from(modrm & 7));
        let sum_reg = usize::from((modrm >> 3) & 7) + extra(0x80);
        let unsigned_reg = usize::from((!fields >> 3) & 15);
        let mut signed_reg = rm + extra(0x20);
        let mut address = None;
        if mode != 3 {
            let general = |i: usize| (&raw const c.Rax).add(i).read();
            let mut sum = 0u64;
            if rm == 4 {
                let sib = byte();
                let index = usize::from((sib >> 3) & 7) + extra(0x40);
                if index != 4 {
                    sum = general(index) << (sib >> 6);
                }
                signed_reg = usize::from(sib & 7) + extra(0x20);
            }
            if mode == 0 && signed_reg % 8 == 5 {
                return false; // an address without a register: not in the kernels
            }
            let displacement = match mode {
                0 => 0,
                1 => i64::from(byte() as i8),
                _ => i64::from(i32::from_le_bytes([byte(), byte(), byte(), byte()])),
            };
            sum = sum.wrapping_add(general(signed_reg));
            address = Some(sum.wrapping_add_signed(displacement) as *const [u8; 32]);
        }

        let low = (&raw mut c.Anonymous.FltSave.XmmRegisters).cast::<M128A>();
        let high = LocateXStateFeature(c, AVX, std::ptr::null_mut()).cast::<M128A>();
        let mut saved = 0;
        if high.is_null() || GetXStateFeaturesMask(c, &mut saved) == 0 {
            return false;
        }
        if saved & (1 << AVX) == 0 {
            // Left out because all of them are zero.
            high.write_bytes(0, 16);
            SetXStateFeaturesMask(c, saved | (1 << AVX));
        }
        let read =
            |i: usize| -> [u8; 32] { std::mem::transmute([low.add(i).read(), high.add(i).read()]) };
        let unsigned = read(unsigned_reg);
        let signed = match address {
            Some(a) => a.read_unaligned(),
            None => read(signed_reg),
        };
        let mut sums = read(sum_reg);
        for (k, sum) in sums.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut v = i32::from_le_bytes(*sum);
            for j in 4 * k..4 * k + 4 {
                v = v.wrapping_add(i32::from(unsigned[j]) * i32::from(signed[j] as i8));
            }
            *sum = v.to_le_bytes();
        }
        let [l, h]: [M128A; 2] = std::mem::transmute(sums);
        low.add(sum_reg).write(l);
        high.add(sum_reg).write(h);
        c.Rip = at as u64;
        true
    }
}
