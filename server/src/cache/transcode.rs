//! The first kind of cache: converted pieces of films, a group for each film and quality. It only
//! says what a group and its pieces are called. The disk and the table are the manager's.
use super::{Form, PieceName};

pub const KIND: &str = "transcode";

/// Everything that changes the bytes of a converted film. Two that differ in anything here never
/// share pieces.
#[derive(Clone, Debug)]
pub struct Quality {
    /// Who makes it: the phone's chip, or a named software encoder
    pub maker: String,
    pub width: u32,
    pub height: u32,
    /// Picture bits a second
    pub bit_rate: u32,
    pub codec: String,
    /// Seconds of film in each piece
    pub piece_length: f64,
    /// Which sound track of the film, or none: a film may be converted without sound
    pub sound: Option<usize>,
    /// The maker's code raises this whenever its settings change in a way that changes what comes out
    pub settings: u32,
}

/// The group of one film in one quality. `item` is the film's id.
pub fn form(item: &str, q: &Quality) -> Form {
    let sound = q.sound.map_or("none".to_string(), |n| n.to_string());
    Form {
        kind: KIND,
        owner: item.to_string(),
        key: format!(
            "by={} {}x{} rate={} codec={} piece={:.6} sound={sound} settings={}",
            q.maker, q.width, q.height, q.bit_rate, q.codec, q.piece_length, q.settings
        ),
    }
}

/// A converted film comes in pictures and sound, each in pieces of its own
#[derive(Clone, Copy, Debug)]
pub enum Track {
    Picture,
    Sound,
}
impl Track {
    fn letter(self) -> char {
        match self {
            Track::Picture => 'v',
            Track::Sound => 'a',
        }
    }
}

/// Piece `n` of a track, named as live.rs names it
pub fn piece(track: Track, n: usize) -> PieceName {
    PieceName {
        file: format!("{}-{n:05}.m4s", track.letter()),
        at: Some(n),
    }
}

/// The start piece of a track, which a player needs before any other
pub fn start(track: Track) -> PieceName {
    PieceName {
        file: format!("{}-start.mp4", track.letter()),
        at: None,
    }
}
