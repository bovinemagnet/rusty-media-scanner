//! The services that know what a barcode is of. This crate and the covers' part of the app are the
//! only ones that use the network, both through [`net`], and only once the user has turned them on
//! (decision record 0006).

pub mod musicbrainz;
pub mod net;
pub mod open_library;
pub mod service;

use std::sync::atomic::AtomicBool;

use scanner_domain::lookup::{Answer, Found, Source, Trouble};

/// The services, each with its own turn and rest.
pub struct Services {
    music: musicbrainz::MusicBrainz,
    books: open_library::OpenLibrary,
}

impl Services {
    pub fn new(ask: service::Ask, clock: service::Clock) -> Self {
        Self {
            music: musicbrainz::MusicBrainz::new(ask.clone(), clock.clone()),
            books: open_library::OpenLibrary::new(ask, clock),
        }
    }

    /// What a service knows of a barcode, and what to keep of it for [`kept`].
    pub fn by_barcode(
        &self,
        source: Source,
        barcode: &str,
        stop: &AtomicBool,
    ) -> Result<(Answer, Option<String>), Trouble> {
        match source {
            Source::MusicBrainz => self.music.by_barcode(barcode, stop),
            Source::OpenLibrary => self.books.by_isbn(barcode, stop),
        }
    }

    /// One of several that MusicBrainz offered. Open Library has one book for an ISBN.
    pub fn release(&self, id: &str, stop: &AtomicBool) -> Result<Answer, Trouble> {
        self.music.by_id(id, stop)
    }
}

/// Reads an answer that was kept, here or in MyMediaScanner.
pub fn kept(source: Source, json: &str) -> Option<Found> {
    match source {
        Source::MusicBrainz => musicbrainz::kept(json),
        Source::OpenLibrary => open_library::kept(json),
    }
}
