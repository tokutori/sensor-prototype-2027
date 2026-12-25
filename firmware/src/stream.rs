//! S27 USB packets. A bounded batch keeps slow or disconnected clients off the acquisition path.
use sensor_core::{Header, RECORD_SIZE, Record};
const HEADER: usize = 12;
const MAX: usize = 30;
const INTERVAL: u64 = 10_000;

pub struct Stream {
    buf: [u8; HEADER + RECORD_SIZE * MAX],
    first: u64,
    count: usize,
    seq: u32,
    demo: bool,
}

impl Stream {
    pub fn new(header: Header) -> Self {
        Self {
            buf: [0; HEADER + RECORD_SIZE * MAX],
            first: 0,
            count: 0,
            seq: 0,
            demo: header == Header::Demo,
        }
    }
    pub fn push(&mut self, record: Record, now: u64, sd: bool, send: impl FnOnce(&[u8])) {
        if self.count == 0 {
            self.first = now;
        }
        let start = HEADER + self.count * RECORD_SIZE;
        self.buf[start..start + RECORD_SIZE].copy_from_slice(&record.encode());
        self.count += 1;
        self.tick(now, sd, self.count == MAX, send);
    }
    pub fn tick(&mut self, now: u64, sd: bool, force: bool, send: impl FnOnce(&[u8])) {
        if self.count == 0 || (!force && now.saturating_sub(self.first) < INTERVAL) {
            return;
        }
        let frame = &mut self.buf[..HEADER + self.count * RECORD_SIZE];
        frame[..4].copy_from_slice(b"S27!");
        frame[4] = u8::from(self.demo) | (u8::from(sd) << 1);
        frame[5] = self.count as u8;
        frame[6..10].copy_from_slice(&self.seq.to_le_bytes());
        frame[10..12].fill(0);
        // Fletcher-16 covers metadata and samples. A lost byte must not shift following records.
        let (mut a, mut b) = (0u32, 0u32);
        for &x in &frame[4..] {
            a += u32::from(x);
            b += a;
        }
        frame[10] = (a % 255) as u8;
        frame[11] = (b % 255) as u8;
        send(frame);
        self.count = 0;
        self.seq = self.seq.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sensor_core::{Payload, Status, TimeSource};
    #[test]
    fn batches_timeout_and_stop() {
        let r = Record {
            time_us: 5000,
            seq: 7,
            status: Status::Ok,
            source: TimeSource::ReadStart,
            payload: Payload::Tsd20 { mm: 3500 },
        };
        let mut stream = Stream::new(Header::Measured);
        stream.push(r, 50, true, |_| panic!());
        stream.tick(10049, true, false, |_| panic!());
        let mut sent = false;
        stream.tick(10050, true, false, |buf| {
            assert_eq!(&buf[..10], b"S27!\x02\x01\0\0\0\0");
            assert_eq!(&buf[12..], &r.encode());
            let (mut a, mut b) = (0, 0);
            for (i, &x) in buf.iter().enumerate().skip(4) {
                if i != 10 && i != 11 {
                    a = (a + usize::from(x)) % 255;
                }
                b = (b + a) % 255;
            }
            assert_eq!(&buf[10..12], &[a as u8, b as u8]);
            sent = true;
        });
        assert!(sent);
        let mut n = 0;
        for _ in 0..MAX + 1 {
            stream.push(r, 20000, false, |frame| {
                assert_eq!(frame.len(), HEADER + MAX * 40);
                assert_eq!(frame[6], 1);
                n += 1;
            });
        }
        stream.tick(20001, false, true, |frame| {
            assert_eq!(frame.len(), HEADER + 40);
            assert_eq!(frame[6], 2);
            n += 1;
        });
        stream.tick(20100, false, true, |_| panic!());
        assert_eq!(n, 2);
    }
}
