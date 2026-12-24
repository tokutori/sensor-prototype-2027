//! 400 kHz の共有バスで各機器を独立にポーリングする。
//! バス操作自体のタイムアウトは HAL で設定すること。
use embedded_hal::i2c::I2c;
use sensor_core::{Angle12, Imu, Payload, Record, Status, TimeSource};

mod dps310;
use dps310::Dps310;

#[cfg(test)]
mod tests;

fn read<const N: usize>(bus: &mut impl I2c, addr: u8, reg: u8) -> Result<[u8; N], Status> {
    let mut bytes = [0; N];
    bus.write_read(addr, &[reg], &mut bytes)
        .map_err(|_| Status::CommunicationError)?;
    Ok(bytes)
}

fn write(bus: &mut impl I2c, addr: u8, data: &[u8]) -> Result<(), Status> {
    bus.write(addr, data)
        .map_err(|_| Status::CommunicationError)
}

fn check_id(bus: &mut impl I2c, addr: u8, reg: u8, expected: u8) -> Result<(), Status> {
    if read::<1>(bus, addr, reg)? == [expected] {
        Ok(())
    } else {
        Err(Status::WrongId)
    }
}

type Sample = Result<(Payload, Status), Status>;

trait Device {
    const PERIOD: u64;
    const STARTUP: u64;
    const EMPTY: Payload;
    /// 設定を済ませ、安定するまでの待ち時間をµsで返す。
    fn configure(&mut self, bus: &mut impl I2c) -> Result<u64, Status>;
    fn sample(&self, bus: &mut impl I2c) -> Sample;
}

struct Channel<D> {
    device: D,
    configured: bool,
    resume_us: u64,
    due_us: u64,
    seq: u32,
    failures: u8,
}

impl<D: Device> Channel<D> {
    const fn new(device: D) -> Self {
        Self {
            device,
            configured: false,
            resume_us: D::STARTUP,
            due_us: D::STARTUP,
            seq: 0,
            failures: 0,
        }
    }

    fn poll(&mut self, bus: &mut impl I2c, now: &impl Fn() -> u64, emit: &mut impl FnMut(Record)) {
        let time_us = now();
        if time_us < self.resume_us || time_us < self.due_us {
            return;
        }
        let result = if self.configured {
            self.device.sample(bus)
        } else {
            match self.device.configure(bus) {
                Ok(settle_us) => {
                    self.configured = true;
                    self.failures = 0;
                    self.resume_us = now() + settle_us;
                    if self.due_us == D::STARTUP {
                        self.due_us = self.resume_us;
                    }
                    return;
                }
                Err(status) => Err(status),
            }
        };

        // 遅れた場合は現在の枠だけを読み、過去の測定を複製しない。
        let skipped = (time_us - self.due_us) / D::PERIOD;
        let due = self.due_us + skipped * D::PERIOD;
        let (payload, status) = match result {
            Ok(data) => {
                self.failures = 0;
                data
            }
            // DPS310の内部時計とMCUのずれを吸収する。古い測定値を再利用しない。
            Err(Status::Retrying) if time_us - due < 20_000 && skipped == 0 => {
                self.resume_us = time_us + 2_000;
                return;
            }
            Err(status) => {
                self.failures += 1;
                if !self.configured || self.failures >= 3 {
                    self.configured = false;
                    self.failures = 0;
                    self.resume_us = now() + 500_000;
                }
                let status = if status == Status::Retrying {
                    Status::ReadError
                } else {
                    status
                };
                (D::EMPTY, status)
            }
        };
        self.seq = self.seq.wrapping_add(skipped as u32);
        emit(Record {
            time_us,
            seq: self.seq,
            source: TimeSource::ReadStart,
            status,
            payload,
        });
        self.seq = self.seq.wrapping_add(1);
        self.due_us = due + D::PERIOD;
    }
}

struct Tsd20;
impl Device for Tsd20 {
    const PERIOD: u64 = 5_000;
    const STARTUP: u64 = 1_000_000;
    const EMPTY: Payload = Payload::Tsd20 { mm: 0 };

    fn configure(&mut self, bus: &mut impl I2c) -> Result<u64, Status> {
        check_id(bus, 0x52, 0x03, 0x4a)?;
        write(bus, 0x52, &[0x02, 1])?;
        Ok(500_000)
    }

    fn sample(&self, bus: &mut impl I2c) -> Sample {
        let mm = i32::from(u16::from_be_bytes(read(bus, 0x52, 0x00)?));
        let status = if mm == 50_000 {
            Status::OutOfRange
        } else {
            Status::Ok
        };
        Ok((Payload::Tsd20 { mm }, status))
    }
}

struct As5600;
impl Device for As5600 {
    const PERIOD: u64 = 1_000;
    const STARTUP: u64 = 10_000;
    const EMPTY: Payload = Payload::As5600(Angle12::new(0).unwrap());

    fn configure(&mut self, _: &mut impl I2c) -> Result<u64, Status> {
        // AS5600にはIDレジスタがない。角度と同時に磁石の状態を確認する。
        Ok(0)
    }

    fn sample(&self, bus: &mut impl I2c) -> Sample {
        let [flags, high, low] = read(bus, 0x36, 0x0b)?;
        let raw = u16::from_be_bytes([high, low]);
        let angle = Angle12::new(raw).ok_or(Status::ReadError)?;
        // STATUSのMDが1かつML/MHが0のときだけ有効。
        let status = if flags & 0x38 == 0x20 {
            Status::Ok
        } else {
            Status::ReadError
        };
        Ok((Payload::As5600(angle), status))
    }
}

struct Mpu6050;
impl Device for Mpu6050 {
    const PERIOD: u64 = 1_000;
    const STARTUP: u64 = 30_000;
    const EMPTY: Payload = Payload::Mpu6050(Imu {
        accel: [0; 3],
        gyro: [0; 3],
    });

    fn configure(&mut self, bus: &mut impl I2c) -> Result<u64, Status> {
        check_id(bus, 0x68, 0x75, 0x68)?;
        // X軸ジャイロPLL、全軸有効。DIV=0、DLPF=2、±250°/s、±2 g。
        write(bus, 0x68, &[0x6b, 1, 0])?;
        write(bus, 0x68, &[0x19, 0, 2, 0, 0])?;
        Ok(100_000)
    }

    fn sample(&self, bus: &mut impl I2c) -> Sample {
        // 14バイトを一括取得する。中央の2バイトは温度。
        let bytes = read::<14>(bus, 0x68, 0x3b)?;
        let word = |n: usize| i32::from(i16::from_be_bytes([bytes[n], bytes[n + 1]]));
        let imu = Imu {
            accel: [word(0), word(2), word(4)],
            gyro: [word(8), word(10), word(12)],
        };
        Ok((Payload::Mpu6050(imu), Status::Ok))
    }
}

/// 時刻の単位はµs。各機器の設定、再試行、連番を個別に管理する。
pub struct Sensors {
    mpu: Channel<Mpu6050>,
    angle: Channel<As5600>,
    distance: Channel<Tsd20>,
    pressure: Channel<Dps310>,
}

impl Default for Sensors {
    fn default() -> Self {
        Self::new()
    }
}

impl Sensors {
    pub fn stop(&mut self, bus: &mut impl I2c) -> Result<(), Status> {
        // Stop ranging even if a previous read failure caused a retry.
        check_id(bus, 0x52, 0x03, 0x4a)?;
        write(bus, 0x52, &[0x02, 0])?;
        self.distance.configured = false;
        Ok(())
    }

    pub const fn new() -> Self {
        Self {
            mpu: Channel::new(Mpu6050),
            angle: Channel::new(As5600),
            distance: Channel::new(Tsd20),
            pressure: Channel::new(Dps310::new()),
        }
    }

    /// 各センサーにつき最大1件を記録する。nowは起動基準の単調時計を返す。
    pub fn poll(
        &mut self,
        bus: &mut impl I2c,
        now: impl Fn() -> u64,
        mut emit: impl FnMut(Record),
    ) {
        self.mpu.poll(bus, &now, &mut emit);
        self.angle.poll(bus, &now, &mut emit);
        self.distance.poll(bus, &now, &mut emit);
        self.pressure.poll(bus, &now, &mut emit);
    }
}
