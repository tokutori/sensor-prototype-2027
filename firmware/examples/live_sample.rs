//! Emit mock USB frames for the PC decoder tests (default five seconds).
use sensor_core::{Header, demo};
use sensor_firmware::stream::Stream;
use std::io::{self, Write};

fn main() {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut write = |frame: &[u8]| out.write_all(frame).unwrap();
    let mut stream = Stream::new(Header::Demo);
    let seconds: u64 = std::env::args().nth(1).map_or(5, |s| s.parse().unwrap());
    for ms in 0..seconds * 1000 {
        demo::tick(ms, |r| stream.push(r, ms * 1000, false, &mut write));
    }
    stream.tick(seconds * 1_000_000, false, true, write);
    out.flush().unwrap();
}
