#![no_std]
#![no_main]

use core::cell::{Cell, RefCell};
use critical_section::Mutex;
use embassy_executor::Executor;
use embedded_hal::spi::SpiBus;
use embedded_hal_bus::spi::RefCellDevice;
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    gpio::{DriveMode, Input, InputConfig, Level, Output, OutputConfig, Pull},
    ledc::{
        LSGlobalClkSource, Ledc, LowSpeed,
        channel::{self, ChannelIFace},
        timer::{self, TimerIFace},
    },
    peripherals::Peripherals,
    spi::{
        Mode,
        master::{Config as SpiConfig, Spi},
    },
    time::{Instant, Rate},
    timer::{OneShotTimer, timg::TimerGroup},
};
use esp_println::println;
use heapless::Deque;
use sensor_core::{Header, Payload, Record, Status};
use sensor_firmware::storage::{self, Logger};
use static_cell::StaticCell;

#[cfg(not(feature = "demo"))]
mod inputs;

esp_bootloader_esp_idf::esp_app_desc!();

static RECORDS: Mutex<RefCell<Deque<Record, 1024>>> = Mutex::new(RefCell::new(Deque::new()));
static LOST: Mutex<Cell<u32>> = Mutex::new(Cell::new(0));

fn now() -> u64 {
    Instant::now().duration_since_epoch().as_micros()
}

fn enqueue(record: Record) {
    critical_section::with(|cs| {
        if RECORDS.borrow(cs).borrow_mut().push_back(record).is_err() {
            let dropped = LOST.borrow(cs);
            dropped.set(dropped.get().saturating_add(1));
        }
    });
}

fn pop() -> Option<Record> {
    critical_section::with(|cs| RECORDS.borrow(cs).borrow_mut().pop_front())
}

#[esp_hal::main]
fn main() -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    static EXECUTOR: StaticCell<Executor> = StaticCell::new();
    EXECUTOR.init(Executor::new()).run(|spawner| {
        spawner.spawn(recorder(p).unwrap());
    })
}

#[derive(Default)]
struct Stats {
    ok: [u32; 7],
    errors: [u32; 7],
    missed: [u32; 7],
    seq: [Option<u32>; 7],
    latest: [i32; 6],
    at_limit: u32,
    valid: u32,
    reads: u32,
    max_sd_us: u64,
}

impl Stats {
    fn add(&mut self, r: Record) {
        let n = r.payload.sensor() as usize - 1;
        if let Some(prev) = self.seq[n].replace(r.seq) {
            self.missed[n] =
                self.missed[n].saturating_add(r.seq.wrapping_sub(prev).saturating_sub(1));
        }
        if r.status == Status::Ok {
            self.ok[n] += 1;
        } else if !matches!(r.status, Status::Initializing | Status::Retrying) {
            self.errors[n] += 1;
        }
        if let Payload::Tsd20 { mm } = r.payload {
            if matches!(
                r.status,
                Status::Ok | Status::OutOfRange | Status::SimulatedFault
            ) {
                self.reads += 1;
                self.at_limit += u32::from(mm == 20_000);
                self.valid += u32::from(r.status == Status::Ok && (50..20_000).contains(&mm));
            }
            #[cfg(all(feature = "usb-csv", not(any(feature = "demo", feature = "usb-live"))))]
            println!("{},{},{},{}", r.seq, r.time_us, mm, r.status as u8);
        }
        if r.status == Status::Ok {
            match r.payload {
                Payload::Tsd20 { mm } => self.latest[0] = mm,
                Payload::Mb1240 { mm } => self.latest[1] = mm,
                Payload::Dps310 { pa_x100, .. } => self.latest[2] = pa_x100,
                Payload::As5600(v) => self.latest[3] = v.raw().into(),
                Payload::Mpu6050(v) => self.latest[4] = v.accel[2],
                Payload::Icm45688p(v) => self.latest[5] = v.accel[2],
                Payload::Sync { utc_us } => {
                    println!("[sync] seq={} us={} utc_us={}", r.seq, r.time_us, utc_us)
                }
            }
        }
    }
    fn report(&mut self, elapsed: u64, sd: bool) {
        let lost = critical_section::with(|cs| LOST.borrow(cs).get());
        let hz = |n: u32| (n as u64 * 1_000_000 + elapsed / 2) / elapsed;
        println!(
            "[status] sd={} sd_max_us={} dropped={} Hz={:?} errors={:?} missed={:?}",
            sd,
            self.max_sd_us,
            lost,
            self.ok.map(hz),
            self.errors,
            self.missed
        );
        println!(
            "[latest] {:?} TSD reads={}Hz without20m={}Hz valid={}/{}",
            self.latest,
            hz(self.reads),
            hz(self.reads - self.at_limit),
            self.valid,
            self.reads
        );
        *self = Self {
            seq: self.seq,
            latest: self.latest,
            ..Self::default()
        };
    }
}

#[embassy_executor::task]
async fn recorder(p: Peripherals) {
    // D0 and D8 require external pull-ups during reset, before firmware runs.
    let sd_cs = Output::new(p.GPIO2, Level::High, OutputConfig::default());
    let imu_cs = Output::new(p.GPIO8, Level::High, OutputConfig::default());
    let button = Input::new(p.GPIO9, InputConfig::default().with_pull(Pull::Up));
    let mut sleep = OneShotTimer::new(TimerGroup::new(p.TIMG0).timer0).into_async();
    let mut ledc = Ledc::new(p.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    let mut pwm_timer = ledc.timer::<LowSpeed>(timer::Number::Timer0);
    pwm_timer
        .configure(timer::config::Config {
            duty: timer::config::Duty::Duty10Bit,
            clock_source: timer::LSClockSource::APBClk,
            frequency: Rate::from_hz(2000),
        })
        .unwrap();
    let mut tone = ledc.channel(channel::Number::Channel0, p.GPIO21);
    tone.configure(channel::config::Config {
        timer: &pwm_timer,
        duty_pct: 0,
        drive_mode: DriveMode::PushPull,
    })
    .unwrap();
    let header = if cfg!(feature = "demo") {
        Header::Demo
    } else {
        Header::Measured
    };
    println!(
        "[boot] S27 {:?}, USB only. Hold B for 0.5s to stop.",
        header
    );
    if cfg!(feature = "no-sync") {
        println!("[boot] SYNC disabled, elapsed time only");
    }
    let config = |frequency| {
        SpiConfig::default()
            .with_mode(Mode::_0)
            .with_frequency(frequency)
    };
    let mut spi = Spi::new(p.SPI2, config(Rate::from_khz(400)))
        .unwrap()
        .with_sck(p.GPIO4)
        .with_miso(p.GPIO5)
        .with_mosi(p.GPIO10);
    sleep.delay_millis_async(20).await;
    SpiBus::write(&mut spi, &[0xff; 10]).unwrap();
    SpiBus::flush(&mut spi).unwrap();
    let bus = RefCell::new(spi);
    let sd = RefCellDevice::new(&bus, sd_cs, Delay::new()).unwrap();
    // Finish SD initialization before the first transaction with the IMU.
    let card = storage::init_card(sd, Delay::new());
    let sd_config = config(Rate::from_mhz(16));
    #[cfg(not(feature = "demo"))]
    let imu_config = config(Rate::from_mhz(4));
    bus.borrow_mut().apply_config(&sd_config).unwrap();
    let mut logger = match card {
        Ok(card) => match Logger::open(card, header) {
            Ok(log) => Some(log),
            Err(e) => {
                println!("[sd] FAT open error {:?}", e);
                None
            }
        },
        Err(e) => {
            println!("[sd] unavailable {:?}", e);
            None
        }
    };

    #[cfg(not(feature = "demo"))]
    let (mut imu, mut imu_spi) = {
        use esp_hal::{
            gpio::Io,
            i2c::master::{Config, I2c, SoftwareTimeout},
            time::Duration,
            timer::PeriodicTimer,
        };
        let i2c = I2c::new(
            p.I2C0,
            Config::default()
                .with_frequency(Rate::from_khz(400))
                .with_software_timeout(SoftwareTimeout::Transaction(Duration::from_millis(3))),
        )
        .unwrap()
        .with_sda(p.GPIO6)
        .with_scl(p.GPIO7);
        let input = InputConfig::default().with_pull(Pull::Down);
        inputs::start(
            Io::new(p.IO_MUX),
            Input::new(p.GPIO3, input),
            (!cfg!(feature = "no-sync")).then(|| Input::new(p.GPIO20, input)),
            PeriodicTimer::new(TimerGroup::new(p.TIMG1).timer0),
            i2c,
        );
        (
            sensor_firmware::icm::Icm::new(),
            RefCellDevice::new(&bus, imu_cs, Delay::new()).unwrap(),
        )
    };
    #[cfg(feature = "demo")]
    let _hold_high = imu_cs;
    let mut last = now();
    #[cfg(feature = "demo")]
    let (origin, mut tick) = (last, 0_u64);
    let mut stats = Stats::default();
    let mut pressed = None;
    let mut stopping = false;
    println!("[order] TSD20 MB1240 DPS310 AS5600 MPU6050 ICM45688P SYNC");
    #[cfg(all(feature = "usb-csv", not(any(feature = "demo", feature = "usb-live"))))]
    println!("seq,time_us,raw_mm,status");
    #[cfg(feature = "usb-live")]
    let mut stream = sensor_firmware::stream::Stream::new(header);
    if logger.is_some() {
        tone.set_duty(20).unwrap()
    }
    let mute_at = last + 60_000;
    let mut muted = false;
    loop {
        let us = now();
        if !muted && us >= mute_at {
            tone.set_duty(0).unwrap();
            muted = true;
        }
        if !stopping {
            if button.is_low() {
                if us - *pressed.get_or_insert(us) >= 500_000 {
                    stopping = true;
                    #[cfg(not(feature = "demo"))]
                    inputs::stop();
                }
            } else {
                pressed = None;
            }
        }
        if !stopping {
            #[cfg(not(feature = "demo"))]
            if imu.ready(us) {
                bus.borrow_mut().apply_config(&imu_config).unwrap();
                // Give the SD card a trailing byte with CS high to release MISO.
                SpiBus::write(&mut *bus.borrow_mut(), &[0xff]).unwrap();
                SpiBus::flush(&mut *bus.borrow_mut()).unwrap();
                imu.poll(&mut imu_spi, now, enqueue);
                bus.borrow_mut().apply_config(&sd_config).unwrap();
            }
            #[cfg(feature = "demo")]
            {
                let elapsed_ms = (us - origin) / 1000;
                for _ in 0..8 {
                    if tick > elapsed_ms {
                        break;
                    }
                    sensor_core::demo::tick(tick, |mut record| {
                        if cfg!(feature = "no-sync")
                            && matches!(record.payload, Payload::Sync { .. })
                        {
                            return;
                        }
                        record.time_us += origin;
                        enqueue(record);
                    });
                    tick += 1;
                }
            }
        }
        let mut drained = false;
        for _ in 0..32 {
            let Some(record) = pop() else {
                drained = true;
                break;
            };
            stats.add(record);
            #[cfg(feature = "usb-live")]
            stream.push(
                record,
                now(),
                logger.is_some(),
                esp_println::Printer::write_bytes,
            );
            if let Some(log) = logger.as_mut() {
                let start = now();
                let result = log.push(record, start);
                stats.max_sd_us = stats.max_sd_us.max(now() - start);
                if let Err(e) = result {
                    println!("[sd] recording aborted {:?}", e);
                    let _ = logger.take().unwrap().finish();
                }
            }
        }
        if let Some(log) = logger.as_mut() {
            let start = now();
            let result = log.tick(start);
            stats.max_sd_us = stats.max_sd_us.max(now() - start);
            if let Err(e) = result {
                println!("[sd] flush failed {:?}", e);
                let _ = logger.take().unwrap().finish();
            }
        }
        #[cfg(feature = "usb-live")]
        stream.tick(
            now(),
            logger.is_some(),
            stopping && drained,
            esp_println::Printer::write_bytes,
        );
        if stopping && drained {
            if let Some(log) = logger.take() {
                match log.finish() {
                    Ok(()) => {
                        println!("[stop] SD closed. Press R to restart.");
                        for _ in 0..2 {
                            tone.set_duty(20).unwrap();
                            sleep.delay_millis_async(80).await;
                            tone.set_duty(0).unwrap();
                            sleep.delay_millis_async(100).await;
                        }
                    }
                    Err(e) => println!("[stop] SD close error {:?}", e),
                }
            } else {
                println!("[stop] no active SD log")
            }
            return;
        }
        let end = now();
        if end - last >= 1_000_000 {
            stats.report(end - last, logger.is_some());
            last = end;
        }
        sleep.delay_micros_async(150).await;
    }
}
