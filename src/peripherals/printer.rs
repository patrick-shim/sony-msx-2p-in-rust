//! Centronics data latch, active-low strobe and externally supplied busy line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrinterPort {
    data: u8,
    strobe: bool,
    connected: bool,
    busy: bool,
    capacity: usize,
    bytes: Vec<u8>,
    dropped: u64,
}
impl Default for PrinterPort {
    fn default() -> Self {
        Self {
            data: 0,
            strobe: true,
            connected: true,
            busy: false,
            capacity: 65_536,
            bytes: Vec::new(),
            dropped: 0,
        }
    }
}
impl PrinterPort {
    pub fn read(&self, port: u8) -> u8 {
        if port & 3 == 0 {
            if self.busy || !self.connected { 2 } else { 0 }
        } else {
            0xff
        }
    }
    /// Returns the accepted byte on a falling strobe. Busy/unplugged devices
    /// cannot accept a byte; capture overflow is reported without changing busy.
    pub fn write(&mut self, port: u8, value: u8) -> Option<u8> {
        match port & 3 {
            0 => {
                let next = value & 1 != 0;
                let capture = self.strobe && !next && self.connected && !self.busy;
                self.strobe = next;
                if capture {
                    if self.bytes.len() < self.capacity {
                        self.bytes.push(self.data);
                    } else {
                        self.dropped = self.dropped.saturating_add(1);
                    }
                    Some(self.data)
                } else {
                    None
                }
            }
            1 => {
                self.data = value;
                None
            }
            _ => None,
        }
    }
    pub fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
    }
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }
    pub fn busy(&self) -> bool {
        self.busy || !self.connected
    }
    pub fn strobe(&self) -> bool {
        self.strobe
    }
    pub fn data(&self) -> u8 {
        self.data
    }
    pub fn captured_bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
    pub fn clear_capture(&mut self) {
        self.bytes.clear();
        self.dropped = 0;
    }
    pub fn set_capacity(&mut self, capacity: usize) -> Result<(), &'static str> {
        if capacity > 1_048_576 {
            return Err("printer capture exceeds limit");
        }
        self.capacity = capacity;
        self.clear_capture();
        Ok(())
    }
}

mod state;
