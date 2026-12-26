//! Music from MusicBrainz, with its cover from the Cover Art Archive, read as MyMediaScanner reads
//! them (`MusicBrainzMapper`, `CoverArtArchiveApi` and `MetadataRepositoryImpl._lookupMusicBrainz`).

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use scanner_domain::catalogue::MediaType;
use scanner_domain::lookup::{self, Answer, Candidate, Coverless, Found, Source, Trouble};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use crate::service::{Ask, Clock, Service};

const RELEASES: &str = "https://musicbrainz.org/ws/2/release/";
const COVERS: &str = "https://coverartarchive.org/";

/// MusicBrainz asks for no more than one request a second.
const EVERY: Duration = Duration::from_millis(1100);
/// The archive has no such rule; this is MyMediaScanner's.
const COVERS_EVERY: Duration = Duration::from_millis(500);

pub struct MusicBrainz {
    releases: Service,
    covers: Service,
}

impl MusicBrainz {
    pub fn new(ask: Ask, clock: Clock) -> Self {
        Self {
            releases: Service::new(ask.clone(), EVERY, clock.clone()),
            covers: Service::new(ask, COVERS_EVERY, clock),
        }
    }

    /// What a barcode is of, and what to keep for the next time (see [`kept`]), if it was one release
    /// and all of it came. It blocks, for some seconds if it has to wait for its turn.
    pub fn by_barcode(
        &self,
        barcode: &str,
        stop: &AtomicBool,
    ) -> Result<(Answer, Option<String>), Trouble> {
        let releases = self.search(format!("barcode:{}", term(barcode)), stop)?;
        let Some(short) = clear(&releases) else {
            let mut ranked = ranked(&releases);
            ranked.truncate(lookup::MOST_CANDIDATES);
            let several = !ranked.is_empty();
            let answer = several.then_some(Answer::Several(ranked));
            return Ok((answer.unwrap_or(Answer::Nothing), None));
        };
        let (found, details) = self.whole(short, stop);
        let keep = details.and_then(|details| serde_json::to_string(&details).ok());
        Ok((Answer::One(Box::new(found)), keep))
    }

    /// One of the releases that were offered, with its cover: [`Answer::One`], or [`Answer::Nothing`] if
    /// it is no longer there. It blocks, as [`Self::by_barcode`] does.
    pub fn by_id(&self, id: &str, stop: &AtomicBool) -> Result<Answer, Trouble> {
        Ok(match self.details(id, stop)? {
            Some(release) => Answer::One(Box::new(self.with_cover(&release, stop))),
            None => Answer::Nothing,
        })
    }

    /// Releases with a title like this one, in the service's order. The only one comes whole. It blocks,
    /// as [`Self::by_barcode`] does.
    pub fn by_title(&self, title: &str, stop: &AtomicBool) -> Result<Answer, Trouble> {
        Ok(match &self.with_title(title, stop)?[..] {
            [] => Answer::Nothing,
            [only] => Answer::One(Box::new(self.whole(only, stop).0)),
            several => {
                let several = several.iter().take(lookup::MOST_CANDIDATES);
                Answer::Several(several.map(Release::candidate).collect())
            }
        })
    }

    /// Where there is a cover for an item, if there is one that is certainly of it: the release's that it
    /// was saved from, or else of the release with its barcode, if one is clearly the likeliest, or of the
    /// only one with its title. An address is never made up, as it is in [`Found`]. It blocks, as [`Self::by_barcode`] does.
    pub fn cover_for(
        &self,
        item: &Coverless,
        stop: &AtomicBool,
    ) -> Result<Option<String>, Trouble> {
        if let Some(release) = &item.release {
            return self.front(Some(release), item.release_group.as_deref(), stop);
        }
        if let Some(barcode) = &item.barcode {
            let releases = self.search(format!("barcode:{}", term(barcode)), stop)?;
            if let Some(release) = clear(&releases)
                && let Some(cover) = self.cover(release, stop)?
            {
                return Ok(Some(cover));
            }
        }
        match &self.with_title(&item.title, stop)?[..] {
            [only] if item.is_called(only.title.as_deref(), only.artist().as_deref()) => {
                self.cover(only, stop)
            }
            _ => Ok(None),
        }
    }

    fn with_title(&self, title: &str, stop: &AtomicBool) -> Result<Vec<Release>, Trouble> {
        // In capitals, AND, OR and NOT are commands. Without the brackets, only the first word would
        // be looked for in the titles.
        let title = term(&title.to_lowercase());
        self.search(format!("release:({title})"), stop)
    }

    fn search(&self, query: String, stop: &AtomicBool) -> Result<Vec<Release>, Trouble> {
        let query = [
            ("query", query),
            ("fmt", "json".into()),
            ("limit", lookup::MOST_CANDIDATES.to_string()),
        ];
        let search: Option<Search> = self.releases.get(&address(RELEASES, &[], &query), stop)?;
        Ok(search
            .and_then(|search| search.releases)
            .unwrap_or_default())
    }

    /// A release that a search gave, with its cover, and its details if they came: the search leaves out
    /// the tracks. Without the details, what it said is still an answer.
    fn whole(&self, short: &Release, stop: &AtomicBool) -> (Found, Option<Release>) {
        let details = short
            .id
            .as_deref()
            .and_then(|id| self.details(id, stop).ok()?);
        let found = self.with_cover(details.as_ref().unwrap_or(short), stop);
        (found, details)
    }

    fn with_cover(&self, release: &Release, stop: &AtomicBool) -> Found {
        let mut found = release.found();
        // A failure is no cover.
        if let Ok(Some(cover)) = self.cover(release, stop) {
            found.cover_url = Some(cover);
        }
        found
    }

    fn details(&self, id: &str, stop: &AtomicBool) -> Result<Option<Release>, Trouble> {
        let query = [
            (
                "inc",
                "recordings artist-credits labels release-groups".into(),
            ),
            ("fmt", "json".into()),
        ];
        self.releases.get(&address(RELEASES, &[id], &query), stop)
    }

    fn cover(&self, release: &Release, stop: &AtomicBool) -> Result<Option<String>, Trouble> {
        let group = release.release_group.as_ref();
        let group = group.and_then(|group| group.id.as_deref());
        self.front(release.id.as_deref(), group, stop)
    }

    /// The front cover of a release, or else of its group.
    fn front(
        &self,
        release: Option<&str>,
        group: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<Option<String>, Trouble> {
        let places = [("release", release), ("release-group", group)];
        for (kind, id) in places {
            let Some(id) = id else { continue };
            let listing: Option<Covers> = self
                .covers
                .get(&address(COVERS, &[kind, id, ""], &[]), stop)?;
            let images = listing
                .and_then(|listing| listing.images)
                .unwrap_or_default();
            if let Some(front) = images.into_iter().find(|image| image.front == Some(true)) {
                let sizes = front.thumbnails.unwrap_or_default();
                return Ok(sizes.large.or(sizes.size_250).or(front.image));
            }
        }
        Ok(None)
    }
}

/// The likeliest first.
fn ranked(releases: &[Release]) -> Vec<Candidate> {
    lookup::rank(releases.iter().map(Release::candidate).collect())
}

/// The one among these that is likelier than the others by far, if there is one.
fn clear(releases: &[Release]) -> Option<&Release> {
    let ranked = ranked(releases);
    let first = lookup::first_is_clear(&ranked).then(|| &ranked[0])?;
    releases
        .iter()
        .find(|release| release.candidate() == *first)
}

/// What [`MusicBrainz::by_barcode`] or MyMediaScanner kept, or `None` if it can't be read.
pub fn kept(json: &str) -> Option<Found> {
    let release: Release = serde_json::from_str(json).ok()?;
    Some(release.found())
}

/// Text to look for, with nothing in it that the search takes for a command. MyMediaScanner escapes the
/// same characters.
fn term(text: &str) -> String {
    let mut term = String::with_capacity(text.len());
    for c in text.chars() {
        if r#"+-!(){}[]^"~*?:\/"#.contains(c) {
            term.push('\\');
        }
        term.push(c);
    }
    term
}

fn address(base: &str, path: &[&str], query: &[(&str, String)]) -> String {
    let mut address = Url::parse(base).expect("it is one of the two above");
    if !path.is_empty() {
        address
            .path_segments_mut()
            .expect("HTTPS addresses have a path")
            .pop_if_empty()
            .extend(path);
    }
    if !query.is_empty() {
        address.query_pairs_mut().extend_pairs(query);
    }
    address.into()
}

#[derive(Deserialize)]
struct Search {
    releases: Option<Vec<Release>>,
}

/// The fields that MyMediaScanner keeps, in its order: a kept answer is this, written out.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Release {
    id: Option<String>,
    title: Option<String>,
    status: Option<String>,
    date: Option<String>,
    country: Option<String>,
    barcode: Option<String>,
    #[serde(default, deserialize_with = "number")]
    score: Option<i64>,
    packaging: Option<String>,
    artist_credit: Option<Vec<ArtistCredit>>,
    release_group: Option<ReleaseGroup>,
    label_info: Option<Vec<LabelInfo>>,
    media: Option<Vec<Medium>>,
    tags: Option<Vec<Tag>>,
    track_count: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
struct ArtistCredit {
    name: Option<String>,
    artist: Option<Artist>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Artist {
    id: Option<String>,
    name: Option<String>,
    sort_name: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct ReleaseGroup {
    id: Option<String>,
    title: Option<String>,
    primary_type: Option<String>,
    secondary_types: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct LabelInfo {
    catalog_number: Option<String>,
    label: Option<LabelName>,
}

#[derive(Debug, Deserialize, Serialize)]
struct LabelName {
    id: Option<String>,
    name: Option<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
struct Medium {
    format: Option<String>,
    disc_count: Option<i64>,
    track_count: Option<i64>,
    tracks: Option<Vec<Track>>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Track {
    id: Option<String>,
    title: Option<String>,
    number: Option<String>,
    length: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
struct Tag {
    count: Option<i64>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Covers {
    images: Option<Vec<Image>>,
}

#[derive(Deserialize)]
struct Image {
    front: Option<bool>,
    image: Option<String>,
    thumbnails: Option<Thumbnails>,
}

#[derive(Default, Deserialize)]
struct Thumbnails {
    large: Option<String>,
    #[serde(rename = "250")]
    size_250: Option<String>,
}

/// The `extra_metadata` that MyMediaScanner stores for a release, its keys in its order.
#[derive(Serialize)]
struct Extra<'a> {
    musicbrainz_release_id: Option<&'a str>,
    musicbrainz_release_group_id: Option<&'a str>,
    musicbrainz_artist_ids: Vec<&'a str>,
    artists: Vec<&'a str>,
    catalogue_number: Option<&'a str>,
    label: Option<&'a str>,
    country: Option<&'a str>,
    release_date: Option<&'a str>,
    release_country: Option<&'a str>,
    packaging: Option<&'a str>,
    status: Option<&'a str>,
    track_count: Option<i64>,
    disc_count: Option<i64>,
    track_listing: Vec<ExtraTrack<'a>>,
}

#[derive(Serialize)]
struct ExtraTrack<'a> {
    position: Option<&'a str>,
    title: Option<&'a str>,
    duration_ms: Option<i64>,
}

/// A number, or a text that holds one: the documentation shows the score as text.
fn number<'de, D: Deserializer<'de>>(from: D) -> Result<Option<i64>, D::Error> {
    Ok(match Value::deserialize(from)? {
        Value::String(text) => text.parse().ok(),
        value => value.as_i64(),
    })
}

fn first<T>(list: &Option<Vec<T>>) -> Option<&T> {
    list.as_ref()?.first()
}

impl Release {
    fn artists(&self) -> Vec<&str> {
        let credits = self.artist_credit.iter().flatten();
        credits
            .filter_map(|credit| {
                let artist = || credit.artist.as_ref()?.name.as_deref();
                credit.name.as_deref().or_else(artist)
            })
            .collect()
    }

    fn artist(&self) -> Option<String> {
        self.artist_credit.as_ref()?;
        Some(self.artists().join(", "))
    }

    fn year(&self) -> Option<i64> {
        self.date.as_ref()?.get(..4)?.parse().ok()
    }

    fn label(&self) -> Option<&str> {
        first(&self.label_info)?.label.as_ref()?.name.as_deref()
    }

    fn catalogue_number(&self) -> Option<&str> {
        first(&self.label_info)?.catalog_number.as_deref()
    }

    fn format(&self) -> Option<String> {
        first(&self.media)?.format.clone()
    }

    fn track_count(&self) -> Option<i64> {
        let medium = first(&self.media).and_then(|medium| medium.track_count);
        medium.or(self.track_count)
    }

    fn candidate(&self) -> Candidate {
        Candidate {
            source_id: self.id.clone().unwrap_or_default(),
            title: self.title.clone().unwrap_or_default(),
            subtitle: self.artist(),
            year: self.year(),
            date: self.date.clone(),
            format: self.format(),
            country: self.country.clone(),
            label: self.label().map(Into::into),
            catalogue_number: self.catalogue_number().map(Into::into),
            track_count: self.track_count(),
            status: self.status.clone(),
            packaging: self.packaging.clone(),
            score: self.score,
            found: None,
        }
    }

    fn found(&self) -> Found {
        let group = self.release_group.as_ref();
        let group_id = group.and_then(|group| group.id.as_deref());
        let credits = self.artist_credit.iter().flatten();
        let media = self.media.iter().flatten();
        let extra = Extra {
            musicbrainz_release_id: self.id.as_deref(),
            musicbrainz_release_group_id: group_id,
            musicbrainz_artist_ids: credits
                .filter_map(|credit| credit.artist.as_ref()?.id.as_deref())
                .collect(),
            artists: self.artists(),
            catalogue_number: self.catalogue_number(),
            label: self.label(),
            country: self.country.as_deref(),
            release_date: self.date.as_deref(),
            release_country: self.country.as_deref(),
            packaging: self.packaging.as_deref(),
            status: self.status.as_deref(),
            track_count: self.track_count(),
            disc_count: first(&self.media).and_then(|medium| medium.disc_count),
            track_listing: media
                .flat_map(|medium| medium.tracks.iter().flatten())
                .map(|track| ExtraTrack {
                    position: track.number.as_deref(),
                    title: track.title.as_deref(),
                    duration_ms: track.length,
                })
                .collect(),
        };
        let tags = self.tags.iter().flatten();
        Found {
            sources: vec![Source::MusicBrainz.name().into()],
            description: None,
            critic_score: None,
            critic_source: None,
            media_type: MediaType::Music,
            title: self.title.clone(),
            subtitle: self.artist(),
            year: self.year(),
            publisher: self.label().map(Into::into),
            format: self.format(),
            genres: tags.filter_map(|tag| tag.name.clone()).collect(),
            cover_url: self
                .id
                .as_ref()
                .map(|id| format!("https://coverartarchive.org/release/{id}/front-250")),
            series_id: group_id.map(|id| format!("mb:{id}")),
            series_name: group.and_then(|group| group.title.clone()),
            extra_metadata: serde_json::to_string(&extra).expect("it is only text and numbers"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::Reply;
    use crate::service::tests::{clock, reply};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    static RUNNING: AtomicBool = AtomicBool::new(false);
    const BARCODE: &str = "5099902894225";

    /// The release in MyMediaScanner's `musicbrainz_mapper_test.dart`.
    fn sample() -> Value {
        json!({
            "id": "abc-123", "title": "Vertigo 2005 // Live From Chicago", "date": "2005-11-11",
            "country": "AU", "barcode": "602498746400", "score": 100, "packaging": "Jewel Case",
            "artist-credit": [{"name": "U2", "artist": {"id": "artist-1", "name": "U2", "sort-name": "U2"}}],
            "release-group": {"id": "rg-456", "title": "Vertigo 2005 // Live From Chicago", "primary-type": "Album"},
            "label-info": [{"catalog-number": "9874640", "label": {"id": "label-1", "name": "Island Records"}}],
            "media": [{"format": "DVD", "track-count": 2, "tracks": [
                {"id": "track-1", "title": "City of Blinding Lights", "number": "1", "length": 300000},
                {"id": "track-2", "title": "Vertigo", "number": "2", "length": 250000}]}],
            "tags": [{"count": 5, "name": "rock"}, {"count": 3, "name": "live"}]
        })
    }

    fn release(value: Value) -> Release {
        serde_json::from_value(value).unwrap()
    }

    type Asked = Arc<Mutex<Vec<String>>>;

    /// Answers each address with the first of `answers` whose text is in it, or "not found".
    fn music(answers: Vec<(&'static str, Reply)>) -> (MusicBrainz, Asked) {
        let asked = Asked::default();
        let list = asked.clone();
        let ask: Ask = Arc::new(move |address| {
            list.lock().unwrap().push(address.into());
            let answer = answers.iter().find(|(part, _)| address.contains(part));
            Ok(answer.map_or(reply(404, ""), |(_, reply)| reply.clone()))
        });
        (MusicBrainz::new(ask, clock().0), asked)
    }

    fn found(releases: Value) -> Reply {
        reply(200, &json!({"count": 1, "releases": releases}).to_string())
    }

    fn one(answer: Answer) -> Found {
        match answer {
            Answer::One(found) => *found,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_release_is_read_as_mymediascanner_reads_it() {
        let found = release(sample()).found();
        assert_eq!(
            found,
            Found {
                sources: vec![Source::MusicBrainz.name().into()],
                description: None,
                critic_score: None,
                critic_source: None,
                media_type: MediaType::Music,
                title: Some("Vertigo 2005 // Live From Chicago".into()),
                subtitle: Some("U2".into()),
                year: Some(2005),
                publisher: Some("Island Records".into()),
                format: Some("DVD".into()),
                genres: vec!["rock".into(), "live".into()],
                cover_url: Some("https://coverartarchive.org/release/abc-123/front-250".into()),
                series_id: Some("mb:rg-456".into()),
                series_name: Some("Vertigo 2005 // Live From Chicago".into()),
                // The keys in its order, and those it has nothing for.
                extra_metadata: concat!(
                    r#"{"musicbrainz_release_id":"abc-123","musicbrainz_release_group_id":"rg-456","#,
                    r#""musicbrainz_artist_ids":["artist-1"],"artists":["U2"],"#,
                    r#""catalogue_number":"9874640","label":"Island Records","country":"AU","#,
                    r#""release_date":"2005-11-11","release_country":"AU","packaging":"Jewel Case","#,
                    r#""status":null,"track_count":2,"disc_count":null,"track_listing":["#,
                    r#"{"position":"1","title":"City of Blinding Lights","duration_ms":300000},"#,
                    r#"{"position":"2","title":"Vertigo","duration_ms":250000}]}"#
                )
                .into(),
            }
        );
    }

    #[test]
    fn a_release_with_next_to_nothing_is_read_too() {
        for minimal in [
            json!({"id": "min-1", "title": "Minimal"}),
            json!({"id": "min-1", "title": "Minimal", "date": "", "artist-credit": null, "media": [],
                "label-info": [{"catalog-number": null, "label": null}], "tags": null}),
        ] {
            let found = release(minimal).found();
            assert_eq!(found.title.as_deref(), Some("Minimal"));
            assert_eq!(
                (
                    found.subtitle,
                    found.year,
                    found.publisher,
                    found.format,
                    found.series_id
                ),
                (None, None, None, None, None)
            );
            assert!(found.genres.is_empty());
        }
        assert_eq!(release(json!({"title": "No ID"})).found().cover_url, None);
        assert_eq!(release(json!({"title": "No ID"})).candidate().source_id, "");
    }

    #[test]
    fn several_artists_and_discs_are_kept_in_their_order() {
        let found = release(json!({
            "id": "rel-1", "title": "Example", "status": "Official", "date": "2001-06-14",
            "country": "GB", "packaging": "Jewel Case",
            "artist-credit": [{"name": "A", "joinphrase": " & ", "artist": {"id": "art-1", "name": "A"}},
                {"name": null, "artist": {"id": "art-2", "name": "Ünï \"B\""}}],
            "media": [{"format": "CD", "disc-count": 2, "track-count": 12, "tracks": [{"number": "1", "title": "a"}]},
                {"format": "DVD", "tracks": [{"number": "1", "title": "b", "length": 5}]}]
        }))
        .found();
        assert_eq!(found.subtitle.as_deref(), Some("A, Ünï \"B\""));
        assert_eq!(found.format.as_deref(), Some("CD"));
        assert_eq!(
            found.extra_metadata,
            concat!(
                r#"{"musicbrainz_release_id":"rel-1","musicbrainz_release_group_id":null,"#,
                r#""musicbrainz_artist_ids":["art-1","art-2"],"artists":["A","Ünï \"B\""],"#,
                r#""catalogue_number":null,"label":null,"country":"GB","release_date":"2001-06-14","#,
                r#""release_country":"GB","packaging":"Jewel Case","status":"Official","#,
                r#""track_count":12,"disc_count":2,"track_listing":["#,
                r#"{"position":"1","title":"a","duration_ms":null},"#,
                r#"{"position":"1","title":"b","duration_ms":5}]}"#
            )
        );
    }

    #[test]
    fn a_candidate_has_what_tells_two_releases_apart() {
        let mut value = sample();
        value["status"] = json!("Official");
        assert_eq!(
            release(value).candidate(),
            Candidate {
                source_id: "abc-123".into(),
                title: "Vertigo 2005 // Live From Chicago".into(),
                subtitle: Some("U2".into()),
                year: Some(2005),
                date: Some("2005-11-11".into()),
                format: Some("DVD".into()),
                country: Some("AU".into()),
                label: Some("Island Records".into()),
                catalogue_number: Some("9874640".into()),
                track_count: Some(2),
                status: Some("Official".into()),
                packaging: Some("Jewel Case".into()),
                score: Some(100),
                found: None,
            }
        );
        // The first medium's count, or else the release's. The documentation has the score as text.
        let other = release(json!({"track-count": 9, "media": [{"format": "CD"}], "score": "87",
            "label-info": [{"catalog-number": null}, {"catalog-number": "2", "label": {"name": "Second"}}]}))
        .candidate();
        assert_eq!((other.track_count, other.score), (Some(9), Some(87)));
        assert_eq!(
            (other.label, other.catalogue_number),
            (None, None),
            "only the first label"
        );
    }

    #[test]
    fn one_release_is_taken_with_its_details_and_its_cover() {
        let (music, asked) = music(vec![
            ("/release/?", found(json!([{"id": "abc-123", "title": "Short"}]))),
            ("musicbrainz.org/ws/2/release/abc-123", reply(200, &sample().to_string())),
            (
                "coverartarchive.org/release/abc-123",
                reply(200, &json!({"images": [
                    {"front": false, "thumbnails": {"large": "https://example.com/back.jpg"}},
                    {"front": true, "image": "http://example.com/full.jpg", "thumbnails": {"250": "http://example.com/250.jpg", "large": "http://example.com/large.jpg"}}
                ]}).to_string()),
            ),
        ]);
        let (answer, keep) = music.by_barcode("012345678905", &RUNNING).unwrap();
        let found = one(answer);
        assert_eq!(found.subtitle.as_deref(), Some("U2"));
        assert_eq!(
            found.cover_url.as_deref(),
            Some("http://example.com/large.jpg")
        );
        assert_eq!(
            *asked.lock().unwrap(),
            [
                "https://musicbrainz.org/ws/2/release/?query=barcode%3A012345678905&fmt=json&limit=5",
                "https://musicbrainz.org/ws/2/release/abc-123?inc=recordings+artist-credits+labels+release-groups&fmt=json",
                "https://coverartarchive.org/release/abc-123/",
            ]
        );
        // What is kept reads back as the same release, but for the cover, as in MyMediaScanner.
        let again = kept(&keep.unwrap()).unwrap();
        assert_eq!(again.extra_metadata, found.extra_metadata);
        assert_eq!(
            again.cover_url.as_deref(),
            Some("https://coverartarchive.org/release/abc-123/front-250")
        );
    }

    #[test]
    fn a_search_term_cannot_change_the_search() {
        assert_eq!(term("012345678905"), "012345678905");
        assert_eq!(term(r#"1 OR a:"b*\"#), r#"1 OR a\:\"b\*\\"#);
        assert_eq!(term("C++ (S-O) é/?"), r"C\+\+ \(S\-O\) é\/\?");
        let (music, asked) = music(vec![]);
        music.by_barcode("1*", &RUNNING).unwrap();
        assert!(asked.lock().unwrap()[0].contains("query=barcode%3A1%5C*&"));
    }

    #[test]
    fn what_is_kept_is_the_row_mymediascanner_writes() {
        // `MusicBrainzReleaseDto.toJson()`: every field in its order, with its nulls.
        let row = concat!(
            r#"{"id":"rel-1","title":"T","status":null,"date":null,"country":null,"barcode":null,"#,
            r#""score":null,"packaging":null,"artist-credit":[{"name":"A","artist":{"id":"a","name":"A","sort-name":null}}],"#,
            r#""release-group":{"id":"g","title":null,"primary-type":null,"secondary-types":null},"#,
            r#""label-info":[{"catalog-number":null,"label":{"id":"l","name":"L"}}],"#,
            r#""media":[{"format":"CD","disc-count":null,"track-count":1,"tracks":[{"id":"t","title":"x","number":"1","length":1}]}],"#,
            r#""tags":[{"count":1,"name":"rock"}],"track-count":null}"#
        );
        let read: Release = serde_json::from_str(row).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), row);
        assert_eq!(kept(row).unwrap().publisher.as_deref(), Some("L"));
        assert_eq!(kept("{\"media\":7}"), None);
    }

    #[test]
    fn nothing_is_an_answer_and_a_failure_is_not_nothing() {
        for (reply, expected) in [
            (found(json!([])), Ok((Answer::Nothing, None))),
            (
                reply(200, r#"{"count":0,"releases":null}"#),
                Ok((Answer::Nothing, None)),
            ),
            (reply(200, "{\"releases\":"), Err(Trouble::Unreadable)),
            (reply(500, ""), Err(Trouble::Unreachable)),
        ] {
            let (music, asked) = music(vec![("/release/?", reply)]);
            assert_eq!(music.by_barcode(BARCODE, &RUNNING), expected);
            assert_eq!(asked.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn several_are_offered_best_first_unless_one_is_clear() {
        let cd = |id: &str, status: &str, score: Value| {
            json!({"id": id, "title": id, "status": status, "score": score,
                "media": [{"format": "CD", "track-count": 10}]})
        };
        // MyMediaScanner's own cases.
        let offered = |releases: Value| {
            let (music, asked) = music(vec![("/release/?", found(releases))]);
            let answer = music.by_barcode(BARCODE, &RUNNING).unwrap();
            (answer, asked.lock().unwrap().len())
        };
        let (answer, asked) = offered(json!([
            cd("b", "Official", json!(95)),
            cd("a", "Official", json!(100))
        ]));
        let (Answer::Several(candidates), None) = answer else {
            panic!("{answer:?}");
        };
        let ids: Vec<_> = candidates.iter().map(|c| c.source_id.as_str()).collect();
        assert_eq!((ids, asked), (vec!["a", "b"], 1));
        for (releases, taken) in [
            (
                json!([
                    cd("bootleg", "Bootleg", json!(null)),
                    cd("official", "Official", json!(null))
                ]),
                "official",
            ),
            (
                json!([
                    cd("weak", "Official", json!(60)),
                    cd("dominant", "Official", json!(100))
                ]),
                "dominant",
            ),
        ] {
            let ((answer, _), _) = offered(releases);
            assert_eq!(one(answer).title.as_deref(), Some(taken));
        }
        let many: Vec<_> = (0..7)
            .map(|n| cd(&n.to_string(), "Official", json!(90)))
            .collect();
        let ((answer, _), _) = offered(json!(many));
        assert!(matches!(answer, Answer::Several(candidates) if candidates.len() == 5));
    }

    #[test]
    fn without_the_details_the_short_answer_is_shown_but_not_kept() {
        for details in [
            reply(500, ""),
            reply(503, ""),
            reply(404, ""),
            reply(200, "?"),
        ] {
            let (music, _) = music(vec![
                ("/release/?", found(json!([sample()]))),
                ("musicbrainz.org/ws/2/release/abc-123", details),
            ]);
            let (answer, keep) = music.by_barcode(BARCODE, &RUNNING).unwrap();
            assert_eq!(one(answer).subtitle.as_deref(), Some("U2"));
            assert_eq!(keep, None);
        }
    }

    #[test]
    fn a_release_that_was_chosen_is_fetched_whole_or_not_at_all() {
        let release = "musicbrainz.org/ws/2/release/abc-123";
        let (music, asked) = music(vec![
            (release, reply(200, &sample().to_string())),
            (
                "coverartarchive.org/release/abc-123",
                reply(
                    200,
                    r#"{"images":[{"front":true,"image":"https://example.com/f.jpg"}]}"#,
                ),
            ),
        ]);
        let found = one(music.by_id("abc-123", &RUNNING).unwrap());
        assert_eq!(found.subtitle.as_deref(), Some("U2"));
        assert_eq!(
            found.cover_url.as_deref(),
            Some("https://example.com/f.jpg")
        );
        assert_eq!(asked.lock().unwrap().len(), 2, "the search isn't repeated");
        for (details, expected) in [
            (reply(404, ""), Ok(Answer::Nothing)),
            (reply(500, ""), Err(Trouble::Unreachable)),
            (reply(403, ""), Err(Trouble::Refused)),
            (reply(200, "?"), Err(Trouble::Unreadable)),
        ] {
            let (music, asked) = self::music(vec![(release, details)]);
            assert_eq!(music.by_id("abc-123", &RUNNING), expected);
            assert_eq!(asked.lock().unwrap().len(), 1);
        }
        let (music, asked) = self::music(vec![(release, reply(200, "{}"))]);
        music.by_id("abc-123", &AtomicBool::new(true)).unwrap_err();
        assert!(asked.lock().unwrap().is_empty(), "nobody wants it any more");
    }

    #[test]
    fn a_cover_is_the_releases_or_its_groups() {
        let images = |image: Value| reply(200, &json!({"images": [image]}).to_string());
        let front = |thumbnails: Value| json!({"front": true, "image": "https://example.com/full.jpg", "thumbnails": thumbnails});
        let own = "coverartarchive.org/release/abc-123";
        let group = "coverartarchive.org/release-group/rg-456";
        let usual = "https://coverartarchive.org/release/abc-123/front-250";
        let back = json!({"front": false, "image": "https://example.com/back.jpg"});
        for (covers, expected, requests) in [
            (
                vec![(
                    own,
                    images(front(json!({"250": "https://example.com/250.jpg"}))),
                )],
                "https://example.com/250.jpg",
                1,
            ),
            (
                vec![(own, images(front(json!(null))))],
                "https://example.com/full.jpg",
                1,
            ),
            (
                vec![(
                    group,
                    images(front(json!({"large": "https://example.com/rg.jpg"}))),
                )],
                "https://example.com/rg.jpg",
                2,
            ),
            (
                vec![
                    (own, images(back)),
                    (
                        group,
                        images(front(json!({"large": "https://example.com/rg.jpg"}))),
                    ),
                ],
                "https://example.com/rg.jpg",
                2,
            ),
            (vec![], usual, 2),
            // It is busy, so it isn't asked about the group either.
            (vec![(own, reply(503, ""))], usual, 1),
        ] {
            let mut answers = vec![
                ("/release/?", found(json!([sample()]))),
                (
                    "musicbrainz.org/ws/2/release/abc-123",
                    reply(200, &sample().to_string()),
                ),
            ];
            answers.extend(covers);
            let (music, asked) = music(answers);
            let (answer, keep) = music.by_barcode(BARCODE, &RUNNING).unwrap();
            assert_eq!(one(answer).cover_url.as_deref(), Some(expected));
            assert!(keep.is_some(), "without a cover it is still the answer");
            let asked = asked.lock().unwrap();
            let covers = asked
                .iter()
                .filter(|a| a.contains("coverartarchive"))
                .count();
            assert_eq!(covers, requests, "{asked:?}");
        }
    }

    #[test]
    fn a_title_is_looked_for_whole_and_not_as_a_command() {
        let (music, asked) = music(vec![]);
        assert_eq!(
            music.by_title("NOT Fragile (Live)", &RUNNING),
            Ok(Answer::Nothing)
        );
        let asked = Url::parse(&asked.lock().unwrap()[0]).unwrap();
        let query: Vec<_> = asked.query_pairs().collect();
        assert_eq!(query[0].1, r"release:(not fragile \(live\))");
        assert_eq!(query[2], ("limit".into(), "5".into()));
    }

    #[test]
    fn the_only_release_with_a_title_comes_whole_with_its_cover() {
        let covers = json!({"images": [{"front": true, "image": "https://example.com/c.jpg"}]});
        let (music, asked) = music(vec![
            (
                "query=release",
                found(json!([{"id": "a", "title": "Short"}])),
            ),
            ("release/a?inc", reply(200, r#"{"id":"a","title":"Whole"}"#)),
            (
                "coverartarchive.org/release/a/",
                reply(200, &covers.to_string()),
            ),
        ]);
        let found = one(music.by_title("whole", &RUNNING).unwrap());
        assert_eq!(found.title.as_deref(), Some("Whole"));
        assert_eq!(
            found.cover_url.as_deref(),
            Some("https://example.com/c.jpg")
        );
        assert_eq!(asked.lock().unwrap().len(), 3);
    }

    #[test]
    fn several_releases_with_a_title_stay_in_the_services_order() {
        // By barcode, the second would be taken: it is official, and more complete.
        let (music, asked) = music(vec![(
            "query=release",
            found(json!([
                {"id": "a", "title": "One"},
                {"id": "b", "title": "Two", "status": "Official", "date": "2001", "country": "GB"}
            ])),
        )]);
        let Answer::Several(releases) = music.by_title("x", &RUNNING).unwrap() else {
            panic!("there are two");
        };
        let ids: Vec<_> = releases.iter().map(|release| &*release.source_id).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(asked.lock().unwrap().len(), 1);
        let (music, _) = self::music(vec![("query=release", reply(503, ""))]);
        assert!(matches!(
            music.by_title("x", &RUNNING),
            Err(Trouble::Busy { .. })
        ));
    }

    fn album(barcode: &str) -> Coverless {
        let mut item = Coverless::new("i", MediaType::Music, barcode, "An Album").unwrap();
        item.creator = Some("A Band".into());
        item
    }

    fn picture(address: &str) -> Reply {
        reply(
            200,
            &json!({"images": [{"front": true, "image": address}]}).to_string(),
        )
    }

    /// What was asked: whose cover, or the search.
    fn steps(asked: &Asked) -> Vec<String> {
        let asked = asked.lock().unwrap();
        let steps = asked.iter().map(|address| {
            let address = Url::parse(address).unwrap();
            let query = address.query_pairs().find(|(key, _)| key == "query");
            query.map_or(address.path().into(), |(_, query)| query.into_owned())
        });
        steps.collect()
    }

    #[test]
    fn the_cover_of_a_known_release_is_asked_for_without_a_search() {
        let mut item = album(BARCODE);
        item.release = Some("r-1".into());
        item.release_group = Some("g-1".into());
        let own = "coverartarchive.org/release/r-1/";
        let group = "coverartarchive.org/release-group/g-1/";
        let (music, asked) = music(vec![(group, picture("https://example.com/g.jpg"))]);
        assert_eq!(
            music.cover_for(&item, &RUNNING),
            Ok(Some("https://example.com/g.jpg".into()))
        );
        assert_eq!(steps(&asked), ["/release/r-1/", "/release-group/g-1/"]);

        // It is this release, so no other is looked for, and no address is made up.
        let (music, asked) = self::music(vec![]);
        assert_eq!(music.cover_for(&item, &RUNNING), Ok(None));
        assert_eq!(asked.lock().unwrap().len(), 2);

        // Not to know is not the same as that there is none.
        let (music, _) = self::music(vec![(own, reply(500, ""))]);
        assert_eq!(music.cover_for(&item, &RUNNING), Err(Trouble::Unreachable));
    }

    #[test]
    fn a_cover_is_looked_for_by_barcode_and_then_by_title() {
        let by_barcode = "query=barcode";
        let by_title = "query=release";
        let one = json!([{"id": "a", "title": "Anything"}]);
        let named = |title: &str, artist: &str| {
            found(json!([{"id": "b", "title": title, "artist-credit": [{"name": artist}]}]))
        };
        let two = json!([{"id": "b", "title": "An Album"}, {"id": "c", "title": "An Album"}]);
        let a = ("release/a/", picture("https://example.com/a.jpg"));
        let b = ("release/b/", picture("https://example.com/b.jpg"));
        for (answers, expected, steps_taken) in [
            (
                vec![(by_barcode, found(one.clone())), a.clone()],
                Some("a"),
                2,
            ),
            (
                vec![(by_title, named("an album", "A Band")), b.clone()],
                Some("b"),
                3,
            ),
            // A release without a cover.
            (
                vec![
                    (by_barcode, found(one)),
                    (by_title, named("An Album", "A Band")),
                    b.clone(),
                ],
                Some("b"),
                4,
            ),
            // Several, or something else.
            (
                vec![
                    (by_barcode, found(two.clone())),
                    (by_title, found(two)),
                    b.clone(),
                ],
                None,
                2,
            ),
            (
                vec![(by_title, named("An Album II", "A Band")), b.clone()],
                None,
                2,
            ),
            (vec![(by_title, named("An Album", "Others")), b], None, 2),
            (vec![], None, 2),
        ] {
            let (music, asked) = music(answers);
            let cover = expected.map(|id| format!("https://example.com/{id}.jpg"));
            assert_eq!(
                music.cover_for(&album(BARCODE), &RUNNING),
                Ok(cover),
                "{asked:?}"
            );
            assert_eq!(steps(&asked).len(), steps_taken, "{asked:?}");
        }
        // Without a barcode, by its title alone.
        let (music, asked) = music(vec![]);
        assert_eq!(music.cover_for(&album("MANUAL-1"), &RUNNING), Ok(None));
        assert_eq!(steps(&asked), ["release:(an album)"]);
        let (music, asked) = self::music(vec![(by_barcode, reply(503, ""))]);
        assert!(matches!(
            music.cover_for(&album(BARCODE), &RUNNING),
            Err(Trouble::Busy { .. })
        ));
        assert_eq!(asked.lock().unwrap().len(), 1);
    }
}
