use libc::{c_void, iovec};
pub const WRITE_QUEUE_SLOTS: usize = 32;
pub const WRITE_CHUNK_SIZE: usize = 16384; // 16KB per slot

#[derive(Copy, Clone)]
struct WriteSlot {
    buffer: [u8; WRITE_CHUNK_SIZE],
    len: usize,
    offset: usize,
}

impl WriteSlot {
    fn new() -> Self {
        Self {
            buffer: [0u8; WRITE_CHUNK_SIZE],
            len: 0,
            offset: 0,
        }
    }

    fn reset(&mut self) {
        self.len = 0;
        self.offset = 0;
    }
}

pub struct RingQueue {
    slots: Box<[WriteSlot; WRITE_QUEUE_SLOTS]>,
    write_head: usize,
    read_head: usize,
    count: usize,
    total_bytes: usize,
}

impl RingQueue {
    pub fn new() -> Self {
        Self {
            slots: Box::new([WriteSlot::new(); WRITE_QUEUE_SLOTS]),
            write_head: 0,
            read_head: 0,
            count: 0,
            total_bytes: 0,
        }
    }

    pub fn push(&mut self, data: &[u8], backpressure_limit: usize) -> bool {
        if data.is_empty() {
            return true;
        }
        if self.total_bytes.saturating_add(data.len()) > backpressure_limit {
            return false;
        }

        // Pre-check that the entire slice fits in the remaining slot capacity
        // before mutating any state, so a failed push never partially commits.
        let head_space = {
            let slot = &self.slots[self.write_head];
            if slot.len < WRITE_CHUNK_SIZE && slot.offset == 0 {
                WRITE_CHUNK_SIZE - slot.len
            } else {
                0
            }
        };
        let free_slots = WRITE_QUEUE_SLOTS.saturating_sub(self.count);
        let extra_slots = if self.count > 0 && self.slots[self.write_head].len > 0 && head_space > 0
        {
            free_slots
        } else if self.count == 0 {
            free_slots.saturating_sub(1)
        } else {
            free_slots
        };
        let available_bytes =
            head_space.saturating_add(extra_slots.saturating_mul(WRITE_CHUNK_SIZE));
        if data.len() > available_bytes {
            return false;
        }

        let mut remaining_data = data;
        while !remaining_data.is_empty() {
            let slot = &mut self.slots[self.write_head];

            // If slot is empty or partially filled (at the head)
            if slot.len < WRITE_CHUNK_SIZE && slot.offset == 0 {
                let space = WRITE_CHUNK_SIZE - slot.len;
                let to_copy = remaining_data.len().min(space);
                slot.buffer[slot.len..slot.len + to_copy]
                    .copy_from_slice(&remaining_data[..to_copy]);

                if slot.len == 0 {
                    self.count += 1;
                }

                slot.len += to_copy;
                self.total_bytes += to_copy;
                remaining_data = &remaining_data[to_copy..];
            } else {
                // Current slot full, move to next
                let next_head = (self.write_head + 1) % WRITE_QUEUE_SLOTS;
                if self.count >= WRITE_QUEUE_SLOTS {
                    return false; // Queue full
                }
                self.write_head = next_head;
                // Loop continues to use the new write_head
            }
        }
        true
    }

    pub fn prepare_iovecs(&self, iovs: &mut [iovec; 16]) -> usize {
        let n = self.count.min(16);
        let mut curr = self.read_head;
        for iov in iovs.iter_mut().take(n) {
            let slot = &self.slots[curr];
            *iov = iovec {
                iov_base: unsafe { slot.buffer.as_ptr().add(slot.offset) as *mut c_void },
                iov_len: slot.len - slot.offset,
            };
            curr = (curr + 1) % WRITE_QUEUE_SLOTS;
        }
        n
    }

    pub fn advance(&mut self, mut written: usize) {
        self.total_bytes = self.total_bytes.saturating_sub(written);
        while written > 0 && self.count > 0 {
            let slot = &mut self.slots[self.read_head];
            let remaining = slot.len - slot.offset;

            if written >= remaining {
                written -= remaining;
                slot.reset();
                self.read_head = (self.read_head + 1) % WRITE_QUEUE_SLOTS;
                self.count -= 1;
            } else {
                slot.offset += written;
                written = 0;
            }
        }
        if self.count == 0 {
            self.read_head = 0;
            self.write_head = 0;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}
