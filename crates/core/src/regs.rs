//! The 8086 register file and flags.

/// An 8-bit register, numbered as in the reg and r/m fields of an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reg8 {
    AL,
    CL,
    DL,
    BL,
    AH,
    CH,
    DH,
    BH,
}

/// A 16-bit general register, numbered as in the reg and r/m fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reg16 {
    AX,
    CX,
    DX,
    BX,
    SP,
    BP,
    SI,
    DI,
}

/// A segment register, numbered as in the sreg field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SegReg {
    ES,
    CS,
    SS,
    DS,
}

impl Reg8 {
    pub const ALL: [Reg8; 8] = [
        Reg8::AL,
        Reg8::CL,
        Reg8::DL,
        Reg8::BL,
        Reg8::AH,
        Reg8::CH,
        Reg8::DH,
        Reg8::BH,
    ];

    pub fn from_index(i: u8) -> Reg8 {
        Self::ALL[(i & 7) as usize]
    }
}

impl Reg16 {
    pub const ALL: [Reg16; 8] = [
        Reg16::AX,
        Reg16::CX,
        Reg16::DX,
        Reg16::BX,
        Reg16::SP,
        Reg16::BP,
        Reg16::SI,
        Reg16::DI,
    ];

    pub fn from_index(i: u8) -> Reg16 {
        Self::ALL[(i & 7) as usize]
    }
}

impl SegReg {
    pub const ALL: [SegReg; 4] = [SegReg::ES, SegReg::CS, SegReg::SS, SegReg::DS];

    /// The 8086 decodes only two bits of the sreg field, so 4-7 alias 0-3.
    pub fn from_index(i: u8) -> SegReg {
        Self::ALL[(i & 3) as usize]
    }
}

/// Flag bits.
pub mod flag {
    pub const CF: u16 = 0x0001;
    pub const PF: u16 = 0x0004;
    pub const AF: u16 = 0x0010;
    pub const ZF: u16 = 0x0040;
    pub const SF: u16 = 0x0080;
    pub const TF: u16 = 0x0100;
    pub const IF: u16 = 0x0200;
    pub const DF: u16 = 0x0400;
    pub const OF: u16 = 0x0800;
    /// Bits that exist; the others always read as 1 (bits 1 and 12-15) or 0.
    pub const MASK: u16 = 0x0FD5;
    /// Bits that always read as 1 on the 8086.
    pub const FIXED: u16 = 0xF002;
}

/// The programmer-visible registers.
///
/// `ip` here is the address of the next instruction to execute. Inside the
/// CPU the bus unit keeps its own prefetch pointer, which runs ahead of it by
/// the number of bytes in the queue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Registers {
    pub ax: u16,
    pub cx: u16,
    pub dx: u16,
    pub bx: u16,
    pub sp: u16,
    pub bp: u16,
    pub si: u16,
    pub di: u16,
    pub es: u16,
    pub cs: u16,
    pub ss: u16,
    pub ds: u16,
    pub ip: u16,
    pub flags: u16,
}

impl Registers {
    pub fn get16(&self, r: Reg16) -> u16 {
        match r {
            Reg16::AX => self.ax,
            Reg16::CX => self.cx,
            Reg16::DX => self.dx,
            Reg16::BX => self.bx,
            Reg16::SP => self.sp,
            Reg16::BP => self.bp,
            Reg16::SI => self.si,
            Reg16::DI => self.di,
        }
    }

    pub fn set16(&mut self, r: Reg16, v: u16) {
        match r {
            Reg16::AX => self.ax = v,
            Reg16::CX => self.cx = v,
            Reg16::DX => self.dx = v,
            Reg16::BX => self.bx = v,
            Reg16::SP => self.sp = v,
            Reg16::BP => self.bp = v,
            Reg16::SI => self.si = v,
            Reg16::DI => self.di = v,
        }
    }

    pub fn get8(&self, r: Reg8) -> u8 {
        let i = r as u8;
        let w = self.get16(Reg16::from_index(i & 3));
        if i < 4 { w as u8 } else { (w >> 8) as u8 }
    }

    pub fn set8(&mut self, r: Reg8, v: u8) {
        let i = r as u8;
        let w16 = Reg16::from_index(i & 3);
        let w = self.get16(w16);
        let w = if i < 4 {
            (w & 0xFF00) | v as u16
        } else {
            (w & 0x00FF) | ((v as u16) << 8)
        };
        self.set16(w16, w);
    }

    pub fn seg(&self, s: SegReg) -> u16 {
        match s {
            SegReg::ES => self.es,
            SegReg::CS => self.cs,
            SegReg::SS => self.ss,
            SegReg::DS => self.ds,
        }
    }

    pub fn set_seg(&mut self, s: SegReg, v: u16) {
        match s {
            SegReg::ES => self.es = v,
            SegReg::CS => self.cs = v,
            SegReg::SS => self.ss = v,
            SegReg::DS => self.ds = v,
        }
    }

    pub fn flag(&self, f: u16) -> bool {
        self.flags & f != 0
    }

    pub fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.flags |= f;
        } else {
            self.flags &= !f;
        }
    }
}

/// The 20-bit physical address of `seg:off`.
#[inline]
pub fn phys(seg: u16, off: u16) -> u32 {
    (((seg as u32) << 4) + off as u32) & 0xF_FFFF
}
