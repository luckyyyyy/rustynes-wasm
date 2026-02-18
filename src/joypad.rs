// NES Joypad (Controller) implementation

pub struct Joypad {
    pub buttons: [bool; 8], // A, B, Select, Start, Up, Down, Left, Right
    pub strobe: bool,
    pub index: u8,
}

impl Joypad {
    pub fn new() -> Self {
        Joypad {
            buttons: [false; 8],
            strobe: false,
            index: 0,
        }
    }

    pub fn write(&mut self, val: u8) {
        self.strobe = val & 1 != 0;
        if self.strobe {
            self.index = 0;
        }
    }

    pub fn read(&mut self) -> u8 {
        if self.index >= 8 {
            return 1;
        }
        let val = self.buttons[self.index as usize] as u8;
        if !self.strobe {
            self.index += 1;
        }
        val
    }

    pub fn set_button(&mut self, index: usize, pressed: bool) {
        if index < 8 {
            self.buttons[index] = pressed;
        }
    }
}
