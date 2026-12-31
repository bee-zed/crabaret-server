//! The phone's side of converting while somebody watches. The phone app's chip makes the pieces and
//! hands them over one at a time (`take`). They go to the cache, under the group of this film in this
//! quality, and the player gets them from there. They stay when the viewer leaves, so a second
//! viewing does not convert them again: a run covers only what is missing.
use super::{Live, Maker};
use crate::{
    cache::{
        transcode::{self, Quality, Track},
        Form, PieceName, Viewer,
    },
    App,
};

/// Who makes these pieces, in the cache's key
const MAKER: &str = "phone chip";
/// The phone's converting settings, as a version in the cache's key. Raise it whenever a change in
/// this program or in the phone app changes what comes out for the same job: the profile or key
/// pictures of the video, the sound's bit rate or mixing, the way pieces are cut or written.
/// Otherwise old pieces would be served beside new ones.
const SETTINGS: u32 = 1;

/// The group for one film in one quality. `sound`: the track's place among all the film's tracks,
/// or none for a film that is converted without sound.
pub(super) fn form(
    film: &str,
    width: u32,
    height: u32,
    bit_rate: u64,
    piece_length: f64,
    sound: Option<usize>,
) -> Form {
    transcode::form(
        film,
        &Quality {
            maker: MAKER.into(),
            width,
            height,
            bit_rate: bit_rate.try_into().unwrap_or(u32::MAX),
            codec: "h264".into(),
            piece_length,
            sound,
            settings: SETTINGS,
        },
    )
}

/// The cache's two kinds of track, 'v' and 'a' in the names, in the order of the arrays below
const KINDS: [char; 2] = ['v', 'a'];
fn index(kind: char) -> usize {
    usize::from(kind == 'a')
}
pub(super) fn track(kind: char) -> Track {
    if kind == 'a' {
        Track::Sound
    } else {
        Track::Picture
    }
}
fn piece(kind: char, n: usize) -> PieceName {
    transcode::piece(track(kind), n)
}
pub(super) fn start(kind: char) -> PieceName {
    transcode::start(track(kind))
}

/// What is kept about the phone's work for one viewer
pub(super) struct Phone {
    /// The open group of this film and quality: its pieces come from here and go here. A handle
    /// for each track, the picture's and the sound's: a player may fetch one well ahead of the
    /// other, and with one handle the cache would drop what it holds for the slower one.
    viewers: [Viewer; 2],
    /// The present run makes pieces up to this one, which is there already or past the end
    end: usize,
    /// For each track, the first piece that the present run has not handed over yet
    next: [usize; 2],
    /// The start pieces the present run has handed over. They are handed to the cache again when
    /// it has lost them, for example because an administrator emptied it.
    starts: [Option<Vec<u8>>; 2],
}
impl Phone {
    /// `viewers`: two handles on the same group, for the picture and for the sound
    pub(super) fn new(viewers: [Viewer; 2]) -> Phone {
        Phone {
            viewers,
            end: 0,
            next: [0; 2],
            starts: [None, None],
        }
    }
    /// The handle for this track
    pub(super) fn viewer(&self, kind: char) -> &Viewer {
        &self.viewers[index(kind)]
    }
    /// Hands the start piece to the cache again if it is gone. False when there is none to give.
    fn restore(&self, kind: char) -> bool {
        let Some(bytes) = &self.starts[index(kind)] else {
            return false;
        };
        let viewer = self.viewer(kind);
        if !viewer.has(&start(kind)) {
            viewer.writer().put(start(kind), bytes.clone());
        }
        true
    }
}

impl Live {
    fn phone(&self) -> Option<&Phone> {
        match &self.maker {
            Maker::Phone(p) => Some(p),
            Maker::Ffmpeg { .. } => None,
        }
    }
    /// Whether the cache has this piece now, stored or held
    pub(super) fn has_cached(&self, kind: char, n: usize) -> bool {
        self.phone()
            .is_some_and(|p| p.viewer(kind).has(&piece(kind, n)))
    }
    /// Whether the phone need not make this piece: it is there, or the present run has handed it
    /// over and the cache has not taken it in yet
    fn there(&self, kind: char, n: usize) -> bool {
        let Some(p) = self.phone() else { return false };
        // Asked first: a piece that is taken in meanwhile is then seen by `has`
        let behind = p.viewer(kind).behind();
        p.viewer(kind).has(&piece(kind, n)) || behind && self.from <= n && n < p.next[index(kind)]
    }
    /// Whether piece `n` is there with all its tracks
    fn whole(&self, n: usize) -> bool {
        self.there('v', n) && (!self.sound || self.there('a', n))
    }
    /// Whether the present run has handed this piece over, and it is gone again: it could not be
    /// stored and was dropped from memory, or the cache was emptied
    pub(super) fn gone(&self, kind: char, n: usize) -> bool {
        let handed = self
            .phone()
            .is_some_and(|p| self.from <= n && n < p.next[index(kind)]);
        handed && !self.there(kind, n)
    }
    /// For a new run: it goes from `from` up to the next piece that is there already
    pub(super) fn plan(&mut self) {
        let from = self.from;
        // First, so that `there` does not go by what the run before handed over
        if let Maker::Phone(p) = &mut self.maker {
            p.next = [from; 2];
            p.starts = [None, None];
        }
        let end = (from + 1..self.count())
            .find(|n| self.whole(*n))
            .unwrap_or(self.count());
        if let Maker::Phone(p) = &mut self.maker {
            p.end = end;
        }
    }
    /// Up to which piece the present run goes, not counting that one
    pub(super) fn end(&self) -> usize {
        self.phone().map_or(0, |p| p.end)
    }
    /// The tracks this film is converted into
    fn tracks(&self) -> &'static [char] {
        if self.sound {
            &KINDS
        } else {
            &KINDS[..1]
        }
    }
    /// Whether the present run is still going to make what piece `k` lacks. It goes piece by piece,
    /// though one track may be far ahead of the other.
    fn brings(&self, k: usize) -> bool {
        let Some(p) = self.phone() else { return false };
        let ahead = |t: &char| self.there(*t, k) || p.next[index(*t)] <= k;
        self.busy && k < p.end && self.tracks().iter().all(ahead)
    }
    /// Whether the present run has only its last few pieces left, of which the slower track may
    /// still need some
    fn finishing(&self) -> bool {
        let Some(p) = self.phone() else { return false };
        let slower = self.tracks().iter().map(|t| p.next[index(*t)]).min();
        self.busy && slower.is_some_and(|next| next + 3 >= p.end)
    }
    /// Makes sure that the phone's piece `n` is on its way, or there
    pub(super) fn want_of_phone(&mut self, kind: char, n: usize) {
        let until = (n + super::AHEAD).min(self.count() - 1);
        if self.there(kind, n) {
            // Go on early enough that the viewer does not notice, but not for every single piece
            let soon = (n + super::AHEAD / 2).min(self.count() - 1);
            // The viewer is past what the present run covers, in what was there before
            let beyond = n >= self.end();
            if let Some(next) = (n..=soon).find(|k| !self.whole(*k)) {
                if !self.brings(next) && !(beyond && self.finishing()) {
                    self.begin(next, until);
                    return;
                }
            }
            // Then the run is not told to go on: it would convert for a viewer who is elsewhere
            if self.busy && beyond {
                return;
            }
        } else {
            let Some(p) = self.phone() else { return };
            let (next, end) = (p.next[index(kind)], p.end);
            // A run that has made no picture for so long is lost, whatever became of its report
            if self.busy && self.begun.elapsed() > super::LOST && p.next[0] == self.from {
                self.busy = false
            }
            // It is coming. The other kind may ask for the piece before the first one: that is a
            // new beginning too.
            if !(self.busy && next <= n && n <= next + 3 && n < end) {
                self.begin(n, until);
                return;
            }
        }
        if until != self.until {
            self.until = until;
            if self.busy {
                self.poke()
            }
        }
    }
    /// The player asks for a start piece that the cache does not have
    pub(super) fn want_start(&mut self, kind: char) {
        let Some(p) = self.phone() else { return };
        // One that was just handed over may still be on its way into the cache
        let behind = p.viewer(kind).behind();
        if !p.restore(kind) && !behind && !self.busy {
            // Only a run can give it: it sends both start pieces with its first pieces
            let at = self.at;
            self.begin(at, (at + super::AHEAD).min(self.count() - 1));
        }
    }
}

/// A piece the phone hands over: `name` as in the playlists, `run` as the job said. Never waits:
/// what becomes of the piece is the cache's business. An error says why it is refused.
pub fn take(app: &App, run: u64, name: &str, bytes: Vec<u8>) -> Result<(), &'static str> {
    let mut all = app.watching.lock().unwrap();
    // Run numbers are never used twice, and the phone has one place. So the pieces of a run can only
    // reach the group whose settings were in its job.
    let l = all
        .iter_mut()
        .find(|l| l.run == run && matches!(l.maker, Maker::Phone(_)))
        .ok_or("This run is over.")?;
    let (count, sound) = (l.count(), l.sound);
    let Maker::Phone(p) = &mut l.maker else {
        return Err("This run is over.");
    };
    // Only these names, so that nothing from outside ever becomes a path
    let kind = KINDS
        .into_iter()
        .find(|k| name.starts_with(*k) && (*k == 'v' || sound))
        .ok_or("There is no such piece.")?;
    if bytes.is_empty() {
        return Err("The piece is empty.");
    }
    if name == format!("{kind}-start.mp4") {
        p.starts[index(kind)] = Some(bytes.clone());
        p.viewer(kind).writer().put(start(kind), bytes);
        return Ok(());
    }
    let n = name
        .get(2..name.len().saturating_sub(4))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n < count && name == Live::name(kind, *n))
        .ok_or("There is no such piece.")?;
    // Stored pieces are of no use without their start piece
    p.restore(kind);
    p.viewer(kind).writer().put(piece(kind, n), bytes);
    let next = &mut p.next[index(kind)];
    *next = (*next).max(n + 1);
    Ok(())
}
