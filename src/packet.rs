//! One encoded piece of video or sound. Times are QPC in 100 ns units.

pub const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub kind: Kind,
    pub time: i64,
    pub duration: i64,
    /// The picture can be decoded on its own. Always true for sound.
    pub key: bool,
    pub data: Vec<u8>,
}

impl Packet {
    pub fn end(&self) -> i64 {
        self.time + self.duration
    }
}
