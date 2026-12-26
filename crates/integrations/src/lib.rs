//! The services that know what a barcode is of. This crate and the covers' part of the app are the
//! only ones that use the network, both through [`net`], and only once the user has turned them on
//! (decision record 0006).

pub mod musicbrainz;
pub mod net;
pub mod service;
