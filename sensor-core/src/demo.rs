//! 5秒ごとに異常値を含む模擬波形を生成する。S27DEMO1 専用。
use crate::{Angle12, Imu, Payload, Record, Sensor, Status, TimeSource};

// 2026-12-25 00:00:00 UTC
const START_UTC_US: i64 = 1_798_156_800_000_000;

pub fn tick(elapsed_ms: u64, mut emit: impl FnMut(Record)) {
    let time_us = elapsed_ms * 1000;
    let mut write = |payload: Payload, status, source| {
        let interval = match payload.sensor() {
            Sensor::Sync => 1000,
            Sensor::Tsd20 => 5,
            Sensor::Dps310 => 125,
            Sensor::Mb1240 => 100,
            _ => 1,
        };
        emit(Record {
            time_us,
            seq: (elapsed_ms / interval) as u32,
            payload,
            status,
            source,
        });
    };
    let ms = (elapsed_ms % 5000) as i32;
    let wave = (ms % 1000 - 500_i32).abs() - 250;
    if ms % 1000 == 0 {
        write(
            Payload::Sync {
                utc_us: START_UTC_US + time_us as i64,
            },
            Status::Ok,
            TimeSource::InterruptEdge,
        );
    }
    if ms % 5 == 0 {
        let (mm, status) = match ms {
            1000 | 3500 => (20_000, Status::Ok),
            1800 | 4200 => (50_000, Status::OutOfRange),
            2550 => (0, Status::CommunicationError),
            3000 => (0, Status::ReadError),
            _ => (1500 + wave, Status::Ok),
        };
        write(Payload::Tsd20 { mm }, status, TimeSource::ReadStart);
    }
    if ms % 100 == 0 {
        write(
            Payload::Mb1240 {
                mm: (1500 + wave) / 10 * 10,
            },
            Status::Ok,
            TimeSource::InterruptEdge,
        );
    }
    if ms % 125 == 0 {
        write(
            Payload::Dps310 {
                pa_x100: 10_132_500 + 2 * wave,
                celsius_x100: 2100 + ms / 250,
            },
            Status::Ok,
            TimeSource::ReadStart,
        );
    }
    let angle = Angle12::new((ms * 3 % 4096) as u16).unwrap();
    write(Payload::As5600(angle), Status::Ok, TimeSource::ReadStart);
    let imu = Imu {
        accel: [wave, -wave, 16_384],
        gyro: [wave / 2, -30, 45],
    };
    write(Payload::Mpu6050(imu), Status::Ok, TimeSource::InterruptEdge);
    write(
        Payload::Icm45688p(Imu {
            accel: [wave + 2, -wave + 1, 16_381],
            ..imu
        }),
        Status::Ok,
        TimeSource::Fifo,
    );
}
