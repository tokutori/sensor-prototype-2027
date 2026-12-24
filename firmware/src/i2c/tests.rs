use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};
use sensor_core::Sensor;

struct Bus {
    mpu: [u8; 128],
    angle: [u8; 128],
    distance: [u8; 128],
    pressure: [u8; 128],
    absent: Option<u8>,
    nacks: usize,
}

impl Bus {
    fn new() -> Self {
        let mut bus = Self {
            mpu: [0; 128],
            angle: [0; 128],
            distance: [0; 128],
            pressure: [0; 128],
            absent: None,
            nacks: 0,
        };
        bus.mpu[0x75] = 0x68;
        bus.distance[3] = 0x4a;
        bus.angle[0x0b..0x0e].copy_from_slice(&[0x20, 0x0f, 0xff]);
        bus.pressure[0x0d] = 0x10;
        bus.pressure[0x08] = 0xc0;
        bus.pressure[0x28] = 0x80;
        bus.pressure[0x10..0x16].copy_from_slice(&[0x02, 0x80, 0, 0x18, 0x6a, 0]);
        bus
    }
}

impl ErrorType for Bus {
    type Error = ErrorKind;
}

impl I2c for Bus {
    fn transaction(
        &mut self,
        addr: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        if self.absent == Some(addr) {
            self.nacks += 1;
            return Err(ErrorKind::Other);
        }
        let regs = match addr {
            0x68 => &mut self.mpu,
            0x52 => &mut self.distance,
            0x77 => &mut self.pressure,
            0x36 => &mut self.angle,
            _ => panic!("unexpected address"),
        };
        match operations {
            [Operation::Write([reg]), Operation::Read(bytes)] => {
                let start = *reg as usize;
                bytes.copy_from_slice(&regs[start..start + bytes.len()]);
            }
            [Operation::Write([reg, data @ ..])] => {
                let start = *reg as usize;
                regs[start..start + data.len()].copy_from_slice(data);
            }
            _ => panic!("unexpected operation"),
        }
        Ok(())
    }
}

#[test]
fn tsd20_upper_limit_range_marker_and_rejected_id() {
    let mut bus = Bus::new();
    let mut channel = Channel::new(Tsd20);
    let mut poll = |bus: &mut Bus, at| {
        let mut result = None;
        channel.poll(bus, &|| at, &mut |r| result = Some(r));
        result
    };
    assert_eq!(poll(&mut bus, 999_999), None);
    bus.distance[3] = 0;
    assert_eq!(poll(&mut bus, 1_000_000).unwrap().status, Status::WrongId);
    assert_eq!(bus.distance[2], 0);
    bus.distance[3] = 0x4a;
    assert_eq!(poll(&mut bus, 1_500_000), None);
    assert_eq!(bus.distance[2], 1);
    assert_eq!(poll(&mut bus, 1_999_999), None);
    bus.distance[..2].copy_from_slice(&20_000_u16.to_be_bytes());
    let upper = poll(&mut bus, 2_000_000).unwrap();
    assert_eq!(upper.status, Status::Ok);
    assert_eq!(upper.payload, Payload::Tsd20 { mm: 20_000 });
    bus.distance[..2].copy_from_slice(&50_000_u16.to_be_bytes());
    let out = poll(&mut bus, 2_015_001).unwrap();
    assert_eq!(out.status, Status::OutOfRange);
    assert_eq!(out.payload, Payload::Tsd20 { mm: 50_000 });
    assert_eq!(out.seq, upper.seq + 3);
    assert_eq!(out.time_us, 2_015_001);
    assert_eq!(poll(&mut bus, 2_015_002), None);
}

#[test]
fn stop_only_writes_to_identified_laser() {
    let mut bus = Bus::new();
    let mut sensors = Sensors::new();
    sensors.poll(&mut bus, || 1_000_000, |_| {});
    assert_eq!(bus.distance[2], 1);
    bus.distance[3] = 1;
    assert_eq!(sensors.stop(&mut bus), Err(Status::WrongId));
    assert_eq!(bus.distance[2], 1);
    bus.distance[3] = 0x4a;
    sensors.stop(&mut bus).unwrap();
    assert_eq!(bus.distance[2], 0);
}

#[test]
fn imu_sign_extension_and_magnet_status() {
    let mut bus = Bus::new();
    Mpu6050.configure(&mut bus).unwrap();
    assert_eq!(&bus.mpu[0x19..0x1d], &[0, 2, 0, 0]);
    assert_eq!(&bus.mpu[0x6b..0x6d], &[1, 0]);
    bus.mpu[0x3b..0x49].copy_from_slice(&[
        0x80, 0, 0, 1, 0xff, 0xff, 0xaa, 0xaa, 0, 4, 0xff, 0xfe, 0x7f, 0xff,
    ]);
    assert_eq!(
        Mpu6050.sample(&mut bus),
        Ok((
            Payload::Mpu6050(Imu {
                accel: [-32768, 1, -1],
                gyro: [4, -2, 32767]
            }),
            Status::Ok
        ))
    );
    assert_eq!(
        As5600.sample(&mut bus),
        Ok((Payload::As5600(Angle12::new(4095).unwrap()), Status::Ok))
    );
    for flags in [0, 0x28, 0x30] {
        bus.angle[0x0b] = flags;
        assert_eq!(As5600.sample(&mut bus).unwrap().1, Status::ReadError);
    }
}

#[test]
fn pressure_waits_for_both_measurements() {
    let mut bus = Bus::new();
    let mut channel = Channel::new(Dps310::new());
    let mut last = None;
    let mut emit = |r| last = Some(r);
    channel.poll(&mut bus, &|| 50_000, &mut emit);
    assert_eq!(&bus.pressure[6..10], &[0x36, 0xb0, 7, 4]);
    bus.pressure[8] = 0xd7;
    channel.poll(&mut bus, &|| 175_000, &mut emit);
    assert!(last.is_none());
    bus.pressure[8] = 0xf7;
    channel.poll(&mut bus, &|| 177_000, &mut |r| last = Some(r));
    let data = last.unwrap();
    assert_eq!(data.seq, 0);
    assert_eq!(
        data.payload,
        Payload::Dps310 {
            pa_x100: 10_000_000,
            celsius_x100: 2000
        }
    );
}

#[test]
fn independent_rates_and_bounded_retries() {
    let mut sensors = Sensors::new();
    let mut bus = Bus::new();
    bus.absent = Some(0x68);
    let mut counts = [0; 8];
    for t in (0..2_500_000).step_by(250) {
        bus.pressure[8] |= 0xf0;
        sensors.poll(
            &mut bus,
            || t,
            |r| {
                if t >= 1_500_000 {
                    let sensor = r.payload.sensor();
                    counts[sensor as usize] += 1;
                    let expected = if sensor == Sensor::Mpu6050 {
                        Status::CommunicationError
                    } else {
                        Status::Ok
                    };
                    assert_eq!(r.status, expected);
                    assert_eq!(r.source, TimeSource::ReadStart);
                }
            },
        );
    }
    assert_eq!(counts, [0, 200, 0, 8, 1000, 2, 0, 0]);
    assert_eq!(bus.nacks, 5);
    bus.absent = None;
    let mut recovered = 0;
    for t in (2_500_000..2_700_000).step_by(250) {
        sensors.poll(
            &mut bus,
            || t,
            |r| {
                if r.payload.sensor() == Sensor::Mpu6050 && r.status == Status::Ok {
                    recovered += 1;
                }
            },
        );
    }
    assert_eq!(recovered, 70);
}
