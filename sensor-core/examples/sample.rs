//! cargo run --example sample -- demo.s27
use sensor_core::{Angle12, Header, Imu, Payload, Record, Status, TimeSource};
use std::{
    env,
    fs::File,
    io::{self, BufWriter, Write},
};

// 2026-12-25 00:00:00 UTC
const START_UTC_US: i64 = 1_798_156_800_000_000;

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
        let time_us = ms as u64 * 1000;
        let mut write = |payload: Payload, status, source| -> io::Result<()> {
            let seq = &mut counters[payload.sensor() as usize - 1];
            let record = Record {
                time_us,
                seq: *seq,
                status,
                source,
                payload,
            };
            *seq += 1;
            file.write_all(&record.encode())
        };
        let wave = (ms % 1000 - 500_i32).abs() - 250;
        if ms % 1000 == 0 {
            write(
                Payload::Sync {
                    utc_us: START_UTC_US + time_us as i64,
                },
                Status::Ok,
                TimeSource::InterruptEdge,
            )?;
        }
        if ms % 5 == 0 {
            let (mm, status) = match ms {
                1000 | 3500 => (20_000, Status::Ok),
                1800 | 4200 => (50_000, Status::OutOfRange),
                2550 => (0, Status::CommunicationError),
                3000 => (0, Status::ReadError),
                _ => (1500 + wave, Status::Ok),
            };
            write(Payload::Tsd20 { mm }, status, TimeSource::ReadStart)?;
        }
        if ms % 100 == 0 {
            write(
                Payload::Mb1240 {
                    mm: (1500 + wave) / 10 * 10,
                },
                Status::Ok,
                TimeSource::InterruptEdge,
            )?;
        }
        if ms % 125 == 0 {
            write(
                Payload::Dps310 {
                    pa_x100: 10_132_500 + 2 * wave,
                    celsius_x100: 2100 + ms / 250,
                },
                Status::Ok,
                TimeSource::ReadStart,
            )?;
        }
        let angle = Angle12::new((ms * 3 % 4096) as u16).unwrap();
        write(Payload::As5600(angle), Status::Ok, TimeSource::ReadStart)?;
        let imu = Imu {
            accel: [wave, -wave, 16_384],
            gyro: [wave / 2, -30, 45],
        };
        write(Payload::Mpu6050(imu), Status::Ok, TimeSource::InterruptEdge)?;
        write(
            Payload::Icm45688p(Imu {
                accel: [wave + 2, -wave + 1, 16_381],
                ..imu
            }),
            Status::Ok,
            TimeSource::Fifo,
        )?;
    }
    file.flush()?;
    println!("S27DEMO1  {:?} records", counters);
    Ok(())
}
