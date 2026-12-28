//! The sound and the subtitles somebody has chosen for a film or an episode. Kept so that the track
//! is found again when the file has changed.
use crate::{
    dto,
    library::Item,
    store::{User, UserData},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// The track's number when it was chosen; -1: no subtitles
    pub index: i64,
    pub lang: String,
    pub title: String,
    pub codec: String,
    pub channels: u32,
    pub forced: bool,
    pub external: bool,
    /// Not chosen for this one, but for an episode before it. Anything chosen by hand counts more.
    pub carried: bool,
}
/// The names of both kinds: in the tracks of a film, and of the setting that switches the
/// remembering off
pub const SOUND: (&str, &str) = ("Audio", "RememberAudioSelections");
pub const WORDS: (&str, &str) = ("Subtitle", "RememberSubtitleSelections");

impl User {
    /// On until somebody switches it off
    pub fn remembers(&self, kind: (&str, &str)) -> bool {
        self.config[kind.1].as_bool().unwrap_or(true)
    }
}
impl UserData {
    pub fn choice(&mut self, kind: (&str, &str)) -> &mut Option<Choice> {
        if kind == SOUND {
            &mut self.sound
        } else {
            &mut self.words
        }
    }
}

/// Every track of one kind, also subtitles that are pictures
fn all(i: &Item, kind: &str) -> Vec<Choice> {
    let inside = i
        .probe
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == kind)
        .map(|(n, t)| Choice {
            index: n as i64,
            lang: t.lang.clone().unwrap_or_default(),
            title: t.title.clone().unwrap_or_default(),
            codec: t.codec.clone(),
            channels: t.channels,
            forced: t.forced,
            ..Default::default()
        });
    let beside = i
        .subs
        .iter()
        .enumerate()
        .filter(|_| kind == "Subtitle")
        .map(|(n, s)| Choice {
            index: (i.probe.tracks.len() + n) as i64,
            lang: s.lang.clone().unwrap_or_default(),
            title: s.title.clone().unwrap_or_default(),
            codec: "subrip".into(),
            forced: s.forced,
            external: true,
            ..Default::default()
        });
    inside.chain(beside).collect()
}
/// Somebody who talks about the film is not another version of its sound
fn aside(title: &str) -> bool {
    let t = title.to_lowercase();
    ["comment", "kommentar", "coment", "descri"]
        .iter()
        .any(|w| t.contains(w))
}
fn hearing(title: &str) -> bool {
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "SDH" | "CC" | "HI"))
}

/// Subtitle files are numbered after the tracks in the film. Until 0.4.6 an AVI or TS film listed
/// no tracks, so a choice made then has a number that is now one of the film's own.
fn renumbered(i: &Item, c: &Choice) -> Choice {
    let inside = i.probe.tracks.len() as i64;
    let old = i.probe.listed_only && c.external && c.index < inside;
    Choice {
        index: if old { c.index + inside } else { c.index },
        ..c.clone()
    }
}

/// The track of this film that was chosen: by language and kind, and only among equals by its
/// number. None: it is no longer there.
pub fn find(i: &Item, kind: &str, c: &Choice) -> Option<i64> {
    if c.index < 0 {
        return (kind == "Subtitle").then_some(-1);
    }
    let lang = dto::language_code(&c.lang);
    let c = &renumbered(i, c);
    all(i, kind)
        .into_iter()
        .rev()
        .filter(|t| {
            // Without a language only the same track, or one of the same name, is good enough
            let named = !lang.is_empty()
                || !c.title.is_empty() && t.title == c.title
                || Choice {
                    carried: c.carried,
                    ..t.clone()
                } == *c;
            dto::language_code(&t.lang) == lang
                && t.forced == c.forced
                && aside(&t.title) == aside(&c.title)
                && named
        })
        .max_by_key(|t| {
            (
                t.external == c.external,
                hearing(&t.title) == hearing(&c.title),
                t.title == c.title,
                t.channels == c.channels,
                t.codec == c.codec,
                t.index == c.index,
            )
        })
        .map(|t| t.index)
}
/// For apps: what is remembered for this film, as {"Audio": {"Index": 2, "Carried": false},
/// "Subtitle": …}. A field of our own.
pub fn shown(i: &Item, d: &UserData) -> Value {
    let mut m = Map::new();
    for (k, c) in [(SOUND, &d.sound), (WORDS, &d.words)] {
        if let Some((n, c)) = c.as_ref().and_then(|c| Some((find(i, k.0, c)?, c))) {
            m.insert(k.0.into(), json!({ "Index": n, "Carried": c.carried }));
        }
    }
    m.into()
}
/// Takes from a report what the person has chosen. True: something is new, so it has to reach the
/// disk. Our own apps say it, in the form of `shown`. Other apps only say what is playing, which
/// they may have picked themselves: then a choice is a track that has changed since the report
/// before (`was`) about the same playing of the same film.
pub fn learn(u: &User, i: &Item, d: &mut UserData, body: &Value, was: Option<&Value>) -> bool {
    let mut new = false;
    for k in [SOUND, WORDS] {
        if !u.remembers(k) {
            continue;
        }
        let (n, carried) = match body.get("TrackChoices") {
            Some(t) => (t[k.0]["Index"].as_i64(), t[k.0]["Carried"] == true),
            None => {
                let of = |r: &Value| r[format!("{}StreamIndex", k.0)].as_i64();
                (
                    of(body).filter(|n| was.and_then(of).is_some_and(|w| w != *n)),
                    false,
                )
            }
        };
        let Some(n) = n else { continue };
        let c = if n == -1 && k == WORDS {
            Choice {
                index: -1,
                ..Default::default()
            }
        } else if let Some(c) = all(i, k.0).into_iter().find(|t| t.index == n) {
            c
        } else {
            continue;
        };
        let (c, old) = (Choice { carried, ..c }, d.choice(k));
        if old.as_ref() == Some(&c)
            || carried
                && old
                    .as_ref()
                    .is_some_and(|o| !o.carried && find(i, k.0, o).is_some())
        {
            continue;
        }
        *old = Some(c);
        new = true;
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        library::{Kind, Subtitle},
        probe::Track,
    };
    fn track(kind: &str, lang: &str, title: &str) -> Track {
        Track {
            kind: kind.into(),
            codec: if kind == "Audio" { "aac" } else { "subrip" }.into(),
            lang: (!lang.is_empty()).then(|| lang.into()),
            title: (!title.is_empty()).then(|| title.into()),
            channels: 2 * u32::from(kind == "Audio"),
            ..Default::default()
        }
    }
    fn film(tracks: Vec<Track>) -> Item {
        let mut i = Item::new(
            Kind::Movie,
            std::path::Path::new("/a.mkv"),
            "A".into(),
            "",
            "",
        );
        i.probe.tracks = [vec![track("Video", "", "")], tracks].concat();
        i
    }
    fn sounds(l: &[&str]) -> Item {
        film(l.iter().map(|l| track("Audio", l, "")).collect())
    }
    fn person(config: Value) -> User {
        User {
            id: "u".into(),
            username: "u".into(),
            name: "u".into(),
            email: String::new(),
            hash: String::new(),
            admin: false,
            config,
            last_login: 0,
            folders: None,
            waiting: 0,
        }
    }
    fn said(u: &User, i: &Item, d: &mut UserData, body: Value) -> bool {
        learn(u, i, d, &body, None)
    }

    #[test]
    fn a_subtitle_file_chosen_before_the_tracks_were_listed() {
        let mut i = film(vec![track("Audio", "eng", "")]);
        i.subs = vec![Subtitle {
            path: "/a.srt".into(),
            lang: None,
            title: None,
            forced: false,
        }];
        let chosen = Choice {
            index: 0,
            codec: "subrip".into(),
            external: true,
            ..Default::default()
        };
        assert_eq!(find(&i, "Subtitle", &chosen), None);
        i.probe.listed_only = true;
        assert_eq!(find(&i, "Subtitle", &chosen), Some(2));
    }

    #[test]
    fn a_choice_is_found_again_by_language() {
        let (u, mut d) = (person(Value::Null), UserData::default());
        assert!(said(
            &u,
            &sounds(&["eng", "swa"]),
            &mut d,
            json!({ "TrackChoices": { "Audio": { "Index": 2 } } })
        ));
        for (l, n) in [
            (&["eng", "swa"][..], Some(2)),
            (&["swa", "eng"], Some(1)),
            (&["fra", "eng", "sw"], Some(3)),
            (&["eng", "fra"], None),
            (&[], None),
        ] {
            assert_eq!(
                find(&sounds(l), "Audio", d.sound.as_ref().unwrap()),
                n,
                "{l:?}"
            )
        }
        assert_eq!(
            shown(&sounds(&["swa", "eng"]), &d),
            json!({ "Audio": { "Index": 1, "Carried": false } })
        );
        assert_eq!(shown(&sounds(&["eng"]), &d), json!({}));
    }
    #[test]
    fn kinds_of_tracks_are_not_mixed_up() {
        let of = |i: &Item, k: &str, n: i64| all(i, k).into_iter().find(|t| t.index == n).unwrap();
        let mut forced = track("Subtitle", "eng", "");
        forced.forced = true;
        let mut a = film(vec![
            track("Audio", "eng", "Commentary"),
            track("Audio", "eng", "Main"),
            forced.clone(),
            track("Subtitle", "eng", "SDH"),
            track("Subtitle", "eng", ""),
        ]);
        a.subs = vec![Subtitle {
            path: "/a.en.srt".into(),
            lang: Some("eng".into()),
            forced: false,
            title: None,
        }];
        for (k, l) in [("Audio", 1..=2), ("Subtitle", 3..=6)] {
            for n in l {
                assert_eq!(find(&a, k, &of(&a, k, n)), Some(n))
            }
        }
        let b = film(vec![
            track("Audio", "eng", "Surround"),
            track("Audio", "eng", "Director's commentary"),
            track("Subtitle", "eng", ""),
            track("Subtitle", "eng", "SDH"),
            forced.clone(),
        ]);
        assert_eq!(
            [1, 2].map(|n| find(&b, "Audio", &of(&a, "Audio", n))),
            [Some(2), Some(1)]
        );
        assert_eq!(
            [3, 4, 5, 6].map(|n| find(&b, "Subtitle", &of(&a, "Subtitle", n))),
            [Some(5), Some(4), Some(3), Some(3)]
        );
        // Only the forced ones are left: they are not what was chosen
        assert_eq!(
            find(&film(vec![forced]), "Subtitle", &of(&a, "Subtitle", 5)),
            None
        );
        assert_eq!(
            find(
                &b,
                "Subtitle",
                &Choice {
                    index: -1,
                    ..Default::default()
                }
            ),
            Some(-1)
        );
    }
    #[test]
    fn tracks_without_a_language() {
        let a = film(vec![
            track("Audio", "", ""),
            track("Audio", "", ""),
            track("Audio", "", "Live"),
        ]);
        let of = |n: i64| all(&a, "Audio").into_iter().find(|t| t.index == n).unwrap();
        assert_eq!(
            [1, 2, 3].map(|n| find(&a, "Audio", &of(n))),
            [Some(1), Some(2), Some(3)]
        );
        let b = film(vec![track("Audio", "", "Live"), track("Audio", "eng", "")]);
        assert_eq!(
            [1, 2, 3].map(|n| find(&b, "Audio", &of(n))),
            [None, None, Some(1)]
        );
    }
    #[test]
    fn only_what_a_person_chose_is_kept() {
        let (u, i, mut d) = (
            person(Value::Null),
            sounds(&["eng", "swa", "fra"]),
            UserData::default(),
        );
        // Our own apps: what plays is not a choice until they say so
        assert!(!said(
            &u,
            &i,
            &mut d,
            json!({ "AudioStreamIndex": 2, "SubtitleStreamIndex": -1, "TrackChoices": {} })
        ));
        assert!(!learn(
            &u,
            &i,
            &mut d,
            &json!({ "AudioStreamIndex": 2, "TrackChoices": {} }),
            Some(&json!({ "AudioStreamIndex": 1 }))
        ));
        // Others: only a change while it plays. The first report, a report without a number and the
        // same again are none.
        for (now, was) in [
            (json!({ "AudioStreamIndex": 2 }), None),
            (json!({ "AudioStreamIndex": 2 }), Some(json!({}))),
            (json!({}), Some(json!({ "AudioStreamIndex": 2 }))),
            (
                json!({ "AudioStreamIndex": 2 }),
                Some(json!({ "AudioStreamIndex": 2 })),
            ),
        ] {
            assert!(!learn(&u, &i, &mut d, &now, was.as_ref()))
        }
        assert_eq!(d, UserData::default());
        assert!(learn(
            &u,
            &i,
            &mut d,
            &json!({ "AudioStreamIndex": 2, "SubtitleStreamIndex": -1 }),
            Some(&json!({ "AudioStreamIndex": 1, "SubtitleStreamIndex": 7 }))
        ));
        assert_eq!(
            (
                d.sound.as_ref().unwrap().lang.as_str(),
                d.words.as_ref().unwrap().index
            ),
            ("swa", -1)
        );
        // Numbers that are no such track change nothing
        for n in [0, 9, -1] {
            assert!(!said(
                &u,
                &i,
                &mut d,
                json!({ "TrackChoices": { "Audio": { "Index": n } } })
            ))
        }
        assert!(!said(
            &u,
            &i,
            &mut d,
            json!({ "TrackChoices": { "Subtitle": { "Index": 1 } } })
        ));
    }
    #[test]
    fn a_choice_by_hand_counts_more_than_one_carried_over() {
        let (u, i, mut d) = (
            person(Value::Null),
            sounds(&["eng", "swa", "fra"]),
            UserData::default(),
        );
        let mut say = |n: i64, carried: bool| {
            said(
                &u,
                &i,
                &mut d,
                json!({ "TrackChoices": { "Audio": { "Index": n, "Carried": carried } } }),
            );
            let c = d.sound.clone().unwrap();
            (c.index, c.carried)
        };
        assert_eq!(
            [
                say(2, true),
                say(3, true),
                say(3, false),
                say(2, true),
                say(1, false)
            ],
            [(2, true), (3, true), (3, false), (3, false), (1, false)]
        );
    }
    #[test]
    fn switched_off() {
        let (i, mut d) = (sounds(&["eng", "swa"]), UserData::default());
        let both =
            json!({ "TrackChoices": { "Audio": { "Index": 2 }, "Subtitle": { "Index": -1 } } });
        assert!(!said(
            &person(
                json!({ "RememberAudioSelections": false, "RememberSubtitleSelections": false })
            ),
            &i,
            &mut d,
            both.clone()
        ));
        assert!(
            said(
                &person(json!({ "RememberAudioSelections": false })),
                &i,
                &mut d,
                both.clone()
            ) && d.sound.is_none()
                && d.words.is_some()
        );
        assert!(
            said(&person(json!({ "SubtitleMode": "None" })), &i, &mut d, both) && d.sound.is_some()
        );
    }
}
