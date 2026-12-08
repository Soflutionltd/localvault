use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Hlc {
    pub ts: u64,
    pub counter: u32,
    pub actor: [u8; 32],
}

impl Hlc {
    pub fn tick(last_ts: &mut u64, last_counter: &mut u32, now: u64, actor: [u8; 32]) -> Self {
        if now > *last_ts {
            *last_ts = now;
            *last_counter = 0;
        } else {
            *last_counter = last_counter.saturating_add(1);
        }
        Self {
            ts: *last_ts,
            counter: *last_counter,
            actor,
        }
    }

    pub fn observe(last_ts: &mut u64, last_counter: &mut u32, remote: &Self) {
        if remote.ts > *last_ts || (remote.ts == *last_ts && remote.counter > *last_counter) {
            *last_ts = remote.ts;
            *last_counter = remote.counter;
        }
    }

    pub fn sort_key(self) -> (u64, u32, [u8; 32]) {
        (self.ts, self.counter, self.actor)
    }
}
