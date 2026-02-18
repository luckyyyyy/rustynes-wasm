// NES 6502 CPU implementation

#[derive(Clone, Copy, PartialEq)]
pub enum AddressingMode {
    Immediate,
    ZeroPage,
    ZeroPageX,
    ZeroPageY,
    Relative,
    Absolute,
    AbsoluteX,
    AbsoluteY,
    Indirect,
    IndirectX,
    IndirectY,
}

pub struct Cpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub status: u8,
    pub total_cycles: u64,
    pub stall: usize,
    pub nmi_pending: bool,
    pub irq_pending: bool,
}

impl Cpu {
    pub fn new() -> Self {
        Cpu {
            a: 0,
            x: 0,
            y: 0,
            sp: 0xFD,
            pc: 0,
            status: 0x24,
            total_cycles: 7,
            stall: 0,
            nmi_pending: false,
            irq_pending: false,
        }
    }

    pub fn reset<B: CpuBus>(&mut self, bus: &mut B) {
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.sp = 0xFD;
        self.status = 0x24;
        let lo = bus.cpu_read(0xFFFC) as u16;
        let hi = bus.cpu_read(0xFFFD) as u16;
        self.pc = (hi << 8) | lo;
        self.total_cycles = 7;
        self.stall = 0;
    }

    fn get_flag(&self, flag: u8) -> bool {
        self.status & flag != 0
    }

    fn set_flag(&mut self, flag: u8, v: bool) {
        if v {
            self.status |= flag;
        } else {
            self.status &= !flag;
        }
    }

    fn set_zn(&mut self, val: u8) {
        self.set_flag(0x02, val == 0);
        self.set_flag(0x80, val & 0x80 != 0);
    }

    fn push<B: CpuBus>(&mut self, bus: &mut B, val: u8) {
        bus.cpu_write(0x0100 + self.sp as u16, val);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn push16<B: CpuBus>(&mut self, bus: &mut B, val: u16) {
        self.push(bus, (val >> 8) as u8);
        self.push(bus, (val & 0xFF) as u8);
    }

    fn pull<B: CpuBus>(&mut self, bus: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.cpu_read(0x0100 + self.sp as u16)
    }

    fn pull16<B: CpuBus>(&mut self, bus: &mut B) -> u16 {
        let lo = self.pull(bus) as u16;
        let hi = self.pull(bus) as u16;
        (hi << 8) | lo
    }

    // Read 16-bit with page wrapping bug (for indirect JMP)
    fn read16_bug<B: CpuBus>(&self, bus: &mut B, addr: u16) -> u16 {
        let lo = bus.cpu_read(addr) as u16;
        let hi_addr = (addr & 0xFF00) | ((addr.wrapping_add(1)) & 0x00FF);
        let hi = bus.cpu_read(hi_addr) as u16;
        (hi << 8) | lo
    }

    fn pages_differ(a: u16, b: u16) -> bool {
        (a & 0xFF00) != (b & 0xFF00)
    }

    /// Execute one CPU step. Returns 1 (each call consumes 1 CPU cycle).
    /// Uses the stall counter to spread multi-cycle instructions across calls.
    pub fn step<B: CpuBus>(&mut self, bus: &mut B) -> usize {
        // If stalled (mid-instruction), just tick
        if self.stall > 0 {
            self.stall -= 1;
            self.total_cycles += 1;
            return 1;
        }

        let start_cycles = self.total_cycles;

        // Handle interrupts (mutually exclusive with instruction execution)
        if self.nmi_pending {
            self.nmi(bus);
            self.nmi_pending = false;
        } else if self.irq_pending && !self.get_flag(0x04) {
            self.irq(bus);
            self.irq_pending = false;
        } else {
            // Normal instruction execution
            let opcode = bus.cpu_read(self.pc);
            self.pc = self.pc.wrapping_add(1);
            self.execute(bus, opcode);
        }

        // Set stall for remaining cycles of this instruction
        let elapsed = (self.total_cycles - start_cycles) as usize;
        if elapsed > 1 {
            self.stall = elapsed - 1;
        }

        1
    }

    fn nmi<B: CpuBus>(&mut self, bus: &mut B) {
        self.push16(bus, self.pc);
        let status = (self.status | 0x20) & !0x10;
        self.push(bus, status);
        self.set_flag(0x04, true);
        let lo = bus.cpu_read(0xFFFA) as u16;
        let hi = bus.cpu_read(0xFFFB) as u16;
        self.pc = (hi << 8) | lo;
        self.total_cycles += 7;
    }

    fn irq<B: CpuBus>(&mut self, bus: &mut B) {
        self.push16(bus, self.pc);
        let status = (self.status | 0x20) & !0x10;
        self.push(bus, status);
        self.set_flag(0x04, true);
        let lo = bus.cpu_read(0xFFFE) as u16;
        let hi = bus.cpu_read(0xFFFF) as u16;
        self.pc = (hi << 8) | lo;
        self.total_cycles += 7;
    }

    fn get_operand_address<B: CpuBus>(&mut self, bus: &mut B, mode: AddressingMode) -> (u16, bool) {
        match mode {
            AddressingMode::Immediate => {
                let addr = self.pc;
                self.pc = self.pc.wrapping_add(1);
                (addr, false)
            }
            AddressingMode::ZeroPage => {
                let addr = bus.cpu_read(self.pc) as u16;
                self.pc = self.pc.wrapping_add(1);
                (addr, false)
            }
            AddressingMode::ZeroPageX => {
                let base = bus.cpu_read(self.pc);
                self.pc = self.pc.wrapping_add(1);
                (base.wrapping_add(self.x) as u16, false)
            }
            AddressingMode::ZeroPageY => {
                let base = bus.cpu_read(self.pc);
                self.pc = self.pc.wrapping_add(1);
                (base.wrapping_add(self.y) as u16, false)
            }
            AddressingMode::Absolute => {
                let lo = bus.cpu_read(self.pc) as u16;
                let hi = bus.cpu_read(self.pc.wrapping_add(1)) as u16;
                self.pc = self.pc.wrapping_add(2);
                ((hi << 8) | lo, false)
            }
            AddressingMode::AbsoluteX => {
                let lo = bus.cpu_read(self.pc) as u16;
                let hi = bus.cpu_read(self.pc.wrapping_add(1)) as u16;
                self.pc = self.pc.wrapping_add(2);
                let base = (hi << 8) | lo;
                let addr = base.wrapping_add(self.x as u16);
                (addr, Self::pages_differ(base, addr))
            }
            AddressingMode::AbsoluteY => {
                let lo = bus.cpu_read(self.pc) as u16;
                let hi = bus.cpu_read(self.pc.wrapping_add(1)) as u16;
                self.pc = self.pc.wrapping_add(2);
                let base = (hi << 8) | lo;
                let addr = base.wrapping_add(self.y as u16);
                (addr, Self::pages_differ(base, addr))
            }
            AddressingMode::Indirect => {
                let lo = bus.cpu_read(self.pc) as u16;
                let hi = bus.cpu_read(self.pc.wrapping_add(1)) as u16;
                self.pc = self.pc.wrapping_add(2);
                let ptr = (hi << 8) | lo;
                (self.read16_bug(bus, ptr), false)
            }
            AddressingMode::IndirectX => {
                let base = bus.cpu_read(self.pc);
                self.pc = self.pc.wrapping_add(1);
                let ptr = base.wrapping_add(self.x);
                let lo = bus.cpu_read(ptr as u16) as u16;
                let hi = bus.cpu_read(ptr.wrapping_add(1) as u16) as u16;
                ((hi << 8) | lo, false)
            }
            AddressingMode::IndirectY => {
                let ptr = bus.cpu_read(self.pc);
                self.pc = self.pc.wrapping_add(1);
                let lo = bus.cpu_read(ptr as u16) as u16;
                let hi = bus.cpu_read(ptr.wrapping_add(1) as u16) as u16;
                let base = (hi << 8) | lo;
                let addr = base.wrapping_add(self.y as u16);
                (addr, Self::pages_differ(base, addr))
            }
            AddressingMode::Relative => {
                let offset = bus.cpu_read(self.pc) as i8;
                self.pc = self.pc.wrapping_add(1);
                let addr = self.pc.wrapping_add(offset as u16);
                (addr, Self::pages_differ(self.pc, addr))
            }
        }
    }

    fn branch<B: CpuBus>(&mut self, bus: &mut B, condition: bool) {
        let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::Relative);
        if condition {
            self.total_cycles += 1;
            if page_cross {
                self.total_cycles += 1;
            }
            self.pc = addr;
        }
    }

    fn execute<B: CpuBus>(&mut self, bus: &mut B, opcode: u8) {
        match opcode {
            // BRK
            0x00 => {
                self.pc = self.pc.wrapping_add(1);
                self.push16(bus, self.pc);
                self.push(bus, self.status | 0x30);
                self.set_flag(0x04, true);
                let lo = bus.cpu_read(0xFFFE) as u16;
                let hi = bus.cpu_read(0xFFFF) as u16;
                self.pc = (hi << 8) | lo;
                self.total_cycles += 7;
            }
            // ORA (indirect,X)
            0x01 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            // ORA zero page
            0x05 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 3;
            }
            // ASL zero page
            0x06 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x80 != 0);
                val <<= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // PHP
            0x08 => {
                self.push(bus, self.status | 0x30);
                self.total_cycles += 3;
            }
            // ORA immediate
            0x09 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // ASL accumulator
            0x0A => {
                self.set_flag(0x01, self.a & 0x80 != 0);
                self.a <<= 1;
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // ORA absolute
            0x0D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // ASL absolute
            0x0E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x80 != 0);
                val <<= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BPL
            0x10 => {
                self.branch(bus, !self.get_flag(0x80));
                self.total_cycles += 2;
            }
            // ORA (indirect),Y
            0x11 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 5 + page_cross as u64;
            }
            // ORA zero page,X
            0x15 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // ASL zero page,X
            0x16 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x80 != 0);
                val <<= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // CLC
            0x18 => {
                self.set_flag(0x01, false);
                self.total_cycles += 2;
            }
            // ORA absolute,Y
            0x19 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // ORA absolute,X
            0x1D => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.a |= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // ASL absolute,X
            0x1E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x80 != 0);
                val <<= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // JSR
            0x20 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.push16(bus, self.pc.wrapping_sub(1));
                self.pc = addr;
                self.total_cycles += 6;
            }
            // AND (indirect,X)
            0x21 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            // BIT zero page
            0x24 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let val = bus.cpu_read(addr);
                self.set_flag(0x02, self.a & val == 0);
                self.set_flag(0x40, val & 0x40 != 0);
                self.set_flag(0x80, val & 0x80 != 0);
                self.total_cycles += 3;
            }
            // AND zero page
            0x25 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 3;
            }
            // ROL zero page
            0x26 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x80 != 0);
                val = (val << 1) | old_carry;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // PLP
            0x28 => {
                self.status = (self.pull(bus) & 0xEF) | 0x20;
                self.total_cycles += 4;
            }
            // AND immediate
            0x29 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // ROL accumulator
            0x2A => {
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, self.a & 0x80 != 0);
                self.a = (self.a << 1) | old_carry;
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // BIT absolute
            0x2C => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let val = bus.cpu_read(addr);
                self.set_flag(0x02, self.a & val == 0);
                self.set_flag(0x40, val & 0x40 != 0);
                self.set_flag(0x80, val & 0x80 != 0);
                self.total_cycles += 4;
            }
            // AND absolute
            0x2D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // ROL absolute
            0x2E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x80 != 0);
                val = (val << 1) | old_carry;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BMI
            0x30 => {
                self.branch(bus, self.get_flag(0x80));
                self.total_cycles += 2;
            }
            // AND (indirect),Y
            0x31 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 5 + page_cross as u64;
            }
            // AND zero page,X
            0x35 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // ROL zero page,X
            0x36 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x80 != 0);
                val = (val << 1) | old_carry;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // SEC
            0x38 => {
                self.set_flag(0x01, true);
                self.total_cycles += 2;
            }
            // AND absolute,Y
            0x39 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // AND absolute,X
            0x3D => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.a &= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // ROL absolute,X
            0x3E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x80 != 0);
                val = (val << 1) | old_carry;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // RTI
            0x40 => {
                self.status = (self.pull(bus) & 0xEF) | 0x20;
                self.pc = self.pull16(bus);
                self.total_cycles += 6;
            }
            // EOR (indirect,X)
            0x41 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            // EOR zero page
            0x45 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 3;
            }
            // LSR zero page
            0x46 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x01 != 0);
                val >>= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // PHA
            0x48 => {
                self.push(bus, self.a);
                self.total_cycles += 3;
            }
            // EOR immediate
            0x49 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // LSR accumulator
            0x4A => {
                self.set_flag(0x01, self.a & 0x01 != 0);
                self.a >>= 1;
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // JMP absolute
            0x4C => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.pc = addr;
                self.total_cycles += 3;
            }
            // EOR absolute
            0x4D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // LSR absolute
            0x4E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x01 != 0);
                val >>= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BVC
            0x50 => {
                self.branch(bus, !self.get_flag(0x40));
                self.total_cycles += 2;
            }
            // EOR (indirect),Y
            0x51 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 5 + page_cross as u64;
            }
            // EOR zero page,X
            0x55 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // LSR zero page,X
            0x56 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x01 != 0);
                val >>= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // CLI
            0x58 => {
                self.set_flag(0x04, false);
                self.total_cycles += 2;
            }
            // EOR absolute,Y
            0x59 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // EOR absolute,X
            0x5D => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.a ^= bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // LSR absolute,X
            0x5E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut val = bus.cpu_read(addr);
                self.set_flag(0x01, val & 0x01 != 0);
                val >>= 1;
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // RTS
            0x60 => {
                self.pc = self.pull16(bus).wrapping_add(1);
                self.total_cycles += 6;
            }
            // ADC (indirect,X)
            0x61 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 6;
            }
            // ADC zero page
            0x65 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 3;
            }
            // ROR zero page
            0x66 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x01 != 0);
                val = (val >> 1) | (old_carry << 7);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // PLA
            0x68 => {
                self.a = self.pull(bus);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // ADC immediate
            0x69 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // ROR accumulator
            0x6A => {
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, self.a & 0x01 != 0);
                self.a = (self.a >> 1) | (old_carry << 7);
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // JMP indirect
            0x6C => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Indirect);
                self.pc = addr;
                self.total_cycles += 5;
            }
            // ADC absolute
            0x6D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // ROR absolute
            0x6E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x01 != 0);
                val = (val >> 1) | (old_carry << 7);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BVS
            0x70 => {
                self.branch(bus, self.get_flag(0x40));
                self.total_cycles += 2;
            }
            // ADC (indirect),Y
            0x71 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 5 + page_cross as u64;
            }
            // ADC zero page,X
            0x75 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // ROR zero page,X
            0x76 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x01 != 0);
                val = (val >> 1) | (old_carry << 7);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // SEI
            0x78 => {
                self.set_flag(0x04, true);
                self.total_cycles += 2;
            }
            // ADC absolute,Y
            0x79 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // ADC absolute,X
            0x7D => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.adc(bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // ROR absolute,X
            0x7E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut val = bus.cpu_read(addr);
                let old_carry = self.get_flag(0x01) as u8;
                self.set_flag(0x01, val & 0x01 != 0);
                val = (val >> 1) | (old_carry << 7);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // STA (indirect,X)
            0x81 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 6;
            }
            // STY zero page
            0x84 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                bus.cpu_write(addr, self.y);
                self.total_cycles += 3;
            }
            // STA zero page
            0x85 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 3;
            }
            // STX zero page
            0x86 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                bus.cpu_write(addr, self.x);
                self.total_cycles += 3;
            }
            // DEY
            0x88 => {
                self.y = self.y.wrapping_sub(1);
                self.set_zn(self.y);
                self.total_cycles += 2;
            }
            // TXA
            0x8A => {
                self.a = self.x;
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // STY absolute
            0x8C => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                bus.cpu_write(addr, self.y);
                self.total_cycles += 4;
            }
            // STA absolute
            0x8D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 4;
            }
            // STX absolute
            0x8E => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                bus.cpu_write(addr, self.x);
                self.total_cycles += 4;
            }
            // BCC
            0x90 => {
                self.branch(bus, !self.get_flag(0x01));
                self.total_cycles += 2;
            }
            // STA (indirect),Y
            0x91 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 6;
            }
            // STY zero page,X
            0x94 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                bus.cpu_write(addr, self.y);
                self.total_cycles += 4;
            }
            // STA zero page,X
            0x95 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 4;
            }
            // STX zero page,Y
            0x96 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageY);
                bus.cpu_write(addr, self.x);
                self.total_cycles += 4;
            }
            // TYA
            0x98 => {
                self.a = self.y;
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // STA absolute,Y
            0x99 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 5;
            }
            // TXS
            0x9A => {
                self.sp = self.x;
                self.total_cycles += 2;
            }
            // STA absolute,X
            0x9D => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                bus.cpu_write(addr, self.a);
                self.total_cycles += 5;
            }
            // LDY immediate
            0xA0 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.y = bus.cpu_read(addr);
                self.set_zn(self.y);
                self.total_cycles += 2;
            }
            // LDA (indirect,X)
            0xA1 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            // LDX immediate
            0xA2 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.x = bus.cpu_read(addr);
                self.set_zn(self.x);
                self.total_cycles += 2;
            }
            // LDY zero page
            0xA4 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.y = bus.cpu_read(addr);
                self.set_zn(self.y);
                self.total_cycles += 3;
            }
            // LDA zero page
            0xA5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 3;
            }
            // LDX zero page
            0xA6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.x = bus.cpu_read(addr);
                self.set_zn(self.x);
                self.total_cycles += 3;
            }
            // TAY
            0xA8 => {
                self.y = self.a;
                self.set_zn(self.y);
                self.total_cycles += 2;
            }
            // LDA immediate
            0xA9 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 2;
            }
            // TAX
            0xAA => {
                self.x = self.a;
                self.set_zn(self.x);
                self.total_cycles += 2;
            }
            // LDY absolute
            0xAC => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.y = bus.cpu_read(addr);
                self.set_zn(self.y);
                self.total_cycles += 4;
            }
            // LDA absolute
            0xAD => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // LDX absolute
            0xAE => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.x = bus.cpu_read(addr);
                self.set_zn(self.x);
                self.total_cycles += 4;
            }
            // BCS
            0xB0 => {
                self.branch(bus, self.get_flag(0x01));
                self.total_cycles += 2;
            }
            // LDA (indirect),Y
            0xB1 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 5 + page_cross as u64;
            }
            // LDY zero page,X
            0xB4 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.y = bus.cpu_read(addr);
                self.set_zn(self.y);
                self.total_cycles += 4;
            }
            // LDA zero page,X
            0xB5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4;
            }
            // LDX zero page,Y
            0xB6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageY);
                self.x = bus.cpu_read(addr);
                self.set_zn(self.x);
                self.total_cycles += 4;
            }
            // CLV
            0xB8 => {
                self.set_flag(0x40, false);
                self.total_cycles += 2;
            }
            // LDA absolute,Y
            0xB9 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // TSX
            0xBA => {
                self.x = self.sp;
                self.set_zn(self.x);
                self.total_cycles += 2;
            }
            // LDY absolute,X
            0xBC => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.y = bus.cpu_read(addr);
                self.set_zn(self.y);
                self.total_cycles += 4 + page_cross as u64;
            }
            // LDA absolute,X
            0xBD => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.a = bus.cpu_read(addr);
                self.set_zn(self.a);
                self.total_cycles += 4 + page_cross as u64;
            }
            // LDX absolute,Y
            0xBE => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.x = bus.cpu_read(addr);
                self.set_zn(self.x);
                self.total_cycles += 4 + page_cross as u64;
            }
            // CPY immediate
            0xC0 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.compare(self.y, bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // CMP (indirect,X)
            0xC1 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 6;
            }
            // CPY zero page
            0xC4 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.compare(self.y, bus.cpu_read(addr));
                self.total_cycles += 3;
            }
            // CMP zero page
            0xC5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 3;
            }
            // DEC zero page
            0xC6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let val = bus.cpu_read(addr).wrapping_sub(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // INY
            0xC8 => {
                self.y = self.y.wrapping_add(1);
                self.set_zn(self.y);
                self.total_cycles += 2;
            }
            // CMP immediate
            0xC9 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // DEX
            0xCA => {
                self.x = self.x.wrapping_sub(1);
                self.set_zn(self.x);
                self.total_cycles += 2;
            }
            // CPY absolute
            0xCC => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.compare(self.y, bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // CMP absolute
            0xCD => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // DEC absolute
            0xCE => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let val = bus.cpu_read(addr).wrapping_sub(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BNE
            0xD0 => {
                self.branch(bus, !self.get_flag(0x02));
                self.total_cycles += 2;
            }
            // CMP (indirect),Y
            0xD1 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 5 + page_cross as u64;
            }
            // CMP zero page,X
            0xD5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // DEC zero page,X
            0xD6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let val = bus.cpu_read(addr).wrapping_sub(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // CLD
            0xD8 => {
                self.set_flag(0x08, false);
                self.total_cycles += 2;
            }
            // CMP absolute,Y
            0xD9 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // CMP absolute,X
            0xDD => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.compare(self.a, bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // DEC absolute,X
            0xDE => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let val = bus.cpu_read(addr).wrapping_sub(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // CPX immediate
            0xE0 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.compare(self.x, bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // SBC (indirect,X)
            0xE1 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 6;
            }
            // CPX zero page
            0xE4 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.compare(self.x, bus.cpu_read(addr));
                self.total_cycles += 3;
            }
            // SBC zero page
            0xE5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 3;
            }
            // INC zero page
            0xE6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let val = bus.cpu_read(addr).wrapping_add(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 5;
            }
            // INX
            0xE8 => {
                self.x = self.x.wrapping_add(1);
                self.set_zn(self.x);
                self.total_cycles += 2;
            }
            // SBC immediate
            0xE9 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // NOP
            0xEA => {
                self.total_cycles += 2;
            }
            // CPX absolute
            0xEC => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.compare(self.x, bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // SBC absolute
            0xED => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // INC absolute
            0xEE => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let val = bus.cpu_read(addr).wrapping_add(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // BEQ
            0xF0 => {
                self.branch(bus, self.get_flag(0x02));
                self.total_cycles += 2;
            }
            // SBC (indirect),Y
            0xF1 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 5 + page_cross as u64;
            }
            // SBC zero page,X
            0xF5 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 4;
            }
            // INC zero page,X
            0xF6 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let val = bus.cpu_read(addr).wrapping_add(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 6;
            }
            // SED
            0xF8 => {
                self.set_flag(0x08, true);
                self.total_cycles += 2;
            }
            // SBC absolute,Y
            0xF9 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // SBC absolute,X
            0xFD => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 4 + page_cross as u64;
            }
            // INC absolute,X
            0xFE => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let val = bus.cpu_read(addr).wrapping_add(1);
                bus.cpu_write(addr, val);
                self.set_zn(val);
                self.total_cycles += 7;
            }
            // === Unofficial NOPs ===
            0x1A | 0x3A | 0x5A | 0x7A | 0xDA | 0xFA => {
                self.total_cycles += 2;
            }
            0x04 | 0x44 | 0x64 => {
                self.pc = self.pc.wrapping_add(1);
                self.total_cycles += 3;
            }
            0x14 | 0x34 | 0x54 | 0x74 | 0xD4 | 0xF4 => {
                self.pc = self.pc.wrapping_add(1);
                self.total_cycles += 4;
            }
            0x80 | 0x82 | 0x89 | 0xC2 | 0xE2 => {
                self.pc = self.pc.wrapping_add(1);
                self.total_cycles += 2;
            }
            0x0C => {
                self.pc = self.pc.wrapping_add(2);
                self.total_cycles += 4;
            }
            0x1C | 0x3C | 0x5C | 0x7C | 0xDC | 0xFC => {
                let (_, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                self.total_cycles += 4 + page_cross as u64;
            }
            // === LAX ===
            0xA7 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 3;
            }
            0xB7 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageY);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 4;
            }
            0xAF => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 4;
            }
            0xBF => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 4 + page_cross as u64;
            }
            0xA3 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 6;
            }
            0xB3 => {
                let (addr, page_cross) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let val = bus.cpu_read(addr);
                self.a = val;
                self.x = val;
                self.set_zn(val);
                self.total_cycles += 5 + page_cross as u64;
            }
            // === SAX ===
            0x87 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                bus.cpu_write(addr, self.a & self.x);
                self.total_cycles += 3;
            }
            0x97 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::ZeroPageY);
                bus.cpu_write(addr, self.a & self.x);
                self.total_cycles += 4;
            }
            0x8F => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                bus.cpu_write(addr, self.a & self.x);
                self.total_cycles += 4;
            }
            0x83 => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                bus.cpu_write(addr, self.a & self.x);
                self.total_cycles += 6;
            }
            // === DCP ===
            0xC7 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 5;
            }
            0xD7 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 6;
            }
            0xCF => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 6;
            }
            0xDF => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 7;
            }
            0xDB => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 7;
            }
            0xC3 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 8;
            }
            0xD3 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let v = bus.cpu_read(a).wrapping_sub(1);
                bus.cpu_write(a, v);
                self.compare(self.a, v);
                self.total_cycles += 8;
            }
            // === ISB ===
            0xE7 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 5;
            }
            0xF7 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 6;
            }
            0xEF => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 6;
            }
            0xFF => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 7;
            }
            0xFB => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 7;
            }
            0xE3 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 8;
            }
            0xF3 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let v = bus.cpu_read(a).wrapping_add(1);
                bus.cpu_write(a, v);
                self.sbc(v);
                self.total_cycles += 8;
            }
            // === SLO ===
            0x07 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 5;
            }
            0x17 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x0F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x1F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x1B => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x03 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            0x13 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 0x80 != 0);
                v <<= 1;
                bus.cpu_write(a, v);
                self.a |= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            // === RLA ===
            0x27 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 5;
            }
            0x37 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x2F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x3F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x3B => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x23 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            0x33 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 0x80 != 0);
                v = (v << 1) | c;
                bus.cpu_write(a, v);
                self.a &= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            // === SRE ===
            0x47 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 5;
            }
            0x57 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x4F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 6;
            }
            0x5F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x5B => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 7;
            }
            0x43 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            0x53 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let mut v = bus.cpu_read(a);
                self.set_flag(0x01, v & 1 != 0);
                v >>= 1;
                bus.cpu_write(a, v);
                self.a ^= v;
                self.set_zn(self.a);
                self.total_cycles += 8;
            }
            // === RRA ===
            0x67 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPage);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 5;
            }
            0x77 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::ZeroPageX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 6;
            }
            0x6F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::Absolute);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 6;
            }
            0x7F => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 7;
            }
            0x7B => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::AbsoluteY);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 7;
            }
            0x63 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectX);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 8;
            }
            0x73 => {
                let (a, _) = self.get_operand_address(bus, AddressingMode::IndirectY);
                let mut v = bus.cpu_read(a);
                let c = self.get_flag(0x01) as u8;
                self.set_flag(0x01, v & 1 != 0);
                v = (v >> 1) | (c << 7);
                bus.cpu_write(a, v);
                self.adc(v);
                self.total_cycles += 8;
            }
            // SBC unofficial (same as 0xE9)
            0xEB => {
                let (addr, _) = self.get_operand_address(bus, AddressingMode::Immediate);
                self.sbc(bus.cpu_read(addr));
                self.total_cycles += 2;
            }
            // Catch-all for unimplemented unofficial opcodes
            _ => {
                self.total_cycles += 2;
            }
        }
    }

    fn adc(&mut self, val: u8) {
        let carry = self.get_flag(0x01) as u16;
        let sum = self.a as u16 + val as u16 + carry;
        self.set_flag(0x01, sum > 0xFF);
        let result = sum as u8;
        self.set_flag(0x40, (self.a ^ result) & (val ^ result) & 0x80 != 0);
        self.a = result;
        self.set_zn(self.a);
    }

    fn sbc(&mut self, val: u8) {
        self.adc(!val);
    }

    fn compare(&mut self, reg: u8, val: u8) {
        let result = reg.wrapping_sub(val);
        self.set_flag(0x01, reg >= val);
        self.set_zn(result);
    }
}

pub trait CpuBus {
    fn cpu_read(&mut self, addr: u16) -> u8;
    fn cpu_write(&mut self, addr: u16, val: u8);
}
