//! Infineon DPS310 データシート v1.2、4.9節と表9の補償式。
use super::{Device, Sample, check_id, read, write};
use embedded_hal::i2c::I2c;
use sensor_core::{Payload, Status};

const ADDR: u8 = 0x77;

pub(super) struct Dps310 {
    calibration: Option<Calibration>,
}

impl Dps310 {
    pub(super) const fn new() -> Self {
        Self { calibration: None }
    }
}

impl Device for Dps310 {
    const PERIOD: u64 = 125_000;
    const STARTUP: u64 = 50_000;
    const EMPTY: Payload = Payload::Dps310 {
        pa_x100: 0,
        celsius_x100: 0,
    };

    fn configure(&mut self, bus: &mut impl I2c) -> Result<u64, Status> {
        check_id(bus, ADDR, 0x0d, 0x10)?;
        if read::<1>(bus, ADDR, 0x08)?[0] & 0xc0 != 0xc0 {
            return Err(Status::Initializing);
        }
        // 再初期化時も測定を停止してから各レジスタを変更する。
        write(bus, ADDR, &[0x08, 0])?;
        let source = read::<1>(bus, ADDR, 0x28)?[0] & 0x80;
        let calibration = Calibration::parse(read(bus, ADDR, 0x10)?)?;
        // 気圧8 Hz・64倍、温度8 Hz・1倍。変換時間は合計108 ms/125 ms。
        write(bus, ADDR, &[0x06, 0x36])?;
        write(bus, ADDR, &[0x07, source | 0x30])?;
        write(bus, ADDR, &[0x09, 0x04])?; // P_SHIFT
        write(bus, ADDR, &[0x08, 0x07])?; // 気圧・温度を連続測定
        self.calibration = Some(calibration);
        Ok(Self::PERIOD)
    }

    fn sample(&self, bus: &mut impl I2c) -> Sample {
        let [mode] = read(bus, ADDR, 0x08)?;
        if mode & 0x07 != 0x07 {
            return Err(Status::ReadError);
        }
        if mode & 0x30 != 0x30 {
            return Err(Status::Retrying);
        }
        let coeff = self.calibration.as_ref().ok_or(Status::Initializing)?;
        let values = read(bus, ADDR, 0x00)?;
        Ok((coeff.compensate(values), Status::Ok))
    }
}

struct Calibration {
    c0: f64,
    c1: f64,
    c00: f64,
    c10: f64,
    c01: f64,
    c11: f64,
    c20: f64,
    c21: f64,
    c30: f64,
}

// 右詰めの2の補数を指定したビット幅から符号拡張する。
fn signed(value: u32, width: u32) -> f64 {
    let shift = 32 - width;
    f64::from(((value << shift) as i32) >> shift)
}

fn be24(high: u8, middle: u8, low: u8) -> u32 {
    u32::from_be_bytes([0, high, middle, low])
}

impl Calibration {
    fn parse(b: [u8; 18]) -> Result<Self, Status> {
        if b == [0; 18] || b == [0xff; 18] {
            return Err(Status::ReadError);
        }
        let temp = be24(b[0], b[1], b[2]);
        let word = |i: usize| f64::from(i16::from_be_bytes([b[i], b[i + 1]]));
        Ok(Self {
            c0: signed(temp >> 12, 12),
            c1: signed(temp, 12),
            c00: signed(be24(b[3], b[4], b[5]) >> 4, 20),
            c10: signed(be24(b[5], b[6], b[7]), 20),
            c01: word(8),
            c11: word(10),
            c20: word(12),
            c21: word(14),
            c30: word(16),
        })
    }

    fn compensate(&self, [p2, p1, p0, t2, t1, t0]: [u8; 6]) -> Payload {
        let p = signed(be24(p2, p1, p0), 24) / 1_040_384.0;
        let t = signed(be24(t2, t1, t0), 24) / 524_288.0;
        let pa = self.c00
            + p * (self.c10 + p * (self.c20 + p * self.c30))
            + t * (self.c01 + p * (self.c11 + p * self.c21));
        let celsius = 0.5 * self.c0 + self.c1 * t;
        let hundredths = |x: f64| (x * 100.0 + if x < 0.0 { -0.5 } else { 0.5 }) as i32;
        Payload::Dps310 {
            pa_x100: hundredths(pa),
            celsius_x100: hundredths(celsius),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_coefficients_and_negative_temperature() {
        // c0=-3, c1=10, c00=100000, c10=-25000, c01..c30=1,-2,3,-4,5
        let coeff = Calibration::parse([
            0xff, 0xd0, 10, 0x18, 0x6a, 0x0f, 0x9e, 0x58, 0, 1, 0xff, 0xfe, 0, 3, 0xff, 0xfc, 0, 5,
        ])
        .unwrap();
        // p=1, t=-0.5。気圧 100000 - 25000 + 3 + 5 + 2.5 Pa。
        let result = coeff.compensate([0x0f, 0xe0, 0x00, 0xfc, 0, 0]);
        assert_eq!(
            result,
            Payload::Dps310 {
                pa_x100: 7_501_050,
                celsius_x100: -650
            }
        );
    }

    #[test]
    fn sign_extension_and_empty_memory() {
        for bits in [12, 20, 24] {
            assert_eq!(signed(1 << (bits - 1), bits), -f64::from(1 << (bits - 1)));
            assert_eq!(signed(u32::MAX, bits), -1.0);
        }
        assert!(Calibration::parse([0; 18]).is_err());
        assert!(Calibration::parse([255; 18]).is_err());
    }
}
