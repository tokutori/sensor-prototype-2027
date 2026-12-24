//! ICM-45688-P。4 線 SPI、モード 0、MSB first、CS は Low で選択する。
//! TDK の icm456xx 共通 HAL（ICM45688P、WHO_AM_I = 0xe7）に従う。
//! https://github.com/tdk-invn-oss/zephyr.hal_tdk/tree/330218a1f25cd58eab3b81eda7510e73525c2e76/icm456xx

use embedded_hal::spi::{Operation, SpiDevice};
use sensor_core::{Imu, Payload, Record, Status, TimeSource};

const WHO_AM_I: u8 = 0x72;
const PWR_MGMT0: u8 = 0x10;
const FIFO_COUNT: u8 = 0x12;
const FIFO_DATA: u8 = 0x14;
const INT1_STATUS0: u8 = 0x19;
const ACCEL_CONFIG0: u8 = 0x1b;
const GYRO_CONFIG0: u8 = 0x1c;
const FIFO_CONFIG0: u8 = 0x1d;
const FIFO_CONFIG3: u8 = 0x21;
const FIFO_CONFIG4: u8 = 0x22;
const TMST_WOM_CONFIG: u8 = 0x23;
const INTF_CONFIG1_OVRD: u8 = 0x2d;
const DRIVE_CONFIG0: u8 = 0x32;
const IREG_ADDR: u8 = 0x7c;
const IREG_DATA: u8 = 0x7e;
const REG_MISC2: u8 = 0x7f;
const SREG_CTRL: u16 = 0xa267;
const SMC_CONTROL_0: u16 = 0xa258;

const PERIOD_US: u64 = 1_250;
const FRAME_LEN: usize = 16;
const BATCH: usize = 8;
const RETRY_US: u64 = 500_000;
const EMPTY: Imu = Imu {
    accel: [0; 3],
    gyro: [0; 3],
};

fn read(spi: &mut impl SpiDevice<u8>, reg: u8, buf: &mut [u8]) -> Result<(), Status> {
    spi.transaction(&mut [Operation::Write(&[reg | 0x80]), Operation::Read(buf)])
        .map_err(|_| Status::CommunicationError)
}

fn byte(spi: &mut impl SpiDevice<u8>, reg: u8) -> Result<u8, Status> {
    let mut data = [0];
    read(spi, reg, &mut data)?;
    Ok(data[0])
}

fn write(spi: &mut impl SpiDevice<u8>, data: &[u8]) -> Result<(), Status> {
    spi.write(data).map_err(|_| Status::CommunicationError)
}

fn identify(spi: &mut impl SpiDevice<u8>) -> Result<(), Status> {
    match byte(spi, WHO_AM_I)? {
        0xe7 => Ok(()),
        0 | 0xff => Err(Status::CommunicationError),
        _ => Err(Status::WrongId),
    }
}

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Probe,
    Reset {
        drive: u8,
        interface: u8,
    },
    Endian,
    StartSensors,
    ReadClock,
    WriteClock(u8),
    Enable,
    Stream,
}

#[derive(Default)]
pub struct Icm {
    phase: Phase,
    due: u64,
    seq: u32,
    big_endian: bool,
    last: Option<(u16, u64)>,
    last_data_us: u64,
}

impl Icm {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ready(&self, now_us: u64) -> bool {
        now_us >= self.due
    }

    /// 計測ループから繰り返し呼ぶ。待機中は SPI にアクセスしない。
    pub fn poll(
        &mut self,
        spi: &mut impl SpiDevice<u8>,
        now: impl Fn() -> u64,
        mut emit: impl FnMut(Record),
    ) {
        let start = now();
        if !self.ready(start) {
            return;
        }
        match self.step(spi, start, &mut emit) {
            Ok((phase, wait)) => {
                self.phase = phase;
                self.due = now().saturating_add(wait);
            }
            Err(status) => {
                emit(self.record(start, TimeSource::ReadStart, status, EMPTY));
                self.phase = Phase::Probe;
                self.last = None;
                self.due = now().saturating_add(RETRY_US);
            }
        }
    }

    fn record(&mut self, time_us: u64, source: TimeSource, status: Status, imu: Imu) -> Record {
        let seq = self.seq;
        self.seq = seq.wrapping_add(1);
        Record {
            time_us,
            seq,
            source,
            status,
            payload: Payload::Icm45688p(imu),
        }
    }

    // 第 2 戻り値は次の操作までの最短時間（µs）。間接レジスタには 4 µs の間隔を置く。
    fn step(
        &mut self,
        spi: &mut impl SpiDevice<u8>,
        start: u64,
        emit: &mut impl FnMut(Record),
    ) -> Result<(Phase, u64), Status> {
        match self.phase {
            Phase::Probe => {
                identify(spi)?;
                let drive = (byte(spi, DRIVE_CONFIG0)? & !0x0e) | 0x04; // SPI slew 10 ns
                let interface = byte(spi, INTF_CONFIG1_OVRD)?;
                write(spi, &[REG_MISC2, 0x02])?;
                Ok((Phase::Reset { drive, interface }, 1_000))
            }
            Phase::Reset { drive, interface } => {
                write(spi, &[DRIVE_CONFIG0, drive])?;
                write(spi, &[INTF_CONFIG1_OVRD, interface])?;
                if byte(spi, INT1_STATUS0)? & 0x80 == 0 {
                    return Err(Status::ReadError);
                }
                identify(spi)?;
                let [hi, lo] = SREG_CTRL.to_be_bytes();
                write(spi, &[IREG_ADDR, hi, lo])?;
                Ok((Phase::Endian, 4))
            }
            Phase::Endian => {
                self.big_endian = byte(spi, IREG_DATA)? & 2 != 0;
                // ODR = 6（800 Hz）、FS = 1（±16 g、±2000 °/s）。
                write(spi, &[ACCEL_CONFIG0, 0x16, 0x16])?;
                write(spi, &[PWR_MGMT0, 0x0f])?;
                Ok((Phase::StartSensors, 70_000))
            }
            Phase::StartSensors => {
                if byte(spi, PWR_MGMT0)? & 0x0f != 0x0f
                    || byte(spi, ACCEL_CONFIG0)? & 0x7f != 0x16
                    || byte(spi, GYRO_CONFIG0)? != 0x16
                {
                    return Err(Status::ReadError);
                }
                let [hi, lo] = SMC_CONTROL_0.to_be_bytes();
                write(spi, &[IREG_ADDR, hi, lo])?;
                Ok((Phase::ReadClock, 4))
            }
            Phase::ReadClock => Ok((Phase::WriteClock(byte(spi, IREG_DATA)? | 1), 4)),
            Phase::WriteClock(value) => {
                let [hi, lo] = SMC_CONTROL_0.to_be_bytes();
                write(spi, &[IREG_ADDR, hi, lo, value])?;
                Ok((Phase::Enable, 4))
            }
            Phase::Enable => {
                // 非圧縮 16 B、絶対時刻 16 µs 単位。AN-000364 の FIFO 深さを採用。
                let clock = (byte(spi, TMST_WOM_CONFIG)? & !0x40) | 0x20;
                write(spi, &[TMST_WOM_CONFIG, clock])?;
                write(spi, &[FIFO_CONFIG3, 0])?;
                write(spi, &[FIFO_CONFIG0, 0x1e])?;
                let flags = (byte(spi, FIFO_CONFIG4)? & !4) | 2;
                write(spi, &[FIFO_CONFIG3, 0x06, flags])?;
                write(spi, &[FIFO_CONFIG0, 0x5e])?;
                write(spi, &[FIFO_CONFIG3, 0x07])?;
                self.last_data_us = start;
                Ok((Phase::Stream, PERIOD_US))
            }
            Phase::Stream => self.drain(spi, start, emit),
        }
    }

    fn word(&self, bytes: [u8; 2]) -> u16 {
        if self.big_endian {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        }
    }

    fn drain(
        &mut self,
        spi: &mut impl SpiDevice<u8>,
        start: u64,
        emit: &mut impl FnMut(Record),
    ) -> Result<(Phase, u64), Status> {
        // AN-000364 §2.2 に従い、連続して読んだ 2 回目のフレーム数を使う。
        let mut count = [0; 2];
        read(spi, FIFO_COUNT, &mut count)?;
        read(spi, FIFO_COUNT, &mut count)?;
        let count = usize::from(self.word(count));
        if count == 0 {
            if start.saturating_sub(self.last_data_us) > 100_000 {
                identify(spi)?;
                return Err(Status::ReadError);
            }
            return Ok((Phase::Stream, PERIOD_US / 2));
        }
        if count > 256 || byte(spi, INT1_STATUS0)? & 1 != 0 {
            return Err(Status::ReadError);
        }
        let mut buf = [0; FRAME_LEN * BATCH];
        let batch = &mut buf[..count.min(BATCH) * FRAME_LEN];
        read(spi, FIFO_DATA, batch)?;
        self.last_data_us = start;
        for (i, frame) in batch.as_chunks::<FRAME_LEN>().0.iter().enumerate() {
            // 拡張・高分解能フレームを除外し、加速度、角速度、タイムスタンプを確認。
            if frame[0] & 0xfc != 0x68 {
                return Err(Status::ReadError);
            }
            let tick = self.word([frame[14], frame[15]]);
            // 最初の時刻だけ FIFO 残数から推定し、以後は IMU のカウンタ差を使う。
            let time = if let Some((prev_tick, prev_us)) = self.last {
                let delta = u64::from(tick.wrapping_sub(prev_tick)) * 16;
                if !(PERIOD_US / 2..PERIOD_US * 3 / 2).contains(&delta) {
                    return Err(Status::ReadError);
                }
                prev_us.saturating_add(delta).min(start)
            } else {
                start.saturating_sub((count - i - 1) as u64 * PERIOD_US)
            };
            self.last = Some((tick, time));
            let axis = |j: usize| i32::from(self.word([frame[j], frame[j + 1]]) as i16);
            let imu = Imu {
                accel: [axis(1), axis(3), axis(5)],
                gyro: [axis(7), axis(9), axis(11)],
            };
            let status = if imu.accel.iter().chain(&imu.gyro).any(|&v| v == -32768) {
                Status::ReadError
            } else {
                Status::Ok
            };
            emit(self.record(time, TimeSource::Fifo, status, imu));
        }
        Ok((Phase::Stream, if count > BATCH { 0 } else { PERIOD_US }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_hal::spi::{ErrorKind, ErrorType};

    struct Device {
        regs: [u8; 128],
        fifo: [u8; FRAME_LEN * BATCH],
        counts: [u16; 2],
        writes: usize,
        reads: usize,
        fail: bool,
    }

    impl Device {
        fn new() -> Self {
            let mut regs = [0; 128];
            regs[0x72] = 0xe7;
            regs[0x19] = 0x80;
            Self {
                regs,
                fifo: [0; FRAME_LEN * BATCH],
                counts: [0, 0],
                writes: 0,
                reads: 0,
                fail: false,
            }
        }
    }

    impl ErrorType for Device {
        type Error = ErrorKind;
    }

    impl SpiDevice<u8> for Device {
        fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), ErrorKind> {
            if self.fail {
                return Err(ErrorKind::Other);
            }
            match ops {
                [Operation::Write(data)] => {
                    let start = usize::from(data[0]);
                    self.writes += 1;
                    self.regs[start..start + data.len() - 1].copy_from_slice(&data[1..]);
                }
                [Operation::Write(cmd), Operation::Read(data)] => {
                    assert_eq!(cmd.len(), 1);
                    let addr = cmd[0];
                    self.reads += 1;
                    assert_ne!(addr & 0x80, 0);
                    match addr {
                        0x92 => {
                            data.copy_from_slice(&self.counts[0].to_le_bytes());
                            self.counts[0] = self.counts[1];
                        }
                        0x94 => data.copy_from_slice(&self.fifo[..data.len()]),
                        _ => data[0] = self.regs[usize::from(addr & 0x7f)],
                    }
                }
                _ => panic!("unexpected SPI transfer"),
            }
            Ok(())
        }
    }

    #[test]
    fn other_part_never_receives_a_write_and_probe_is_rate_limited() {
        let mut spi = Device::new();
        spi.regs[0x72] = 0xe9;
        let mut icm = Icm::new();
        icm.poll(&mut spi, || 0, |r| assert_eq!(r.status, Status::WrongId));
        icm.poll(&mut spi, || 499_999, |_| panic!());
        assert_eq!((spi.reads, spi.writes), (1, 0));
        spi.fail = true;
        icm.poll(
            &mut spi,
            || 500_000,
            |r| assert_eq!(r.status, Status::CommunicationError),
        );
        assert_eq!(spi.writes, 0);
    }

    #[test]
    fn startup_double_count_and_fifo_timestamp_rollover() {
        let mut spi = Device::new();
        let mut icm = Icm::new();
        for us in [0, 999, 1000, 1004, 71004, 71008, 71012, 71016] {
            icm.poll(&mut spi, || us, |_| panic!());
        }
        assert_eq!(&spi.regs[0x1b..=0x1d], &[0x16, 0x16, 0x5e]);
        assert_eq!(&spi.regs[0x21..=0x23], &[7, 2, 0x20]);
        assert_eq!(spi.regs[0x10], 0x0f);
        spi.counts = [99, 2];
        for (index, tick) in [65530u16, 72].into_iter().enumerate() {
            let start = index * 16;
            spi.fifo[start..start + 14]
                .copy_from_slice(&[0x68, 0xff, 0xff, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 55]);
            spi.fifo[start + 14..start + 16].copy_from_slice(&tick.to_le_bytes());
        }
        let mut total = 0;
        icm.poll(
            &mut spi,
            || 80_000,
            |r| {
                assert_eq!(r.status, Status::Ok);
                assert_eq!(r.seq, total);
                assert_eq!(r.time_us, 78_750 + u64::from(total) * 1248);
                assert_eq!(r.source, TimeSource::Fifo);
                assert_eq!(
                    r.payload,
                    Payload::Icm45688p(Imu {
                        accel: [-1, 2, 3],
                        gyro: [4, 5, 6]
                    })
                );
                total += 1;
            },
        );
        assert_eq!(total, 2);
    }

    #[test]
    fn bounded_big_endian_batch_and_invalid_data() {
        let mut spi = Device::new();
        spi.counts = [0, 9u16.swap_bytes()];
        for (i, frame) in spi.fifo.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            frame[0] = 0x68;
            frame[1..3].copy_from_slice(&(-1025i16).to_be_bytes());
            frame[14..].copy_from_slice(&(78 * i as u16).to_be_bytes());
        }
        spi.fifo[7] = 0x80;
        let mut icm = Icm {
            phase: Phase::Stream,
            big_endian: true,
            ..Icm::new()
        };
        icm.poll(
            &mut spi,
            || 200_000,
            |r| {
                let Payload::Icm45688p(imu) = r.payload else {
                    panic!()
                };
                assert_eq!(imu.accel[0], -1025);
                assert_eq!(
                    r.status,
                    if r.seq == 0 {
                        Status::ReadError
                    } else {
                        Status::Ok
                    }
                );
            },
        );
        assert_eq!(icm.seq, 8);
        assert_eq!(icm.due, 200_000);
    }

    #[test]
    fn bad_header_and_stale_fifo_force_reinitialization() {
        for count in [0, 1, 257] {
            let mut spi = Device::new();
            spi.counts = [count, count];
            let mut icm = Icm {
                phase: Phase::Stream,
                ..Icm::new()
            };
            icm.poll(
                &mut spi,
                || 200_000,
                |r| assert_eq!(r.status, Status::ReadError),
            );
            assert_eq!(icm.seq, 1);
            assert!(matches!(icm.phase, Phase::Probe));
        }
    }
}
