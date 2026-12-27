//! What the server has been doing in the last hour. Counted only when something happens, so an idle
//! server stays asleep.
use crate::{platform::processor as cpu, util::*};
use serde_json::{json, Value};
use std::{collections::VecDeque, sync::Mutex};

struct Minute {
    at: i64,
    bytes: u64,
    requests: u64,
    cpu: u64,
}
struct Hour {
    minutes: VecDeque<Minute>,
    cpu: u64,
    bytes: u64,
}
static HOUR: Mutex<Hour> = Mutex::new(Hour {
    minutes: VecDeque::new(),
    cpu: 0,
    bytes: 0,
});

impl Hour {
    /// Closes the last minute when a new one has begun
    fn now(&mut self, at: i64) -> &mut Minute {
        if self.minutes.back().map_or(true, |m| m.at != at) {
            self.settle();
            self.minutes.push_back(Minute {
                at,
                bytes: 0,
                requests: 0,
                cpu: 0,
            });
            while self.minutes.front().is_some_and(|m| m.at <= at - 60) {
                self.minutes.pop_front();
            }
        }
        self.minutes.back_mut().unwrap()
    }
    fn settle(&mut self) {
        let c = cpu();
        if let Some(m) = self.minutes.back_mut() {
            m.cpu += c.saturating_sub(self.cpu)
        }
        self.cpu = c;
    }
}
fn minute() -> i64 {
    now() / (60 * TICKS)
}
pub fn sent(n: u64) {
    let mut h = HOUR.lock().unwrap();
    h.bytes += n;
    h.now(minute()).bytes += n;
}
pub fn asked() {
    HOUR.lock().unwrap().now(minute()).requests += 1
}
pub fn report() -> Value {
    let mut h = HOUR.lock().unwrap();
    h.now(minute());
    h.settle();
    json!({
        "sentBytes": h.bytes,
        "cpuMs": h.cpu,
        "cores": std::thread::available_parallelism().map_or(1, |n| n.get()),
        "minutes": h.minutes.iter().map(|m| json!({
            "at": m.at * 60_000,
            "bytes": m.bytes,
            "requests": m.requests,
            "cpuMs": m.cpu,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_one_hour() {
        let mut h = Hour {
            minutes: VecDeque::new(),
            cpu: 0,
            bytes: 0,
        };
        for m in 100..200 {
            h.now(m).bytes += 1;
            h.now(m).bytes += 1
        }
        assert_eq!(
            (h.minutes.len(), h.minutes[0].at, h.minutes[59].bytes),
            (60, 140, 2)
        );
        h.now(500);
        assert_eq!(h.minutes.len(), 1);
    }
}
