use sensor_core::{
    Angle12, Error, Header, Imu, Payload, RECORD_SIZE, Record, Sensor, Status, TimeSource,
    decode_log,
};

fn sample(payload: Payload) -> Record {
    Record {
        time_us: 0x0807060504030201,
        seq: 0x0c0b0a09,
        status: Status::Ok,
        source: TimeSource::InterruptEdge,
        payload,
    }
}

#[test]
fn wire_bytes_are_little_endian() {
    let record = Record {
        status: Status::OutOfRange,
        ..sample(Payload::Tsd20 { mm: 50000 })
    };
    let expected = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 1, 1, 1, 0, 0x50, 0xc3, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(record.encode(), expected);
    assert_eq!(Record::decode(&expected), Ok(record));
}

#[test]
fn sensor_ids_axis_order_and_signed_values() {
    let imu = Imu {
        accel: [i32::MIN, -2, 3],
        gyro: [4, -5, i32::MAX],
    };
    let payloads = [
        Payload::Tsd20 { mm: 20000 },
        Payload::Mb1240 { mm: 7650 },
        Payload::Dps310 {
            pa_x100: 10_132_500,
            celsius_x100: -120,
        },
        Payload::As5600(Angle12::new(4095).unwrap()),
        Payload::Mpu6050(imu),
        Payload::Icm45688p(imu),
        Payload::Sync {
            utc_us: -1_798_156_800_000_000,
        },
    ];
    for (index, payload) in payloads.into_iter().enumerate() {
        let record = sample(payload);
        let bytes = record.encode();
        assert_eq!(bytes[12] as usize, index + 1);
        assert_eq!(Record::decode(&bytes), Ok(record));
    }
    let bytes = sample(Payload::Icm45688p(imu)).encode();
    for (chunk, value) in
        bytes[16..]
            .as_chunks::<4>()
            .0
            .iter()
            .zip([i32::MIN, -2, 3, 4, -5, i32::MAX])
    {
        assert_eq!(*chunk, value.to_le_bytes());
    }
}

#[test]
fn rejects_invalid_fields_and_sizes() {
    let bytes = sample(Payload::As5600(Angle12::new(0).unwrap())).encode();
    assert!(Angle12::new(4096).is_none());
    for (offset, value, error) in [
        (12, 0, Error::InvalidSensor(0)),
        (13, 8, Error::InvalidStatus(8)),
        (14, 3, Error::InvalidTimeSource(3)),
        (15, 1, Error::NonzeroReserved),
        (17, 16, Error::InvalidAngle(4096)),
        (19, 255, Error::InvalidAngle(-16_777_216)),
        (20, 1, Error::NonzeroReserved),
    ] {
        let mut bad = bytes;
        bad[offset] = value;
        assert_eq!(Record::decode(&bad), Err(error));
    }
    assert_eq!(Record::decode(&bytes[..39]), Err(Error::InvalidLength));
    assert_eq!(
        Record::decode(&[0; RECORD_SIZE + 1]),
        Err(Error::InvalidLength)
    );
}

#[test]
fn file_headers_and_partial_record() {
    assert_eq!(Header::Measured.encode(), *b"S27LOG01");
    assert_eq!(Header::Demo.encode(), *b"S27DEMO1");
    assert!(matches!(decode_log(b"S27BADXX"), Err(Error::InvalidHeader)));
    assert!(matches!(decode_log(b"short"), Err(Error::InvalidLength)));
    let sync = sample(Payload::Sync { utc_us: 0 });
    let data = sample(Payload::Mb1240 { mm: 1200 });
    for header in [Header::Demo, Header::Measured] {
        let mut bytes = header.encode().to_vec();
        bytes.extend(sync.encode());
        bytes.extend(data.encode());
        let (kind, records) = decode_log(&bytes).unwrap();
        assert_eq!(kind, header);
        assert_eq!(records.len(), 2);
        assert!(records.eq([Ok(sync), Ok(data)]));
        bytes.pop();
        assert!(matches!(decode_log(&bytes), Err(Error::InvalidLength)));
    }
}

#[test]
fn status_and_time_source_codes() {
    assert_eq!(Sensor::try_from(7), Ok(Sensor::Sync));
    for status in 0..=7 {
        for source in 0..=2 {
            let mut bytes = sample(Payload::Tsd20 { mm: 0 }).encode();
            bytes[13] = status;
            bytes[14] = source;
            assert_eq!(Record::decode(&bytes).unwrap().encode(), bytes);
        }
    }
}
