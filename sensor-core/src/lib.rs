//! S27 の SD ログ形式。時刻は取得時に決定し、記録先への書き込みは呼び出し側で行う。
//!
//! ```
//! use sensor_core::{Header, Payload, Record, Status, TimeSource};
//!
//! let header = Header::Measured.encode(); // ファイルの先頭に一度だけ書く。
//! let sample = Record {
//!     time_us: 5000, seq: 1, status: Status::Ok, source: TimeSource::ReadStart,
//!     payload: Payload::Tsd20 { mm: 1234 },
//! };
//! let bytes = sample.encode();
//! assert_eq!(Record::decode(&bytes), Ok(sample));
//! ```
#![no_std]
#![forbid(unsafe_code)]

pub mod demo;

pub const HEADER_SIZE: usize = 8;
pub const RECORD_SIZE: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidHeader,
    InvalidLength,
    InvalidSensor(u8),
    InvalidStatus(u8),
    InvalidTimeSource(u8),
    InvalidAngle(i32),
    NonzeroReserved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    Measured,
    Demo,
}

impl Header {
    pub const fn encode(self) -> [u8; HEADER_SIZE] {
        match self {
            Self::Measured => *b"S27LOG01",
            Self::Demo => *b"S27DEMO1",
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        match bytes {
            b"S27LOG01" => Ok(Self::Measured),
            b"S27DEMO1" => Ok(Self::Demo),
            _ => Err(Error::InvalidHeader),
        }
    }
}

macro_rules! wire_enum {
    ($name:ident, $error:ident, $($variant:ident = $value:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum $name { $($variant = $value),+ }

        impl TryFrom<u8> for $name {
            type Error = Error;
            fn try_from(raw: u8) -> Result<Self, Error> {
                match raw {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(Error::$error(raw)),
                }
            }
        }
    };
}

wire_enum!(
    Sensor,
    InvalidSensor,
    Tsd20 = 1,
    Mb1240 = 2,
    Dps310 = 3,
    As5600 = 4,
    Mpu6050 = 5,
    Icm45688p = 6,
    Sync = 7,
);
wire_enum!(
    Status,
    InvalidStatus,
    Ok = 0,
    OutOfRange = 1,
    CommunicationError = 2,
    WrongId = 3,
    Initializing = 4,
    Retrying = 5,
    SimulatedFault = 6,
    ReadError = 7,
);
wire_enum!(
    TimeSource,
    InvalidTimeSource,
    ReadStart = 0,
    InterruptEdge = 1,
    Fifo = 2,
);

/// AS5600 の 12 ビット角度。1 回転は 4096 カウントに対応する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Angle12(u16);

impl Angle12 {
    pub const fn new(raw: u16) -> Option<Self> {
        if raw < 4096 { Some(Self(raw)) } else { None }
    }
    pub const fn raw(self) -> u16 {
        self.0
    }
}

/// 加速度、角速度の各軸を x, y, z 順に格納する。単位はセンサーの LSB。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imu {
    pub accel: [i32; 3],
    pub gyro: [i32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payload {
    Tsd20 {
        mm: i32,
    },
    Mb1240 {
        mm: i32,
    },
    Dps310 {
        pa_x100: i32,
        celsius_x100: i32,
    },
    As5600(Angle12),
    Mpu6050(Imu),
    Icm45688p(Imu),
    /// 同期時点の UTC Unix 時刻（マイクロ秒）。0 は未確定を表す。
    Sync {
        utc_us: i64,
    },
}

impl Payload {
    pub const fn sensor(self) -> Sensor {
        match self {
            Self::Tsd20 { .. } => Sensor::Tsd20,
            Self::Mb1240 { .. } => Sensor::Mb1240,
            Self::Dps310 { .. } => Sensor::Dps310,
            Self::As5600(_) => Sensor::As5600,
            Self::Mpu6050(_) => Sensor::Mpu6050,
            Self::Icm45688p(_) => Sensor::Icm45688p,
            Self::Sync { .. } => Sensor::Sync,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    /// 起動時を基準とする取得時刻（マイクロ秒）。
    pub time_us: u64,
    /// センサーごとの連番。同期レコードでは同期番号。
    pub seq: u32,
    pub status: Status,
    pub source: TimeSource,
    pub payload: Payload,
}

impl Record {
    pub fn encode(self) -> [u8; RECORD_SIZE] {
        let mut bytes = [0; RECORD_SIZE];
        bytes[..8].copy_from_slice(&self.time_us.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.seq.to_le_bytes());
        bytes[12] = self.payload.sensor() as u8;
        bytes[13] = self.status as u8;
        bytes[14] = self.source as u8;
        let values = match self.payload {
            Payload::Tsd20 { mm } | Payload::Mb1240 { mm } => [mm, 0, 0, 0, 0, 0],
            Payload::Dps310 {
                pa_x100,
                celsius_x100,
            } => [pa_x100, celsius_x100, 0, 0, 0, 0],
            Payload::As5600(angle) => [angle.raw().into(), 0, 0, 0, 0, 0],
            Payload::Mpu6050(imu) | Payload::Icm45688p(imu) => {
                let [ax, ay, az] = imu.accel;
                let [gx, gy, gz] = imu.gyro;
                [ax, ay, az, gx, gy, gz]
            }
            Payload::Sync { utc_us } => {
                bytes[16..24].copy_from_slice(&utc_us.to_le_bytes());
                return bytes;
            }
        };
        for (chunk, value) in bytes[16..].as_chunks_mut::<4>().0.iter_mut().zip(values) {
            *chunk = value.to_le_bytes();
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let bytes: &[u8; RECORD_SIZE] = bytes.try_into().map_err(|_| Error::InvalidLength)?;
        let sensor = Sensor::try_from(bytes[12])?;
        let status = Status::try_from(bytes[13])?;
        let source = TimeSource::try_from(bytes[14])?;
        let end = match sensor {
            Sensor::Tsd20 | Sensor::Mb1240 | Sensor::As5600 => 20,
            Sensor::Dps310 | Sensor::Sync => 24,
            Sensor::Mpu6050 | Sensor::Icm45688p => RECORD_SIZE,
        };
        if bytes[15] != 0 || bytes[end..].iter().any(|&b| b != 0) {
            return Err(Error::NonzeroReserved);
        }
        let [a, b, c, d, e, f] = core::array::from_fn(|i| {
            let start = 16 + 4 * i;
            i32::from_le_bytes(bytes[start..start + 4].try_into().unwrap())
        });
        let payload = match sensor {
            Sensor::Tsd20 => Payload::Tsd20 { mm: a },
            Sensor::Mb1240 => Payload::Mb1240 { mm: a },
            Sensor::Dps310 => Payload::Dps310 {
                pa_x100: a,
                celsius_x100: b,
            },
            Sensor::As5600 => Payload::As5600(
                u16::try_from(a)
                    .ok()
                    .and_then(Angle12::new)
                    .ok_or(Error::InvalidAngle(a))?,
            ),
            Sensor::Mpu6050 | Sensor::Icm45688p => {
                let imu = Imu {
                    accel: [a, b, c],
                    gyro: [d, e, f],
                };
                if sensor == Sensor::Mpu6050 {
                    Payload::Mpu6050(imu)
                } else {
                    Payload::Icm45688p(imu)
                }
            }
            Sensor::Sync => Payload::Sync {
                utc_us: i64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            },
        };
        Ok(Self {
            time_us: u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            seq: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            status,
            source,
            payload,
        })
    }
}

/// ヘッダーとファイル長を検証し、各レコードを必要なときに復号する。
pub fn decode_log(
    bytes: &[u8],
) -> Result<
    (
        Header,
        impl ExactSizeIterator<Item = Result<Record, Error>> + '_,
    ),
    Error,
> {
    let (header, records) = bytes
        .split_at_checked(HEADER_SIZE)
        .ok_or(Error::InvalidLength)?;
    let kind = Header::decode(header)?;
    let (records, tail) = records.as_chunks::<RECORD_SIZE>();
    if !tail.is_empty() {
        return Err(Error::InvalidLength);
    }
    Ok((kind, records.iter().map(|bytes| Record::decode(bytes))))
}
