//! GPIO入力の時刻を取得側で確定する。SDへの書き込み時刻とは独立。
use sensor_core::{Payload, Record, Status, TimeSource};

#[derive(Default)]
pub struct PulseWidth {
    start: Option<u64>,
    seq: u32,
}

impl PulseWidth {
    /// MB1240のPW出力。単位は58 µs/cm。立ち上がりのない断片は無視する。
    pub fn edge(&mut self, high: bool, us: u64) -> Option<Record> {
        if high {
            self.start = Some(us);
            return None;
        }
        let start = self.start.take()?;
        let width = us.checked_sub(start)?;
        // 電気的な短パルスや次の測距周期をまたいだパルスは有効な距離にしない。
        let (mm, status) = if (1_100..=45_000).contains(&width) {
            let mm = ((width * 10 + 29) / 58) as i32;
            let status = if (200..=7650).contains(&mm) {
                Status::Ok
            } else {
                Status::OutOfRange
            };
            (mm, status)
        } else {
            (0, Status::ReadError)
        };
        let seq = self.seq;
        self.seq = seq.wrapping_add(1);
        Some(Record {
            time_us: start,
            seq,
            status,
            source: TimeSource::InterruptEdge,
            payload: Payload::Mb1240 { mm },
        })
    }
}

pub fn sync_edge(seq: u32, time_us: u64) -> Record {
    Record {
        seq,
        time_us,
        status: Status::Ok,
        source: TimeSource::InterruptEdge,
        payload: Payload::Sync { utc_us: 0 },
    }
}

/// 外部時計の応答は S27T + 同期番号(u32 LE) + UTCマイクロ秒(i64 LE)。
/// 番号不一致、古いエッジ、範囲外の日時は未同期のまま残す。
pub fn anchor(edge: Record, now_us: u64, packet: &[u8; 16]) -> Record {
    let seq = u32::from_le_bytes(packet[4..8].try_into().unwrap());
    let utc_us = i64::from_le_bytes(packet[8..16].try_into().unwrap());
    if matches!(edge.payload, Payload::Sync { utc_us: 0 })
        && &packet[..4] == b"S27T"
        && seq == edge.seq
        && now_us
            .checked_sub(edge.time_us)
            .is_some_and(|age| age <= 100_000)
        && (946_684_800_000_000..4_102_444_800_000_000).contains(&utc_us)
    {
        return Record {
            payload: Payload::Sync { utc_us },
            ..edge
        };
    }
    edge
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pulse_and_fragments() {
        let mut capture = PulseWidth::default();
        assert_eq!(capture.edge(false, 1), None);
        capture.edge(true, 10);
        let r = capture.edge(false, 20_310).unwrap();
        assert_eq!(r.payload, Payload::Mb1240 { mm: 3500 });
        assert_eq!((r.seq, r.time_us, r.status), (0, 10, Status::Ok));
        capture.edge(true, 100_000);
        assert_eq!(
            capture.edge(false, 100_001).unwrap().status,
            Status::ReadError
        );
    }

    #[test]
    fn pulse_id_and_age_required_for_utc() {
        let edge = sync_edge(17, 50);
        let mut packet = [0; 16];
        packet[..4].copy_from_slice(b"S27T");
        packet[4..8].copy_from_slice(&17u32.to_le_bytes());
        let utc_us = 1_798_156_800_000_000i64;
        packet[8..].copy_from_slice(&utc_us.to_le_bytes());
        assert_eq!(
            anchor(edge, 1000, &packet).payload,
            Payload::Sync { utc_us }
        );
        assert_eq!(anchor(edge, 100_051, &packet), edge);
        packet[4] = 16;
        assert_eq!(anchor(edge, 1000, &packet), edge);
    }
}
