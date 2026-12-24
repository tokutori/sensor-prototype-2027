//! Timer and GPIO interrupt handlers. SPI and FAT operations never run here.
use core::cell::{Cell, RefCell};
use critical_section::Mutex;
use esp_hal::{
    Blocking,
    gpio::{Event, Input, Io},
    handler,
    i2c::master::I2c,
    interrupt::Priority,
    time::Duration,
    timer::PeriodicTimer,
};
use sensor_core::Record;
use sensor_firmware::{
    capture::{self, PulseWidth},
    i2c::Sensors,
};
use static_cell::StaticCell;

use crate::{enqueue, now};

struct Edges {
    pw: Input<'static>,
    sync: Option<Input<'static>>,
    width: PulseWidth,
    next_sync: u32,
}

struct Sampler {
    timer: PeriodicTimer<'static, Blocking>,
    bus: I2c<'static, Blocking>,
    sensors: Sensors,
}
static EDGES: Mutex<RefCell<Option<Edges>>> = Mutex::new(RefCell::new(None));
static DRIVER: Mutex<Cell<Option<&'static mut Sampler>>> = Mutex::new(Cell::new(None));
static PENDING: Mutex<Cell<Option<Record>>> = Mutex::new(Cell::new(None));

pub fn start(
    mut io: Io<'static>,
    mut pw: Input<'static>,
    mut sync: Option<Input<'static>>,
    timer: PeriodicTimer<'static, Blocking>,
    bus: I2c<'static, Blocking>,
) {
    static STORAGE: StaticCell<Sampler> = StaticCell::new();
    let state = STORAGE.init(Sampler {
        timer,
        bus,
        sensors: Sensors::new(),
    });
    io.set_interrupt_handler(gpio_irq);
    state.timer.set_interrupt_handler(sample_irq);
    critical_section::with(|cs| {
        pw.clear_interrupt();
        pw.listen(Event::AnyEdge);
        if let Some(pin) = &mut sync {
            pin.clear_interrupt();
            pin.listen(Event::RisingEdge);
        }
        EDGES.borrow(cs).replace(Some(Edges {
            pw,
            sync,
            width: PulseWidth::default(),
            next_sync: 0,
        }));
        state.timer.start(Duration::from_micros(500)).unwrap();
        state.timer.listen();
        DRIVER.borrow(cs).set(Some(state));
    });
}

#[handler(priority = Priority::Priority3)]
fn gpio_irq() {
    let us = now();
    critical_section::with(|cs| {
        let mut pins = EDGES.borrow(cs).borrow_mut();
        let Some(e) = pins.as_mut() else { return };
        if let Some(pin) = &mut e.sync
            && pin.is_interrupt_set()
        {
            pin.clear_interrupt();
            let record = capture::sync_edge(e.next_sync, us);
            e.next_sync = e.next_sync.wrapping_add(1);
            if let Some(previous) = PENDING.borrow(cs).replace(Some(record)) {
                enqueue(previous);
            }
        }
        if e.pw.is_interrupt_set() {
            e.pw.clear_interrupt();
            if let Some(record) = e.width.edge(e.pw.is_high(), us) {
                enqueue(record);
            }
        }
    });
}

#[handler(priority = Priority::Priority2)]
fn sample_irq() {
    // Only the short pointer exchange is inside a critical section. PW and SYNC
    // have higher priority than the blocking, timeout-limited I2C transactions.
    let Some(s) = critical_section::with(|cs| DRIVER.borrow(cs).take()) else {
        return;
    };
    s.timer.clear_interrupt();
    s.sensors.poll(&mut s.bus, now, enqueue);
    #[cfg(not(feature = "no-sync"))]
    let pending = critical_section::with(|cs| {
        let pulse = PENDING.borrow(cs).get()?;
        // Leave the target a few ms to publish its latched time.
        if now().saturating_sub(pulse.time_us) < 5_000 {
            return None;
        }
        PENDING.borrow(cs).take()
    });
    #[cfg(not(feature = "no-sync"))]
    if let Some(record) = pending {
        #[cfg(feature = "sync-utc")]
        let record = {
            let mut packet = [0; 16];
            if s.bus.write_read(0x42, &[0], &mut packet).is_ok() {
                capture::anchor(record, now(), &packet)
            } else {
                record
            }
        };
        enqueue(record);
    }
    critical_section::with(|cs| DRIVER.borrow(cs).set(Some(s)));
}

pub fn stop() {
    let driver = critical_section::with(|cs| {
        let mut driver = DRIVER.borrow(cs).take();
        if let Some(s) = driver.as_mut() {
            s.timer.unlisten();
            s.timer.clear_interrupt();
            let _ = s.timer.cancel();
        }
        if let Some(mut e) = EDGES.borrow(cs).borrow_mut().take() {
            if let Some(pin) = &mut e.sync {
                pin.unlisten();
            }
            e.pw.unlisten();
        }
        if let Some(record) = PENDING.borrow(cs).take() {
            enqueue(record)
        }
        driver
    });
    if let Some(s) = driver
        && let Err(status) = s.sensors.stop(&mut s.bus)
    {
        esp_println::println!("[stop] TSD20 laser off unconfirmed {:?}", status);
    }
}
