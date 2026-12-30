//! Builds the JSON that apps expect. Null values are left out, as the original does.
use crate::{access::Seen, brand, disc, library::*, probe::Track, store::*, util::*, App};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

pub struct Want {
    pub fields: HashSet<String>,
    pub full: bool,
}
impl Want {
    pub fn all() -> Self {
        Self {
            fields: HashSet::new(),
            full: true,
        }
    }
    pub fn some(f: Vec<String>) -> Self {
        Self {
            fields: f.into_iter().map(|f| f.to_lowercase()).collect(),
            full: false,
        }
    }
    fn has(&self, f: &str) -> bool {
        self.full || self.fields.contains(f)
    }
}
fn put(m: &mut Map<String, Value>, k: &str, v: impl Into<Option<Value>>) {
    if let Some(v) = v.into() {
        m.insert(k.into(), v);
    }
}
/// What Jellyfin calls the item that stands for an artist
pub const ARTIST: &str = "MusicArtist";
pub fn named_id(kind: &str, name: &str) -> String {
    md5_hex(&format!("{kind}:{}", name.to_lowercase()))
}

// Names of Jellyfin's own parts, which apps expect to find in a user's rights
const AUTHENTICATION_PROVIDER: &str =
    "Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider";
const PASSWORD_RESET_PROVIDER: &str =
    "Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider";

pub fn user_data(l: &Library, all: &HashMap<String, UserData>, i: &Item) -> Value {
    let d = all.get(&i.id).cloned().unwrap_or_default();
    let mut m = json!({
        "PlaybackPositionTicks": d.position,
        "PlayCount": d.count,
        "IsFavorite": d.favorite,
        "Played": d.played,
        "Key": dashed(&i.id),
        "ItemId": i.id,
    });
    if d.last_played > 0 {
        m["LastPlayedDate"] = iso(d.last_played).into()
    }
    if matches!(i.kind, Kind::Series | Kind::Season | Kind::Folder) {
        let folder = i.kind == Kind::Folder;
        let (mut n, mut seen) = (0, 0);
        for e in l.descendants(&i.id).into_iter().filter(|e| {
            if folder {
                !e.kind.folder()
            } else {
                e.kind == Kind::Episode
            }
        }) {
            n += 1;
            seen += i64::from(all.get(&e.id).is_some_and(|d| d.played));
        }
        m["UnplayedItemCount"] = (n - seen).into();
        // A folder with no video in it has nothing left to watch, and no share of it to tell
        m["Played"] = ((folder || n > 0) && n == seen).into();
        if n > 0 || !folder {
            m["PlayedPercentage"] = (seen as f64 * 100.0 / n.max(1) as f64).into();
        }
    } else if d.position > 0 && i.ticks() > 0 {
        m["PlayedPercentage"] = (d.position as f64 * 100.0 / i.ticks() as f64).into();
    }
    m
}
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("afr", "af", "Afrikaans"),
    ("ara", "ar", "Arabic"),
    ("bul", "bg", "Bulgarian"),
    ("ces", "cs", "Czech"),
    ("dan", "da", "Danish"),
    ("deu", "de", "German"),
    ("ell", "el", "Greek"),
    ("eng", "en", "English"),
    ("fin", "fi", "Finnish"),
    ("fra", "fr", "French"),
    ("fas", "fa", "Persian"),
    ("heb", "he", "Hebrew"),
    ("hin", "hi", "Hindi"),
    ("hrv", "hr", "Croatian"),
    ("hun", "hu", "Hungarian"),
    ("ind", "id", "Indonesian"),
    ("ita", "it", "Italian"),
    ("jpn", "ja", "Japanese"),
    ("kor", "ko", "Korean"),
    ("nld", "nl", "Dutch"),
    ("nor", "no", "Norwegian"),
    ("nya", "ny", "Chichewa"),
    ("pol", "pl", "Polish"),
    ("por", "pt", "Portuguese"),
    ("ron", "ro", "Romanian"),
    ("rus", "ru", "Russian"),
    ("slk", "sk", "Slovak"),
    ("sna", "sn", "Shona"),
    ("spa", "es", "Spanish"),
    ("srp", "sr", "Serbian"),
    ("swa", "sw", "Swahili"),
    ("swe", "sv", "Swedish"),
    ("tha", "th", "Thai"),
    ("tur", "tr", "Turkish"),
    ("ukr", "uk", "Ukrainian"),
    ("vie", "vi", "Vietnamese"),
    ("zho", "zh", "Chinese"),
];
pub fn language(code: &str) -> &str {
    let c = old_code(code);
    LANGUAGES.iter().find(|l| l.0 == c).map_or(code, |l| l.2)
}
/// One code for a language that files name in several ways: en, eng; ger, deu
pub fn language_code(s: &str) -> String {
    let s = s.to_lowercase();
    let c = s.split('-').next().unwrap_or("");
    let c = LANGUAGES.iter().find(|l| l.1 == c).map_or(c, |l| l.0);
    match c {
        "und" | "mul" | "zxx" => "",
        c => old_code(c),
    }
    .into()
}
fn old_code(code: &str) -> &str {
    match code {
        "fre" => "fra",
        "ger" => "deu",
        "dut" => "nld",
        "chi" => "zho",
        "cze" => "ces",
        "gre" => "ell",
        "rum" => "ron",
        "per" => "fas",
        "slo" => "slk",
        c => c,
    }
}
pub fn track(t: &Track, n: usize) -> Value {
    let mut m = Map::new();
    let mut title = vec![];
    if let Some(l) = &t.lang {
        m.insert("Language".into(), l.clone().into());
    }
    if t.kind == "Video" {
        let r = match t.width.max(t.height * 16 / 9) {
            0..=720 => "480p",
            721..=1400 => "720p",
            1401..=2000 => "1080p",
            2001..=2600 => "1440p",
            _ => "4K",
        };
        title.push(format!("{r} {}", t.codec.to_uppercase()));
        title.push("SDR".into());
        for (k, v) in [
            ("Width", t.width),
            ("Height", t.height),
            ("Level", t.level),
            ("BitDepth", t.bit_depth.max(8)),
        ] {
            m.insert(k.into(), v.into());
        }
        if t.fps > 0.0 {
            m.insert("RealFrameRate".into(), t.fps.into());
            m.insert("AverageFrameRate".into(), t.fps.into());
            m.insert("ReferenceFrameRate".into(), t.fps.into());
        }
        if t.height > 0 {
            m.insert(
                "AspectRatio".into(),
                if (t.width as f64 / t.height as f64 - 16.0 / 9.0).abs() < 0.02 {
                    "16:9".into()
                } else {
                    format!("{:.2}:1", t.width as f64 / t.height as f64)
                }
                .into(),
            );
        }
        m.insert("IsAVC".into(), (t.codec == "h264").into());
        m.insert("VideoRange".into(), "SDR".into());
        m.insert("VideoRangeType".into(), "SDR".into());
    } else if t.kind == "Subtitle" {
        if let Some(x) = &t.title {
            title.push(x.clone())
        }
        title.push(language(t.lang.as_deref().unwrap_or("Undefined")).into());
        if t.forced {
            title.push("Forced".into())
        }
        if t.codec != "mov_text" {
            title.push(t.codec.to_uppercase())
        }
        m.insert("VideoRange".into(), "Unknown".into());
        m.insert("VideoRangeType".into(), "Unknown".into());
    } else {
        let ch = match t.channels {
            1 => "mono".into(),
            2 => "stereo".into(),
            6 => "5.1".into(),
            8 => "7.1".into(),
            n => format!("{n} ch"),
        };
        if let Some(x) = &t.title {
            title.push(x.clone())
        }
        title.push(language(t.lang.as_deref().unwrap_or("Undefined")).into());
        title.push(t.codec.to_uppercase());
        title.push(if ch == "stereo" || ch == "mono" {
            ch[..1].to_uppercase() + &ch[1..]
        } else {
            ch.clone()
        });
        m.insert("Channels".into(), t.channels.into());
        m.insert("SampleRate".into(), t.rate.into());
        m.insert("ChannelLayout".into(), ch.into());
        m.insert("VideoRange".into(), "Unknown".into());
        m.insert("VideoRangeType".into(), "Unknown".into());
    }
    if let Some(p) = &t.profile {
        m.insert("Profile".into(), p.clone().into());
    }
    if let Some(x) = &t.title {
        m.insert("Title".into(), x.clone().into());
    }
    let mut v = Value::Object(m);
    let base = json!({
        "Codec": t.codec,
        "DisplayTitle": title.join(" - "),
        "Type": t.kind,
        "Index": n,
        "IsDefault": t.default,
        "IsForced": t.forced,
        "IsExternal": false,
        "IsInterlaced": false,
        "IsHearingImpaired": false,
        "IsOriginal": false,
        "IsTextSubtitleStream": false,
        "SupportsExternalStream": false,
        "AudioSpatialFormat": "None",
    });
    v.as_object_mut()
        .unwrap()
        .extend(base.as_object().unwrap().clone());
    v
}
/// The reader of AVI and TS films leaves 0 where it did not find a number. Saying nothing is better
/// than "0 ch" or a guessed "480p".
fn leave_out_unknown(t: &Track, v: &mut Value) {
    let Some(m) = v.as_object_mut() else { return };
    let mut title = m["DisplayTitle"].as_str().unwrap_or("").to_string();
    if t.kind == "Video" && (t.width == 0 || t.height == 0) {
        m.remove("Width");
        m.remove("Height");
        m.remove("AspectRatio");
        title = title.split_once(' ').map_or(String::new(), |x| x.1.into());
    }
    if t.kind == "Audio" && t.channels == 0 {
        m.remove("Channels");
        m.remove("ChannelLayout");
        title = title.trim_end_matches(" - 0 ch").into();
    }
    if t.kind == "Audio" && t.rate == 0 {
        m.remove("SampleRate");
    }
    m.insert("DisplayTitle".into(), title.into());
}
/// Adds what players need to know about a subtitle track
pub fn subtitle(t: &Track, mut v: Value) -> Value {
    if t.kind != "Subtitle" {
        return v;
    }
    let text = crate::embedded::text(&t.codec);
    v["IsTextSubtitleStream"] = text.into();
    v["SupportsExternalStream"] = text.into();
    v["IsHearingImpaired"] = t
        .title
        .as_deref()
        .is_some_and(|x| {
            x.split(|c: char| !c.is_alphanumeric())
                .any(|w| matches!(w, "SDH" | "CC"))
        })
        .into();
    v
}
/// Leaves the names of files, and takes away where they are. Not the whole field: apps look at the
/// name for its ending.
pub fn hide_places(v: &mut Value) {
    if let Some(p) = v.get_mut("Path") {
        if let Some(s) = p.as_str() {
            *p = s.rsplit(['/', '\\']).next().unwrap_or("").into()
        }
    }
    for k in ["MediaSources", "MediaStreams"] {
        if let Some(a) = v.get_mut(k).and_then(Value::as_array_mut) {
            a.iter_mut().for_each(hide_places)
        }
    }
}
/// Tracks inside the file first, then subtitle files. Subtitles made of pictures cannot be sent, so
/// only players that read them from the film itself get to see them.
pub fn streams(i: &Item) -> Vec<Value> {
    let mut v: Vec<_> = i
        .probe
        .tracks
        .iter()
        .enumerate()
        .filter(|x| x.1.kind != "Subtitle" || crate::embedded::text(&x.1.codec))
        .map(|(n, t)| {
            let mut x = subtitle(t, track(t, n));
            if i.probe.listed_only {
                leave_out_unknown(t, &mut x)
            }
            x
        })
        .collect();
    for (k, s) in i.subs.iter().enumerate() {
        let n = i.probe.tracks.len() + k;
        let lang = s.lang.as_deref().map(language).unwrap_or("Undefined");
        let mut parts = vec![lang.to_string()];
        parts.extend(s.title.clone());
        if s.forced {
            parts.push("Forced".into())
        }
        parts.push("SUBRIP".into());
        parts.push("External".into());
        let hearing = s
            .title
            .as_deref()
            .is_some_and(|t| matches!(t, "SDH" | "CC" | "HI"));
        let mut x = json!({
            "Codec": "subrip",
            "DisplayTitle": parts.join(" - "),
            "Type": "Subtitle",
            "Index": n,
            "IsDefault": false,
            "IsForced": s.forced,
            "IsExternal": true,
            "IsInterlaced": false,
            "IsHearingImpaired": hearing,
            "IsOriginal": false,
            "IsTextSubtitleStream": true,
            "SupportsExternalStream": true,
            "Path": s.path.to_string_lossy(),
            "VideoRange": "Unknown",
            "VideoRangeType": "Unknown",
            "AudioSpatialFormat": "None",
        });
        if let Some(l) = &s.lang {
            x["Language"] = l.clone().into()
        }
        if let Some(t) = &s.title {
            x["Title"] = t.clone().into()
        }
        v.push(x);
    }
    v
}
/// `d`: what is remembered for the person who asks
pub fn media_source(i: &Item, d: Option<&UserData>) -> Value {
    let st = streams(i);
    let secs = i.probe.seconds;
    let mut m = json!({
        "Protocol": "File",
        "Id": i.id,
        "Path": i.path.to_string_lossy(),
        "Type": "Default",
        "Container": i.probe.container,
        "Size": i.size,
        "Name": disc::title(&i.path)
            .or_else(|| i.path.file_stem().map(|s| s.to_string_lossy().into_owned())),
        "IsRemote": false,
        "ETag": md5_hex(&format!("{}:{}", i.id, i.size)),
        "RunTimeTicks": i.ticks(),
        "ReadAtNativeFramerate": false,
        "IgnoreDts": false,
        "IgnoreIndex": false,
        "GenPtsInput": false,
        "SupportsTranscoding": false,
        "SupportsDirectStream": true,
        "SupportsDirectPlay": true,
        "IsInfiniteStream": false,
        "UseMostCompatibleTranscodingProfile": false,
        "RequiresOpening": false,
        "RequiresClosing": false,
        "RequiresLooping": false,
        "SupportsProbing": true,
        "VideoType": "VideoFile",
        "MediaAttachments": [],
        "Formats": [],
        "RequiredHttpHeaders": {},
        "TranscodingSubProtocol": "http",
        "HasSegments": false,
        "DefaultSubtitleStreamIndex": -1,
    });
    if secs > 0.0 && i.probe.size == 0 {
        m["Bitrate"] = ((i.size as f64 * 8.0 / secs) as i64).into()
    }
    let audio: Vec<_> = i
        .probe
        .tracks
        .iter()
        .enumerate()
        .filter(|t| t.1.kind == "Audio")
        .collect();
    if let Some((n, _)) = audio.iter().find(|t| t.1.default).or(audio.first()) {
        m["DefaultAudioStreamIndex"] = (*n).into()
    }
    if let Some(d) = d {
        let t = crate::tracks::shown(i, d);
        // Subtitles that are pictures are not in this list, so they cannot be named here either
        for (k, n) in ["Audio", "Subtitle"]
            .into_iter()
            .filter_map(|k| Some((k, t[k]["Index"].as_i64()?)))
        {
            if n < 0 || st.iter().any(|s| s["Index"] == n) {
                m[format!("Default{k}StreamIndex")] = n.into()
            }
        }
        m["TrackChoices"] = t;
    }
    m["MediaStreams"] = st.into();
    m
}

pub fn item(
    app: &App,
    l: &Seen,
    i: &Item,
    data: Option<&HashMap<String, UserData>>,
    w: &Want,
) -> Value {
    let mut m = Map::new();
    let sid = &app.store.server_id;
    put(&mut m, "Name", Some(i.name.clone().into()));
    put(&mut m, "ServerId", Some(sid.clone().into()));
    put(&mut m, "Id", Some(i.id.clone().into()));
    put(&mut m, "Type", Some(i.kind.name().into()));
    put(&mut m, "IsFolder", Some(i.kind.folder().into()));
    m.insert("ChannelId".into(), Value::Null);
    put(&mut m, "LocationType", Some("FileSystem".into()));
    put(
        &mut m,
        "MediaType",
        Some(if i.kind.folder() { "Unknown" } else { "Video" }.into()),
    );
    put(&mut m, "PremiereDate", i.premiere.map(|p| iso(p).into()));
    put(&mut m, "ProductionYear", i.year.map(Into::into));
    put(&mut m, "OfficialRating", i.official.clone().map(Into::into));
    put(&mut m, "CommunityRating", i.rating.map(Into::into));
    put(&mut m, "CriticRating", i.critic.map(Into::into));
    put(&mut m, "IndexNumber", i.index.map(Into::into));
    put(&mut m, "IndexNumberEnd", i.index_end.map(Into::into));
    put(&mut m, "ParentIndexNumber", i.parent_index.map(Into::into));
    if !i.kind.folder() {
        put(&mut m, "Container", Some(i.probe.container.clone().into()));
        put(&mut m, "RunTimeTicks", Some(i.ticks().into()));
        put(&mut m, "VideoType", Some("VideoFile".into()));
    }
    // Sent whatever is asked for, empty where nothing is known (DtoService.cs, AttachBasicFields).
    // A music video has no album artist there.
    if i.kind == Kind::MusicVideo {
        put(&mut m, "Artists", Some(json!(i.artists)));
        put(
            &mut m,
            "ArtistItems",
            Some(
                i.artists
                    .iter()
                    .map(|a| json!({ "Name": a, "Id": named_id(ARTIST, a) }))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        );
        put(&mut m, "Album", i.album.clone().map(Into::into));
    }
    if w.has("overview") {
        put(&mut m, "Overview", i.overview.clone().map(Into::into))
    }
    if w.has("genres") {
        put(&mut m, "Genres", Some(i.genres.clone().into()));
        put(
            &mut m,
            "GenreItems",
            Some(
                i.genres
                    .iter()
                    .map(|g| json!({ "Name": g, "Id": named_id("Genre", g) }))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        );
    }
    if w.has("datecreated") {
        put(&mut m, "DateCreated", Some(iso(i.created).into()))
    }
    if w.has("sortname") {
        put(&mut m, "SortName", Some(i.sort.clone().into()))
    }
    if w.has("path") {
        put(&mut m, "Path", Some(i.path.display().to_string().into()))
    }
    if w.has("candownload") {
        put(&mut m, "CanDownload", Some((!i.kind.folder()).into()))
    }
    if w.has("candelete") {
        put(&mut m, "CanDelete", Some(false.into()))
    }
    if w.has("providerids") {
        put(&mut m, "ProviderIds", Some(json!(i.ids)))
    }
    if w.has("mediasourcecount") && !i.kind.folder() && w.full {
        put(&mut m, "MediaSourceCount", Some(1.into()))
    }
    if w.has("primaryimageaspectratio") {
        let r = match i.kind {
            Kind::Episode | Kind::View | Kind::Video | Kind::MusicVideo => 16.0 / 9.0,
            _ => 2.0 / 3.0,
        };
        if i.primary.is_some() {
            put(&mut m, "PrimaryImageAspectRatio", Some(r.into()))
        }
    }
    if matches!(
        i.kind,
        Kind::Series | Kind::Season | Kind::View | Kind::Folder
    ) && (w.has("childcount") || w.has("recursiveitemcount"))
    {
        put(&mut m, "ChildCount", Some(l.children(&i.id).count().into()))
    }
    // All videos below it, however deep
    if i.kind == Kind::Folder && w.has("recursiveitemcount") {
        let below = l.descendants(&i.id);
        let n = below.iter().filter(|v| !v.kind.folder()).count();
        put(&mut m, "RecursiveItemCount", Some(n.into()))
    }

    // Kind of picture -> tag as sent -> placeholder, for the item's own pictures and those of its
    // series that are named below
    let mut blurs = Map::new();
    let mut blur = |kind: &str, x: &Image| {
        if let Some(h) = app.store.blur(&x.tag) {
            blurs.entry(kind).or_insert_with(|| json!({}))[l.tag(x)] = h.into()
        }
    };
    let mut tags = Map::new();
    for (k, x) in [
        ("Primary", &i.primary),
        ("Logo", &i.logo),
        ("Thumb", &i.thumb),
    ] {
        if let Some(x) = x {
            tags.insert(k.into(), l.tag(x).into());
            blur(k, x);
        }
    }
    put(&mut m, "ImageTags", Some(tags.into()));
    put(
        &mut m,
        "BackdropImageTags",
        Some(
            i.backdrop
                .iter()
                .map(|b| l.tag(b))
                .collect::<Vec<_>>()
                .into(),
        ),
    );
    i.backdrop.iter().for_each(|x| blur("Backdrop", x));
    if let Some(s) = i.series.as_deref().and_then(|s| l.get(s)) {
        put(&mut m, "SeriesName", Some(s.name.clone().into()));
        put(&mut m, "SeriesId", Some(s.id.clone().into()));
        put(
            &mut m,
            "SeriesPrimaryImageTag",
            s.primary.as_ref().map(|p| l.tag(p).into()),
        );
        s.primary.iter().for_each(|x| blur("Primary", x));
        if let Some(b) = s.backdrop.as_ref().filter(|_| i.backdrop.is_none()) {
            put(&mut m, "ParentBackdropItemId", Some(s.id.clone().into()));
            put(&mut m, "ParentBackdropImageTags", Some(json!([l.tag(b)])));
            blur("Backdrop", b)
        }
        if let Some(b) = &s.logo {
            put(&mut m, "ParentLogoItemId", Some(s.id.clone().into()));
            put(&mut m, "ParentLogoImageTag", Some(l.tag(b).into()));
            blur("Logo", b)
        }
        if let Some(b) = &s.thumb {
            put(&mut m, "ParentThumbItemId", Some(s.id.clone().into()));
            put(&mut m, "ParentThumbImageTag", Some(l.tag(b).into()));
            blur("Thumb", b)
        }
        if w.full {
            put(
                &mut m,
                "SeriesStudio",
                s.studios.first().cloned().map(Into::into),
            )
        }
    }
    put(&mut m, "ImageBlurHashes", Some(blurs.into()));
    // The new kinds always say which folder holds them; the others in full, or where it is asked
    // for, as in Jellyfin
    let new = matches!(i.kind, Kind::Folder | Kind::Video | Kind::MusicVideo);
    if w.full || new || i.kind != Kind::View && w.has("parentid") {
        put(&mut m, "ParentId", Some(i.parent.clone().into()))
    }
    if i.kind == Kind::Episode {
        if let Some(s) = i.season.as_deref().and_then(|s| l.get(s)) {
            put(&mut m, "SeasonId", Some(s.id.clone().into()));
            put(&mut m, "SeasonName", Some(s.name.clone().into()))
        }
    }
    if i.kind == Kind::View {
        // Jellyfin's apps know a mixed library by the absence of the field
        let kind = Some(i.collection.clone()).filter(|k| k != "mixed");
        put(&mut m, "CollectionType", kind.map(Value::from));
        put(&mut m, "DisplayPreferencesId", Some(i.id.clone().into()))
    }
    if let Some(d) = data {
        put(&mut m, "UserData", Some(user_data(l, d, i)))
    }
    if w.has("mediasources") && !i.kind.folder() {
        put(
            &mut m,
            "MediaSources",
            Some(json!([media_source(
                i,
                data.map(|d| d.get(&i.id).unwrap_or(&NOTHING))
            )])),
        )
    }
    if w.has("mediastreams") && !i.kind.folder() {
        put(&mut m, "MediaStreams", Some(streams(i).into()))
    }
    if w.has("people") {
        put(
            &mut m,
            "People",
            Some(
                i.people
                    .iter()
                    .map(|p| {
                        let mut v = json!({
                            "Name": p.name,
                            "Id": named_id("Person", &p.name),
                            "Type": p.kind,
                            "ImageBlurHashes": {},
                        });
                        if !p.role.is_empty() {
                            v["Role"] = p.role.clone().into()
                        }
                        v
                    })
                    .collect::<Vec<_>>()
                    .into(),
            ),
        );
    }
    if w.has("studios") {
        put(
            &mut m,
            "Studios",
            Some(
                i.studios
                    .iter()
                    .map(|g| json!({ "Name": g, "Id": named_id("Studio", g) }))
                    .collect::<Vec<_>>()
                    .into(),
            ),
        )
    }
    if w.has("tags") {
        put(&mut m, "Tags", Some(i.tags.clone().into()))
    }
    if w.has("taglines") {
        put(
            &mut m,
            "Taglines",
            Some(i.tagline.iter().cloned().collect::<Vec<_>>().into()),
        )
    }
    if w.has("originaltitle") {
        put(&mut m, "OriginalTitle", i.original.clone().map(Into::into))
    }
    if w.full {
        let v = i
            .probe
            .tracks
            .iter()
            .find(|t| t.kind == "Video")
            .filter(|v| !i.probe.listed_only || v.width > 0 && v.height > 0);
        put(&mut m, "Width", v.map(|v| v.width.into()));
        put(&mut m, "Height", v.map(|v| v.height.into()));
        for (k, x) in [
            ("Etag", json!(md5_hex(&format!("{}{}", i.id, i.created)))),
            ("EnableMediaSourceDisplay", json!(true)),
            ("PlayAccess", json!("Full")),
            ("ExternalUrls", json!([])),
            ("RemoteTrailers", json!([])),
            (
                "Chapters",
                i.probe
                    .chapters
                    .iter()
                    .map(|c| {
                        json!({
                            "StartPositionTicks": c.at,
                            "Name": c.name,
                            "ImageDateModified": NO_DATE,
                        })
                    })
                    .collect::<Vec<_>>()
                    .into(),
            ),
            ("LocalTrailerCount", json!(0)),
            ("SpecialFeatureCount", json!(0)),
            ("LockedFields", json!([])),
            ("LockData", json!(false)),
            ("ProductionLocations", json!([])),
            ("DisplayPreferencesId", json!(i.id)),
        ] {
            m.insert(k.into(), x);
        }
        if i.ids.contains_key("Imdb") {
            m.insert("ExternalUrls".into(), json!([
                { "Name": "IMDb", "Url": format!("https://www.imdb.com/title/{}", i.ids["Imdb"]) },
            ]));
        }
        if i.kind == Kind::Series {
            let n = l.episodes(&i.id).len();
            m.insert("RecursiveItemCount".into(), n.into());
            m.insert("Status".into(), "Ended".into());
            m.insert("AirDays".into(), json!([]));
        }
        if i.kind.folder() {
            m.insert("DateLastMediaAdded".into(), iso(i.created).into());
        }
    }
    let mut m = Value::Object(m);
    if !l.places {
        hide_places(&mut m)
    }
    m
}
static NOTHING: UserData = UserData {
    position: 0,
    played: false,
    count: 0,
    favorite: false,
    last_played: 0,
    sound: None,
    words: None,
};
pub fn page(items: Vec<Value>, total: usize, start: usize) -> Value {
    json!({ "Items": items, "TotalRecordCount": total, "StartIndex": start })
}

pub fn user(app: &App, u: &User) -> Value {
    let mut c = json!({
        "PlayDefaultAudioTrack": true,
        "SubtitleLanguagePreference": "",
        "DisplayMissingEpisodes": false,
        "GroupedFolders": [],
        "SubtitleMode": "Default",
        "DisplayCollectionsView": false,
        "EnableLocalPassword": false,
        "OrderedViews": [],
        "LatestItemsExcludes": [],
        "MyMediaExcludes": [],
        "HidePlayedInLatest": true,
        "RememberAudioSelections": true,
        "RememberSubtitleSelections": true,
        "EnableNextEpisodeAutoPlay": true,
        "CastReceiverId": "F007D354",
    });
    if let Some(o) = u.config.as_object() {
        c.as_object_mut().unwrap().extend(o.clone())
    }
    // What this server cannot do yet is off, so that apps do not offer it
    let p = json!({
        "IsAdministrator": u.admin,
        "IsHidden": true,
        "EnableCollectionManagement": false,
        "EnableSubtitleManagement": false,
        "EnableLyricManagement": false,
        "IsDisabled": false,
        "BlockedTags": [],
        "AllowedTags": [],
        "EnableUserPreferenceAccess": true,
        "AccessSchedules": [],
        "BlockUnratedItems": [],
        "EnableRemoteControlOfOtherUsers": false,
        "EnableSharedDeviceControl": false,
        "EnableRemoteAccess": true,
        "EnableLiveTvManagement": false,
        "EnableLiveTvAccess": false,
        "EnableMediaPlayback": true,
        "EnableAudioPlaybackTranscoding": false,
        "EnableVideoPlaybackTranscoding": false,
        "EnablePlaybackRemuxing": false,
        "ForceRemoteSourceTranscoding": false,
        "EnableContentDeletion": false,
        "EnableContentDeletionFromFolders": [],
        "EnableContentDownloading": true,
        "EnableSyncTranscoding": false,
        "EnableMediaConversion": false,
        "EnabledDevices": [],
        "EnableAllDevices": true,
        "EnabledChannels": [],
        "EnableAllChannels": true,
        "EnabledFolders": u.limits().unwrap_or(&[]),
        "EnableAllFolders": u.limits().is_none(),
        "InvalidLoginAttemptCount": 0,
        "LoginAttemptsBeforeLockout": -1,
        "MaxActiveSessions": 0,
        "EnablePublicSharing": false,
        "BlockedMediaFolders": [],
        "BlockedChannels": [],
        "RemoteClientBitrateLimit": 0,
        "AuthenticationProviderId": AUTHENTICATION_PROVIDER,
        "PasswordResetProviderId": PASSWORD_RESET_PROVIDER,
        "SyncPlayAccess": "None",
    });
    let mut m = json!({
        "Name": u.name,
        "Username": u.username,
        "Email": u.email,
        "ServerId": app.store.server_id,
        "Id": u.id,
        "HasPassword": true,
        "HasConfiguredPassword": true,
        "HasConfiguredEasyPassword": false,
        "EnableAutoLogin": false,
        "Configuration": c,
        "Policy": p,
    });
    if let Some(p) = app.store.portrait(&u.id) {
        m["PrimaryImageTag"] = p.tag.into();
    }
    if u.last_login > 0 {
        m["LastLoginDate"] = iso(u.last_login).into();
        m["LastActivityDate"] = iso(app
            .store
            .sessions()
            .iter()
            .filter(|s| s.user == u.id)
            .map(|s| s.seen)
            .max()
            .unwrap_or(u.last_login))
        .into()
    }
    m
}
pub fn public_info(app: &App, host: &str) -> Value {
    json!({
        "LocalAddress": format!("http://{host}"),
        "ServerName": app.config().server_name,
        "Version": brand::PROTOCOL_VERSION,
        "ProductName": brand::PROTOCOL_PRODUCT,
        "OperatingSystem": "",
        "Id": app.store.server_id,
        "StartupWizardCompleted": true,
    })
}
pub fn session(app: &App, l: &Seen, s: &Session) -> Value {
    let live = app
        .live
        .read()
        .unwrap()
        .get(&s.token)
        .cloned()
        .unwrap_or_default();
    let caps = live.capabilities.clone().unwrap_or_else(|| {
        json!({
            "PlayableMediaTypes": [],
            "SupportedCommands": [],
            "SupportsMediaControl": false,
            "SupportsPersistentIdentifier": true,
        })
    });
    let mut state = json!({
        "CanSeek": false,
        "IsPaused": false,
        "IsMuted": false,
        "RepeatMode": "RepeatNone",
        "PlaybackOrder": "Default",
    });
    let mut m = json!({
        "AdditionalUsers": [],
        "RemoteEndPoint": live.address,
        "PlayableMediaTypes": caps["PlayableMediaTypes"],
        "SupportedCommands": caps["SupportedCommands"],
        "Id": md5_hex(&s.token),
        "UserId": s.user,
        "UserName": app.store.user(&s.user).map(|u| u.name),
        "Client": s.client,
        "LastActivityDate": iso(s.seen),
        "LastPlaybackCheckIn": if live.reported > 0 { iso(live.reported) } else { NO_DATE.into() },
        "DeviceName": s.device,
        "DeviceId": s.device_id,
        "ApplicationVersion": s.version,
        "IsActive": now() - s.seen < 600 * TICKS,
        "SupportsMediaControl": false,
        "SupportsRemoteControl": false,
        "NowPlayingQueue": [],
        "HasCustomDeviceName": false,
        "ServerId": app.store.server_id,
    });
    if let Some(p) = app.store.portrait(&s.user) {
        m["UserPrimaryImageTag"] = p.tag.into();
    }
    if let Some((i, r)) = live
        .now_playing()
        .and_then(|r| Some((l.get(&norm_id(r["ItemId"].as_str()?)?)?, r)))
    {
        for k in [
            "CanSeek",
            "IsPaused",
            "IsMuted",
            "VolumeLevel",
            "PositionTicks",
            "AudioStreamIndex",
            "SubtitleStreamIndex",
            "MediaSourceId",
            "PlayMethod",
            "RepeatMode",
            "PlaybackOrder",
        ] {
            if let Some(v) = r.get(k).filter(|v| !v.is_null()) {
                state[k] = v.clone()
            }
        }
        m["NowPlayingItem"] = item(
            app,
            l,
            i,
            None,
            &Want::some(vec![
                "PrimaryImageAspectRatio".into(),
                "MediaStreams".into(),
            ]),
        );
    }
    m["Capabilities"] = caps;
    m["PlayState"] = state;
    m
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_app_is_no_longer_playing() {
        use crate::{util::now, util::TICKS, Live};
        let said = |paused: bool, minutes: i64| Live {
            playing: Some(json!({ "ItemId": "a", "IsPaused": paused })),
            reported: now() - minutes * 60 * TICKS,
            ..Default::default()
        };
        assert!(said(false, 4).now_playing().is_some());
        assert!(said(false, 6).now_playing().is_none());
        // Our own app says nothing while a film is paused
        assert!(said(true, 14).now_playing().is_some());
        assert!(said(true, 16).now_playing().is_none());
        assert!(Live::default().now_playing().is_none());
    }
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
    #[test]
    fn names_that_are_not_text() {
        let p = |n: &'static [u8]| Path::new(OsStr::from_bytes(n));
        let mut i = Item::new(Kind::Movie, p(b"/m/\xe9t\xe9.mkv"), "x".into(), "", "");
        i.subs = vec![Subtitle {
            path: p(b"/m/fran\xe7ais.srt").into(),
            lang: None,
            forced: false,
            title: None,
        }];
        let v = media_source(&i, None);
        assert_eq!(
            (v["Path"].as_str(), v["MediaStreams"][0]["Path"].as_str()),
            (
                Some("/m/\u{fffd}t\u{fffd}.mkv"),
                Some("/m/fran\u{fffd}ais.srt")
            )
        );
    }
}
