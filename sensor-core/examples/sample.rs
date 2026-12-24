//! cargo run --example sample -- demo.s27
use sensor_core::{Header, demo};
use std::{
    env,
    fs::File,
    io::{self, BufWriter, Write},
};

fn main() -> io::Result<()> {
    let path = env::args_os().nth(1).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "出力先を指定する。例 cargo run --example sample -- demo.s27",
        )
    })?;
    let mut file = BufWriter::new(File::create_new(path)?);
    file.write_all(&Header::Demo.encode())?;
    let mut counters = [0_u32; 7];
    for ms in 0..5000 {
        let mut result = Ok(());
        demo::tick(ms, |record| {
            counters[record.payload.sensor() as usize - 1] += 1;
            if result.is_ok() {
                result = file.write_all(&record.encode());
            }
        });
        result?;
    }
    file.flush()?;
    println!("S27DEMO1  {:?} records", counters);
    Ok(())
}
