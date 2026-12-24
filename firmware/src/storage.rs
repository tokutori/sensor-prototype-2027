//! MBR の第1パーティション (FAT16/FAT32) に S27 ログを新規作成する。
//! カードアクセスは同期処理。取得タスクと分離し、停止時は必ず finish を呼ぶ。

use core::fmt::Debug;
use embedded_hal::{delay::DelayNs, spi::SpiDevice};
use embedded_sdmmc::{
    BlockDevice, Error as FatError, MAX_FILE_SIZE, Mode, RawDirectory, RawFile, RawVolume, SdCard,
    SdCardError, TimeSource, Timestamp, VolumeIdx, VolumeManager,
};
use sensor_core::{Header, RECORD_SIZE, Record};

const BATCH_BYTES: usize = RECORD_SIZE * 64;
const SYNC_US: u64 = 1_000_000;
const LAST_NUMBER: u32 = 99_999;

/// 両方の CS が High の状態で 74 クロック以上送ってから低速で呼ぶ。
/// 成功後は呼び出し元で SPI 周波数を切り替えられる。
pub fn init_card<S: SpiDevice<u8>, D: DelayNs>(
    spi: S,
    delay: D,
) -> Result<SdCard<S, D>, SdCardError> {
    let card = SdCard::new(spi, delay);
    card.num_bytes()?; // new だけではカードは初期化されない。
    Ok(card)
}

struct NoRtc;
impl TimeSource for NoRtc {
    fn get_timestamp(&self) -> Timestamp {
        // FAT 日時は 1980-01-01 固定。測定時刻・同期点は S27 の各レコードに格納する。
        Timestamp::from_fat(0x0021, 0)
    }
}

type Fat<B> = VolumeManager<B, NoRtc, 1, 1, 1>;

#[derive(Debug)]
pub enum Error<E: Debug> {
    Fat(FatError<E>),
    NamesExhausted,
    FileTooLarge,
    PreviousFailure,
}
impl<E: Debug> From<FatError<E>> for Error<E> {
    fn from(error: FatError<E>) -> Self {
        Self::Fat(error)
    }
}

fn create_file<B: BlockDevice>(
    fat: &Fat<B>,
    root: RawDirectory,
) -> Result<(RawFile, [u8; 12]), Error<B::Error>> {
    // ファイル数が増えても起動時の探索が二次時間にならないよう、まず最大番号を探す。
    let mut highest = 0;
    fat.iterate_dir(root, |entry| {
        let base = entry.name.base_name();
        if entry.name.extension() == b"S27"
            && base.len() == 8
            && base.starts_with(b"LOG")
            && base[3..].iter().all(u8::is_ascii_digit)
        {
            let number = base[3..]
                .iter()
                .fold(0, |n, &b| n * 10 + u32::from(b - b'0'));
            highest = highest.max(number);
        }
    })?;
    for i in 0..LAST_NUMBER {
        let mut number = (highest + i) % LAST_NUMBER + 1;
        let mut name = *b"LOG00000.S27";
        for digit in name[3..8].iter_mut().rev() {
            *digit += (number % 10) as u8;
            number /= 10;
        }
        let path = core::str::from_utf8(&name).map_err(|_| FatError::ConversionError)?;
        match fat.open_file_in_dir(root, path, Mode::ReadWriteCreate) {
            Ok(file) => return Ok((file, name)),
            Err(FatError::FileAlreadyExists) => continue,
            Err(err) => return Err(err.into()),
        }
    }
    Err(Error::NamesExhausted)
}

#[must_use = "停止時に finish() で未保存のデータとファイル長を書き込む"]
pub struct Logger<B: BlockDevice> {
    fat: Fat<B>,
    volume: RawVolume,
    file: RawFile,
    name: [u8; 12],
    buffer: [u8; BATCH_BYTES],
    used: usize,
    dirty_since: Option<u64>,
    failed: bool,
}

impl<B: BlockDevice> Logger<B> {
    /// ルートに LOG00001.S27 から連番で作成し、ヘッダーを直ちに確定する。
    pub fn open(card: B, header: Header) -> Result<Self, Error<B::Error>> {
        let fat = Fat::new_with_limits(card, NoRtc, 0);
        let volume = fat.open_raw_volume(VolumeIdx(0))?;
        let root = fat.open_root_dir(volume)?;
        let (file, name) = create_file(&fat, root)?;
        fat.close_dir(root)?;
        fat.write(file, &header.encode())?;
        fat.flush_file(file)?;
        let logger = Self {
            fat,
            volume,
            file,
            name,
            buffer: [0; BATCH_BYTES],
            used: 0,
            dirty_since: None,
            failed: false,
        };
        #[cfg(target_arch = "riscv32")]
        esp_println::println!("[sd] created {}", logger.name());
        Ok(logger)
    }

    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name).unwrap_or_default()
    }

    /// now_us は書き込み側の単調時刻。キューに滞留した測定値の time_us は変更しない。
    pub fn push(&mut self, record: Record, now_us: u64) -> Result<(), Error<B::Error>> {
        if self.failed {
            return Err(Error::PreviousFailure);
        }
        let end = self.used + RECORD_SIZE;
        self.buffer[self.used..end].copy_from_slice(&record.encode());
        self.used = end;
        self.dirty_since.get_or_insert(now_us);
        if self.used == BATCH_BYTES {
            self.write_batch()?;
        }
        self.tick(now_us)
    }

    /// 無入力の間も定期的に呼ぶ。先頭の未確定レコードから1秒でファイル長を更新する。
    pub fn tick(&mut self, now_us: u64) -> Result<(), Error<B::Error>> {
        if self.failed {
            return Err(Error::PreviousFailure);
        }
        if self
            .dirty_since
            .is_some_and(|since| now_us.saturating_sub(since) >= SYNC_US)
        {
            self.write_batch()?;
            self.failed = true;
            self.fat.flush_file(self.file)?;
            self.failed = false;
            self.dirty_since = None;
        }
        Ok(())
    }

    fn write_batch(&mut self) -> Result<(), Error<B::Error>> {
        if self.failed {
            return Err(Error::PreviousFailure);
        }
        if self.used == 0 {
            return Ok(());
        }
        // 書込途中に障害が起きると先頭の一部だけが転送され得る。同じ塊の再送を禁止する。
        self.failed = true;
        if self.fat.file_offset(self.file)? > MAX_FILE_SIZE - self.used as u32 {
            return Err(Error::FileTooLarge);
        }
        self.fat.write(self.file, &self.buffer[..self.used])?;
        self.used = 0;
        self.failed = false;
        Ok(())
    }

    /// 残りを書き込み、close_file 内の flush とボリュームのクローズも確認する。
    pub fn finish(mut self) -> Result<(), Error<B::Error>> {
        let result = self.write_batch();
        let close = self.fat.close_file(self.file);
        let unmount = self.fat.close_volume(self.volume);
        result?;
        close?;
        unmount?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::{Cell, RefCell};
    use embedded_sdmmc::{Block, BlockCount, BlockIdx};
    use sensor_core::{Payload, Status, TimeSource as Source, decode_log};

    // FAT16。テストでアクセスする先頭64セクターだけをメモリ上に用意する。
    struct Disk {
        blocks: RefCell<[Block; 64]>,
        reject_writes: Cell<bool>,
    }

    impl Disk {
        fn new() -> Self {
            let mut b: [Block; 64] = core::array::from_fn(|_| Block::new());
            // MBR のパーティション1は LBA 1 から 5000 セクター。
            b[0][450] = 0x06;
            b[0][454..458].copy_from_slice(&1u32.to_le_bytes());
            b[0][458..462].copy_from_slice(&5000u32.to_le_bytes());
            b[0][510..].copy_from_slice(&[0x55, 0xaa]);
            // 512 B/sector、1 sector/cluster、予約1、FAT 20 sectors ×2、ルート64件。
            b[1][11..13].copy_from_slice(&512u16.to_le_bytes());
            b[1][13..19].copy_from_slice(&[1, 1, 0, 2, 64, 0]);
            b[1][19..21].copy_from_slice(&5000u16.to_le_bytes());
            b[1][21..24].copy_from_slice(&[0xf8, 20, 0]);
            b[1][510..].copy_from_slice(&[0x55, 0xaa]);
            for index in [2, 22] {
                b[index][..4].copy_from_slice(&[0xf8, 0xff, 0xff, 0xff]);
            }
            Self {
                blocks: RefCell::new(b),
                reject_writes: Cell::new(false),
            }
        }

        fn read_log(&self, name: &str, buf: &mut [u8]) -> usize {
            let fs = Fat::new_with_limits(self, NoRtc, 0);
            let volume = fs.open_volume(VolumeIdx(0)).unwrap();
            let root = volume.open_root_dir().unwrap();
            let file = root.open_file_in_dir(name, Mode::ReadOnly).unwrap();
            file.read(buf).unwrap()
        }
    }

    impl BlockDevice for &Disk {
        type Error = ();
        fn read(&self, blocks: &mut [Block], start: BlockIdx) -> Result<(), ()> {
            let n = start.0 as usize;
            blocks.clone_from_slice(self.blocks.borrow().get(n..n + blocks.len()).ok_or(())?);
            Ok(())
        }
        fn write(&self, blocks: &[Block], start: BlockIdx) -> Result<(), ()> {
            if self.reject_writes.get() {
                return Err(());
            }
            let n = start.0 as usize;
            self.blocks
                .borrow_mut()
                .get_mut(n..n + blocks.len())
                .ok_or(())?
                .clone_from_slice(blocks);
            Ok(())
        }
        fn num_blocks(&self) -> Result<BlockCount, ()> {
            Ok(BlockCount(5001))
        }
    }

    fn sample(seq: u32) -> Record {
        Record {
            time_us: u64::from(seq) * 5000,
            seq,
            status: Status::Ok,
            source: Source::ReadStart,
            payload: Payload::Tsd20 { mm: 1234 },
        }
    }

    #[test]
    fn reused_number_range_never_replaces_an_existing_file() {
        let disk = Disk::new();
        let mut logger = Logger::open(&disk, Header::Measured).unwrap();
        logger.push(sample(0), 0).unwrap();
        logger.tick(SYNC_US).unwrap();
        let mut first = [0; 48];
        assert_eq!(disk.read_log(logger.name(), &mut first), first.len());
        logger.finish().unwrap();

        // 番号の上限を示す空ファイルを追加。1番に戻ると既存名と衝突する。
        let fs = Fat::new_with_limits(&disk, NoRtc, 0);
        let volume = fs.open_volume(VolumeIdx(0)).unwrap();
        let root = volume.open_root_dir().unwrap();
        root.open_file_in_dir("LOG99999.S27", Mode::ReadWriteCreate)
            .unwrap()
            .close()
            .unwrap();
        root.close().unwrap();
        volume.close().unwrap();

        let next = Logger::open(&disk, Header::Demo).unwrap();
        assert_eq!(next.name(), "LOG00002.S27");
        next.finish().unwrap();
        let mut after = [0; 48];
        assert_eq!(disk.read_log("LOG00001.S27", &mut after), first.len());
        assert_eq!(first, after);
    }

    #[test]
    fn batch_sync_stop_and_reopen() {
        let disk = Disk::new();
        let mut buf = [0; 4096];
        let mut logger = Logger::open(&disk, Header::Measured).unwrap();
        assert_eq!(logger.name(), "LOG00001.S27");
        for seq in 0..64 {
            logger.push(sample(seq), 100 + u64::from(seq)).unwrap()
        }
        assert_eq!(logger.used, 0);
        logger.tick(SYNC_US + 99).unwrap();
        assert_eq!(disk.read_log(logger.name(), &mut buf), 8);
        logger.tick(SYNC_US + 100).unwrap();
        assert_eq!(disk.read_log(logger.name(), &mut buf), 8 + 64 * RECORD_SIZE);
        logger.push(sample(64), SYNC_US + 200).unwrap();
        logger.finish().unwrap();

        let next = Logger::open(&disk, Header::Demo).unwrap();
        assert_eq!(next.name(), "LOG00002.S27");
        next.finish().unwrap();
        let n = disk.read_log("LOG00001.S27", &mut buf);
        let (header, mut records) = decode_log(&buf[..n]).unwrap();
        assert_eq!(header, Header::Measured);
        assert!(records.by_ref().eq((0..65).map(|i| Ok(sample(i)))));
        let mut header = [0; 8];
        assert_eq!(disk.read_log("LOG00002.S27", &mut header), 8);
        assert_eq!(header, Header::Demo.encode());
    }

    #[test]
    fn demo_across_multiple_batches_preserves_every_record() {
        let disk = Disk::new();
        let mut logger = Logger::open(&disk, Header::Demo).unwrap();
        let mut expected = [0; 8192];
        expected[..8].copy_from_slice(&Header::Demo.encode());
        let mut size = 8;
        for ms in 0..50 {
            sensor_core::demo::tick(ms, |record| {
                logger.push(record, record.time_us).unwrap();
                expected[size..size + RECORD_SIZE].copy_from_slice(&record.encode());
                size += RECORD_SIZE;
            });
        }
        logger.finish().unwrap();
        let mut actual = [0; 8192];
        assert_eq!(disk.read_log("LOG00001.S27", &mut actual), size);
        assert_eq!(&expected[..size], &actual[..size]);
    }

    #[test]
    fn failure_stops_writer_without_replaying_records() {
        let disk = Disk::new();
        let mut logger = Logger::open(&disk, Header::Measured).unwrap();
        logger.push(sample(0), 0).unwrap();
        disk.reject_writes.set(true);
        assert!(matches!(
            logger.tick(SYNC_US),
            Err(Error::Fat(FatError::DeviceError(())))
        ));
        assert!(matches!(
            logger.push(sample(1), SYNC_US),
            Err(Error::PreviousFailure)
        ));
        assert!(matches!(logger.finish(), Err(Error::PreviousFailure)));
    }

    #[test]
    fn stop_reports_metadata_error() {
        let disk = Disk::new();
        let mut logger = Logger::open(&disk, Header::Measured).unwrap();
        for seq in 0..64 {
            logger.push(sample(seq), u64::from(seq)).unwrap()
        }
        disk.reject_writes.set(true);
        assert!(matches!(
            logger.finish(),
            Err(Error::Fat(FatError::DeviceError(())))
        ));
    }
}
