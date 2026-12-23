//! Covers from the services that supplied them (decision record 0005, item 23). Nothing is asked of
//! anyone until the user turns them on, and then only for the items on screen.
//!
//! GPUI can load an image from an address by itself, but it decodes it at full size, keeps every one
//! it has loaded, follows a redirect to plain HTTP and puts the address in its errors.

use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, v_flex};
use gpui_kit::{
    App, Context, Div, ElementId, InteractiveElement as _, ObjectFit, ParentElement as _, Pixels,
    RenderImage, Styled as _, StyledImage as _, Task, div, img, px,
};
use image::ImageDecoder as _;
use sha2::{Digest as _, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};

/// Gets what is at a cover's address. It blocks, so it runs in the background.
pub type Fetch = Arc<dyn Fn(&str) -> Result<Vec<u8>, Failure> + Send + Sync>;

/// How many are read or fetched at once.
const AT_ONCE: usize = 4;
/// The largest file that is taken for a cover.
const MOST_BYTES: u64 = 10 * 1024 * 1024;
/// The widest or tallest picture that is decoded, and how much memory that may take.
const LARGEST_SIDE: u32 = 10_000;
const MOST_DECODING: u64 = 64 * 1024 * 1024;
/// How long a service has to answer with the whole cover.
const TIMEOUT: Duration = Duration::from_secs(20);
/// How soon a cover that couldn't be reached is tried again, if it is still on screen.
const TRY_AGAIN: Duration = Duration::from_secs(60);
/// Decoded covers kept in memory. Those on screen count too, but are never let go of.
const IN_MEMORY: usize = 64 * 1024 * 1024;
/// Covers kept in the library's folder, as they came.
const ON_DISK: u64 = 256 * 1024 * 1024;
/// Heights go up in these steps, as MyMediaScanner's widths do, so that resizing the window doesn't
/// decode every cover again for each pixel.
const STEP: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    /// It may work later.
    Unreachable,
    /// There is no cover there, or not one this app can show.
    NoCover,
}

/// Who shows the covers. Each says what it has on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Viewer {
    Grid,
    Panel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    /// As it is stored (`media_items.cover_url`).
    pub address: String,
    /// In pixels of the display.
    pub height: u32,
}

struct Cover {
    image: Arc<RenderImage>,
    /// The height it was decoded for. The picture may be smaller.
    height: u32,
    /// When it was last on screen: a count of the times anything was.
    seen: u64,
}

pub struct Covers {
    on: bool,
    fetch: Fetch,
    kept: Option<Arc<Kept>>,
    /// What each viewer has on screen, in the order it is to be loaded.
    wanted: HashMap<Viewer, Vec<Wanted>>,
    /// By the address as it is stored.
    ready: HashMap<String, Cover>,
    loading: HashMap<String, Task<()>>,
    failed: HashMap<String, (Failure, Instant)>,
    /// Until the ones that couldn't be reached are tried again.
    again: Option<Task<()>>,
    seen: u64,
    in_memory: usize,
    /// How much of it is allowed, unless what is on screen takes more.
    most_in_memory: usize,
    /// Set when covers are turned off, for the loads under way.
    stop: Arc<AtomicBool>,
}

impl Covers {
    /// `folder` is where they are kept, made when the first one is; `None` keeps none.
    pub fn new(folder: Option<PathBuf>, on: bool, fetch: Fetch) -> Self {
        Self {
            on,
            fetch,
            kept: folder.map(|folder| Arc::new(Kept::new(folder, ON_DISK))),
            wanted: HashMap::new(),
            ready: HashMap::new(),
            loading: HashMap::new(),
            failed: HashMap::new(),
            again: None,
            seen: 0,
            in_memory: 0,
            most_in_memory: IN_MEMORY,
            stop: Arc::default(),
        }
    }

    /// How many are being read or fetched.
    #[cfg(all(test, feature = "ui-tests"))]
    pub fn under_way(&self) -> usize {
        self.loading.len()
    }

    /// Puts `fetch` in the place of the network.
    #[cfg(any(feature = "measure", all(test, feature = "ui-tests")))]
    pub fn answer_with(&mut self, fetch: Fetch) {
        self.fetch = fetch;
    }

    /// How many covers the grid wants, how many of those are there, and the bytes all of them take.
    #[cfg(feature = "measure")]
    pub fn on_show(&self) -> (usize, usize, usize) {
        let cards = self.wanted.get(&Viewer::Grid).map_or(&[][..], |all| all);
        let there = |wanted: &&Wanted| self.ready.contains_key(&wanted.address);
        (
            cards.len(),
            cards.iter().filter(there).count(),
            self.in_memory,
        )
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Off forgets every cover in memory and asks for nothing more. Those kept in the folder stay,
    /// so that turning covers on again asks nobody for them twice.
    pub fn turn(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.on == on {
            return;
        }
        self.on = on;
        self.stop.store(true, Ordering::SeqCst);
        self.stop = Arc::default();
        self.loading.clear();
        self.failed.clear();
        self.again = None;
        self.wanted.clear();
        self.in_memory = 0;
        for (_, cover) in self.ready.drain() {
            cx.drop_image(cover.image, None);
        }
        cx.notify();
    }

    /// Says what `viewer` has on screen, in place of what it had. Only that is loaded: a cover that
    /// has been scrolled past before its turn is never asked for.
    pub fn want(&mut self, viewer: Viewer, covers: Vec<Wanted>, cx: &mut Context<Self>) {
        if !self.on {
            return;
        }
        self.seen += 1;
        for wanted in &covers {
            if let Some(cover) = self.ready.get_mut(&wanted.address) {
                cover.seen = self.seen;
            }
        }
        if self.wanted.get(&viewer) == Some(&covers) {
            return;
        }
        self.wanted.insert(viewer, covers);
        // After the draw: a list asks for its first row, to measure it, before the ones in view.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |covers, cx| covers.start(cx));
        });
    }

    pub fn get(&self, address: &str) -> Option<Arc<RenderImage>> {
        Some(self.ready.get(address)?.image.clone())
    }

    /// Loads what is on screen and isn't loaded yet, a few at a time.
    fn start(&mut self, cx: &mut Context<Self>) {
        while self.loading.len() < AT_ONCE {
            let now = cx.background_executor().now();
            let next = [Viewer::Panel, Viewer::Grid]
                .into_iter()
                .filter_map(|viewer| self.wanted.get(&viewer))
                .flatten()
                .find(|wanted| self.is_missing(wanted, now))
                .cloned();
            let Some(wanted) = next else {
                return;
            };
            let Some(address) = https(&wanted.address) else {
                self.failed.insert(wanted.address, (Failure::NoCover, now));
                continue;
            };
            let height = steps(wanted.height);
            let (fetch, kept, stop) = (self.fetch.clone(), self.kept.clone(), self.stop.clone());
            let loaded = cx
                .background_executor()
                .spawn(async move { load(&address, height, &fetch, kept.as_deref(), &stop) });
            let stored = wanted.address.clone();
            let task = cx.spawn(async move |this, cx| {
                let loaded = loaded.await;
                let _ = this.update(cx, |covers, cx| covers.loaded(stored, height, loaded, cx));
            });
            self.loading.insert(wanted.address, task);
        }
    }

    fn is_missing(&self, wanted: &Wanted, now: Instant) -> bool {
        let address = &wanted.address;
        let large_enough = |cover: &Cover| cover.height >= steps(wanted.height);
        !self.loading.contains_key(address)
            && !self.ready.get(address).is_some_and(large_enough)
            && match self.failed.get(address) {
                None => true,
                Some((Failure::NoCover, _)) => false,
                Some((Failure::Unreachable, at)) => now.duration_since(*at) >= TRY_AGAIN,
            }
    }

    fn loaded(
        &mut self,
        address: String,
        height: u32,
        loaded: Result<RenderImage, Failure>,
        cx: &mut Context<Self>,
    ) {
        self.loading.remove(&address);
        match loaded {
            Ok(image) => {
                self.failed.remove(&address);
                self.in_memory += bytes(&image);
                let cover = Cover {
                    image: Arc::new(image),
                    height,
                    seen: self.seen,
                };
                if let Some(smaller) = self.ready.insert(address, cover) {
                    self.let_go(smaller, cx);
                }
                self.make_room(cx);
                cx.notify();
            }
            Err(failure) => {
                // One line for a run of them: without a network, every cover on screen fails.
                if !self.failed.values().any(|(before, _)| *before == failure) {
                    tracing::info!(?failure, "a cover couldn't be loaded");
                }
                let now = cx.background_executor().now();
                self.failed.insert(address, (failure, now));
                if failure == Failure::Unreachable {
                    // Counted from the last of them, so that all are due by then.
                    self.again = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(TRY_AGAIN).await;
                        let _ = this.update(cx, |covers, cx| covers.start(cx));
                    }));
                }
            }
        }
        self.start(cx);
    }

    /// Lets go of the covers seen longest ago, but never of one on screen.
    fn make_room(&mut self, cx: &mut Context<Self>) {
        while self.in_memory > self.most_in_memory {
            let on_screen = |address: &str| {
                let mut wanted = self.wanted.values().flatten();
                wanted.any(|wanted| wanted.address == address)
            };
            let oldest = self
                .ready
                .iter()
                .filter(|(address, _)| !on_screen(address))
                .min_by_key(|(_, cover)| cover.seen)
                .map(|(address, _)| address.clone());
            let Some(cover) = oldest.and_then(|address| self.ready.remove(&address)) else {
                return;
            };
            self.let_go(cover, cx);
        }
    }

    fn let_go(&mut self, cover: Cover, cx: &mut Context<Self>) {
        self.in_memory -= bytes(&cover.image);
        cx.drop_image(cover.image, None);
    }
}

/// A cover, or MyMediaScanner's placeholder while there is none, with its top `corners` rounded.
/// `id` is the picture's.
pub fn picture(
    id: impl Into<ElementId>,
    cover: Option<Arc<RenderImage>>,
    fit: ObjectFit,
    corners: Pixels,
    cx: &App,
) -> Div {
    match cover {
        // GPUI makes an image as tall as its shape asks for at its width, whatever room it has, unless
        // it is placed by its parent's edges.
        Some(cover) => div().relative().child(
            img(cover)
                .object_fit(fit)
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded_t(corners)
                .id(id)
                .test_support(),
        ),
        None => v_flex()
            .items_center()
            .justify_center()
            .rounded_t(corners)
            .bg(cx.theme().muted)
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::ImageOff).size(px(48.))),
    }
}

fn bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

fn steps(height: u32) -> u32 {
    height.max(1).next_multiple_of(STEP)
}

/// From the folder if it is kept there, or else from its service. It blocks.
fn load(
    address: &str,
    height: u32,
    fetch: &Fetch,
    kept: Option<&Kept>,
    stop: &AtomicBool,
) -> Result<RenderImage, Failure> {
    let stopped = || stop.load(Ordering::SeqCst);
    if let Some(cover) = kept
        .and_then(|kept| kept.read(address))
        // A file that was damaged since is fetched again.
        .and_then(|file| decode(&file, height).ok())
    {
        return Ok(cover);
    }
    if stopped() {
        return Err(Failure::Unreachable);
    }
    let file = fetch(address)?;
    let cover = decode(&file, height)?;
    if let Some(kept) = kept.filter(|_| !stopped()) {
        kept.keep(address, &file);
    }
    Ok(cover)
}

/// The address to ask. Plain HTTP becomes HTTPS, because Google Books' covers are stored with plain
/// addresses and are there over HTTPS too. Anything else is `None`, and so is an address that gives a
/// number in place of a name, or that has a port, or a name and password, in it.
fn https(stored: &str) -> Option<String> {
    let mut address = url::Url::parse(stored.trim()).ok()?;
    if address.scheme() == "http" {
        address.set_scheme("https").ok()?;
    }
    let plain = address.username().is_empty() && address.password().is_none();
    let usual = plain && address.port().is_none();
    (address.scheme() == "https" && address.domain().is_some() && usual).then(|| address.into())
}

/// Decodes a cover, made smaller if it is taller than `height`.
fn decode(file: &[u8], height: u32) -> Result<RenderImage, Failure> {
    let picture = || -> image::ImageResult<image::DynamicImage> {
        let mut reader = image::ImageReader::new(Cursor::new(file)).with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(LARGEST_SIDE);
        limits.max_image_height = Some(LARGEST_SIDE);
        limits.max_alloc = Some(MOST_DECODING);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder()?;
        // The decoder keeps to the limit for its own memory, but not for the picture it gives back.
        limits.reserve(decoder.total_bytes())?;
        decoder.set_limits(limits)?;
        let turned = decoder.orientation()?;
        let mut picture = image::DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(turned);
        Ok(picture)
    };
    let mut picture = picture().map_err(|_| Failure::NoCover)?;
    // Open Library answers with one pixel when it has no cover.
    if picture.width() < 8 || picture.height() < 8 {
        return Err(Failure::NoCover);
    }
    if picture.height() > height || picture.width() > 3 * height {
        picture = picture.thumbnail(3 * height, height);
    }
    let mut pixels = picture.into_rgba8();
    // GPUI takes blue first.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(RenderImage::new([image::Frame::new(pixels)]))
}

/// The covers kept in the library's folder, so that each is asked for once. They are named by a hash
/// of the address, so that a list of the files doesn't say what is in the library.
struct Kept {
    folder: PathBuf,
    limit: u64,
    /// How much they take, once it has been added up.
    size: Mutex<Option<u64>>,
}

impl Kept {
    fn new(folder: PathBuf, limit: u64) -> Self {
        Self {
            folder,
            limit,
            size: Mutex::default(),
        }
    }

    fn file(&self, address: &str) -> PathBuf {
        let name = Sha256::digest(address);
        let name: String = name.iter().map(|byte| format!("{byte:02x}")).collect();
        self.folder.join(name)
    }

    fn read(&self, address: &str) -> Option<Vec<u8>> {
        let path = self.file(address);
        let file = fs::read(&path).ok()?;
        // The time says when it was last used, for `make_room`.
        let _ = fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        Some(file)
    }

    /// Without the file, the cover is only asked for again, so a failure is logged and nothing more.
    fn keep(&self, address: &str, file: &[u8]) {
        let mut size = self.size.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = || -> std::io::Result<()> {
            // Not `create_dir_all`: a library that is gone stays gone.
            match fs::create_dir(&self.folder) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            let path = self.file(address);
            let unfinished = path.with_extension("part");
            fs::write(&unfinished, file)?;
            fs::rename(&unfinished, &path)
        };
        if let Err(e) = kept() {
            tracing::warn!(kind = ?e.kind(), "a cover couldn't be kept");
            return;
        }
        let total = match *size {
            Some(size) => size + file.len() as u64,
            None => self.files().iter().map(|file| file.size).sum(),
        };
        *size = Some(if total > self.limit {
            self.make_room()
        } else {
            total
        });
    }

    /// Removes the covers used longest ago until a tenth of the space is free, and says what is left.
    fn make_room(&self) -> u64 {
        let mut files = self.files();
        files.sort_by_key(|file| file.used);
        let mut total: u64 = files.iter().map(|file| file.size).sum();
        for file in files {
            if total <= self.limit / 10 * 9 {
                break;
            }
            if fs::remove_file(&file.path).is_ok() {
                total -= file.size;
            }
        }
        total
    }

    fn files(&self) -> Vec<KeptFile> {
        fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let about = entry.metadata().ok().filter(fs::Metadata::is_file)?;
                Some(KeptFile {
                    path: entry.path(),
                    size: about.len(),
                    used: about.modified().ok()?,
                })
            })
            .collect()
    }
}

/// Keeps these as if they had been fetched. Says how many files there are then.
#[cfg(feature = "measure")]
pub fn keep_all<'a>(folder: PathBuf, covers: impl Iterator<Item = (&'a str, &'a [u8])>) -> usize {
    let kept = Kept::new(folder, ON_DISK);
    for (address, file) in covers {
        kept.keep(&https(address).expect("it can be asked"), file);
    }
    kept.files().len()
}

struct KeptFile {
    path: PathBuf,
    size: u64,
    used: SystemTime,
}

/// Covers over HTTPS. The connection is set up when the first one is asked for.
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests answer for the network themselves")
)]
pub fn from_the_internet() -> Fetch {
    let shared = OnceLock::new();
    Arc::new(move |address| {
        get(
            shared.get_or_init(|| agent(true, Public::default())),
            address,
        )
    })
}

/// Resolves names as `ureq` does, but only to public addresses. An address in an imported file could
/// name a computer on the user's own network, or lead to one, and none of the services is there.
#[derive(Debug, Default)]
struct Public(DefaultResolver);

impl Resolver for Public {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        // The user's own proxy is asked for by name here too, and may well be on their network.
        let proxy = config.proxy().map(|proxy| proxy.uri());
        if proxy.is_some_and(|proxy| proxy.authority() == uri.authority()) {
            return Ok(found);
        }
        let mut public = self.empty();
        for address in found.iter().filter(|address| is_public(address.ip())) {
            public.push(*address);
        }
        if public.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(public)
    }
}

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            !(address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || match address.octets() {
                    // "This network", protocol assignments, multicast and reserved.
                    [0 | 224.., ..] | [192, 0, 0, _] => true,
                    // Shared by a provider's customers, and by private networks such as Tailscale's.
                    [100, second, ..] => second & 0xc0 == 64,
                    _ => false,
                })
        }
        IpAddr::V6(address) => match address.segments() {
            // NAT64: the last part is the IPv4 address it leads to.
            [0x64, 0xff9b, 0, 0, 0, 0, high, low] => is_public(IpAddr::V4(Ipv4Addr::from(
                (u32::from(high) << 16) | u32::from(low),
            ))),
            // Teredo and 6to4 lead to an IPv4 address too, and nobody's cover service uses them.
            [0x2001, 0, ..] | [0x2002, ..] => false,
            [first, ..] => first & 0xe000 == 0x2000,
        },
    }
}

/// Each hop has to be HTTPS too. The request says nothing of the app or of who is asking.
fn agent(https_only: bool, resolver: impl Resolver) -> ureq::Agent {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    let config = ureq::Agent::config_builder()
        .https_only(https_only)
        .tls_config(tls)
        .max_redirects(5)
        .timeout_global(Some(TIMEOUT))
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), resolver)
}

fn get(agent: &ureq::Agent, address: &str) -> Result<Vec<u8>, Failure> {
    let answer = || {
        let mut answer = agent.get(address).call()?;
        answer
            .body_mut()
            .with_config()
            .limit(MOST_BYTES)
            .read_to_vec()
    };
    answer().map_err(|e| match e {
        // Asked too often, or too slow to say what it wanted.
        ureq::Error::StatusCode(408 | 429) => Failure::Unreachable,
        ureq::Error::StatusCode(400..=499)
        | ureq::Error::BodyExceedsLimit(_)
        | ureq::Error::RequireHttpsOnly(_)
        | ureq::Error::TooManyRedirects => Failure::NoCover,
        _ => Failure::Unreachable,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    /// A picture of one colour, as a file.
    pub fn picture(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb(colour))
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        file.into_inner()
    }

    #[test]
    fn only_https_addresses_are_asked_and_plain_http_ones_become_https() {
        for (stored, asked) in [
            (
                "https://image.tmdb.org/t/p/w500/a.jpg",
                Some("https://image.tmdb.org/t/p/w500/a.jpg"),
            ),
            (
                // Google Books gives plain HTTP, and MyMediaScanner stores it as it comes.
                "http://books.google.com/books/content?id=a&img=1",
                Some("https://books.google.com/books/content?id=a&img=1"),
            ),
            (
                " HTTPS://Example.org/a.jpg ",
                Some("https://example.org/a.jpg"),
            ),
            // Every service has a name, and is on the usual port.
            ("https://93.184.216.34/a.jpg", None),
            ("http://[2606:4700::1]/a.jpg", None),
            ("https://example.org:8443/a.jpg", None),
            // HTTPS wouldn't be on the port that plain HTTP is.
            ("http://example.org:8080/a.jpg", None),
            ("https://user:secret@example.org/a.jpg", None),
            ("//images.igdb.com/a.jpg", None),
            ("file:///etc/passwd", None),
            ("data:image/png;base64,AAAA", None),
            ("covers/a.jpg", None),
            ("https://", None),
            ("", None),
        ] {
            assert_eq!(https(stored).as_deref(), asked, "{stored}");
        }
    }

    #[test]
    fn a_cover_is_decoded_no_larger_than_it_is_drawn_and_in_gpuis_pixel_order() {
        let large = decode(&picture(1000, 1500, [250, 100, 20]), 640).unwrap();
        let size = large.size(0);
        assert_eq!((size.width.0, size.height.0), (427, 640));
        assert_eq!(large.as_bytes(0).unwrap()[..4], [20, 100, 250, 255], "BGRA");
        let small = decode(&picture(100, 150, [0, 0, 0]), 640).unwrap().size(0);
        assert_eq!(
            (small.width.0, small.height.0),
            (100, 150),
            "never enlarged"
        );
        let wide = decode(&picture(4000, 100, [0, 0, 0]), 64).unwrap().size(0);
        assert!(wide.width.0 <= 3 * 64, "{wide:?}");
    }

    #[test]
    fn a_small_file_that_decodes_to_a_huge_picture_is_refused() {
        let mut file = Cursor::new(Vec::new());
        // Within the longest side, and 68 MB once decoded.
        image::GrayImage::new(8250, 8250)
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        let file = file.into_inner();
        assert!((file.len() as u64) < MOST_BYTES / 10, "{}", file.len());
        assert_eq!(decode(&file, 640).err(), Some(Failure::NoCover));
    }

    #[test]
    fn only_public_addresses_are_contacted() {
        for (address, public) in [
            ("104.16.61.155", true),
            ("207.241.224.2", true),
            ("127.0.0.1", false),
            ("0.0.0.0", false),
            ("10.0.0.5", false),
            ("172.16.3.4", false),
            ("192.168.1.1", false),
            ("169.254.169.254", false),
            ("100.64.1.1", false),
            ("224.0.0.1", false),
            ("255.255.255.255", false),
            ("2606:4700::6810:3d9b", true),
            ("::1", false),
            ("::", false),
            ("fe80::1", false),
            ("fd00::1", false),
            ("ff02::1", false),
            ("192.0.0.8", false),
            ("240.0.0.1", false),
            // Some VPN tools answer for every name with one of these.
            ("198.18.0.7", true),
            // IPv4 addresses inside others: 6to4 and Teredo.
            ("2002:c0a8:101::1", false),
            ("2001:0:4136:e378::1", false),
            ("2001:4860:4860::8888", true),
            ("::ffff:192.168.1.1", false),
            ("::ffff:104.16.61.155", true),
            // A network that reaches IPv4 through IPv6 (NAT64).
            ("64:ff9b::6810:3d9b", true),
            ("64:ff9b::c0a8:101", false),
        ] {
            assert_eq!(is_public(address.parse().unwrap()), public, "{address}");
        }
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost"] {
            let got = get(
                &agent(false, Public::default()),
                &format!("http://{host}:{port}/a.jpg"),
            );
            assert_eq!(got, Err(Failure::Unreachable), "{host}");
        }
        assert!(listener.accept().is_err(), "nothing connected");
    }

    #[test]
    fn the_users_own_proxy_may_be_on_their_network() {
        // It refuses, which is enough to see that it was asked.
        let (port, serving) = server(vec![answer("403 Forbidden", "", b"")]);
        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).unwrap();
        let config = ureq::Agent::config_builder().proxy(Some(proxy)).build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Public::default());
        assert!(get(&agent, "https://covers.example/a.jpg").is_err());
        let asked = serving.join().unwrap().remove(0);
        assert!(asked.starts_with("CONNECT covers.example"), "{asked}");
    }

    #[test]
    fn what_is_not_a_cover_is_refused() {
        for (what, bytes) in [
            ("nothing", Vec::new()),
            (
                "a web page",
                b"<html><body>Not found</body></html>".to_vec(),
            ),
            (
                "an SVG",
                b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
            ),
            // Open Library answers with one pixel when it has no cover.
            ("one pixel", picture(1, 1, [255, 255, 255])),
            ("half a file", picture(300, 300, [1, 2, 3])[..60].to_vec()),
            ("a huge picture", picture(20_000, 10, [1, 2, 3])),
        ] {
            assert_eq!(decode(&bytes, 640).err(), Some(Failure::NoCover), "{what}");
        }
    }

    #[test]
    fn covers_are_kept_under_a_name_that_does_not_give_the_address_away() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("covers");
        let kept = Kept::new(folder.clone(), 1000);
        assert_eq!(kept.read("https://a.example/1.jpg"), None);
        assert!(!folder.exists(), "looking creates nothing");
        kept.keep("https://a.example/1.jpg", b"one");
        assert_eq!(
            kept.read("https://a.example/1.jpg").as_deref(),
            Some(&b"one"[..])
        );
        assert_eq!(kept.read("https://a.example/2.jpg"), None);
        let names = names(&folder);
        assert_eq!(names.len(), 1, "no unfinished file: {names:?}");
        assert!(names[0].len() == 64 && names[0].bytes().all(|b| b.is_ascii_hexdigit()));
    }

    fn names(folder: &Path) -> Vec<String> {
        std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn the_covers_kept_stay_within_their_limit_and_the_least_used_go_first() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("covers");
        let address = |n: usize| format!("https://a.example/{n}.jpg");
        // Kept by an earlier launch, an hour apart.
        let before = Kept::new(folder.clone(), 1000);
        for n in 0..9 {
            before.keep(&address(n), &[0; 100]);
            let at = SystemTime::now() - Duration::from_secs(3600 * (10 - n as u64));
            let file = std::fs::File::options()
                .write(true)
                .open(before.file(&address(n)))
                .unwrap();
            file.set_modified(at).unwrap();
        }
        let kept = Kept::new(folder.clone(), 1000);
        assert!(kept.read(&address(0)).is_some(), "the oldest is used again");
        kept.keep(&address(9), &[0; 100]);
        assert_eq!(names(&folder).len(), 10, "exactly the limit fits");
        kept.keep(&address(10), &[0; 100]);
        let left: Vec<usize> = (0..11)
            .filter(|&n| kept.read(&address(n)).is_some())
            .collect();
        assert!(left.len() < 11 && left.len() >= 8, "{left:?}");
        assert!(left.contains(&0), "used since: {left:?}");
        assert!(left.contains(&10), "the new one: {left:?}");
        assert!(!left.contains(&1), "the least used: {left:?}");
    }

    #[test]
    fn a_cover_that_comes_after_covers_are_turned_off_is_not_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("covers");
        let kept = Kept::new(folder.clone(), ON_DISK);
        let stop = Arc::new(AtomicBool::new(false));
        let off = stop.clone();
        let fetch: Fetch = Arc::new(move |_| {
            off.store(true, Ordering::SeqCst);
            Ok(picture(300, 450, [1, 2, 3]))
        });
        let _ = load("https://a.example/1.png", 128, &fetch, Some(&kept), &stop);
        assert!(!folder.exists());
        stop.store(false, Ordering::SeqCst);
        let fetch: Fetch = Arc::new(|_| Ok(picture(300, 450, [1, 2, 3])));
        load("https://a.example/1.png", 128, &fetch, Some(&kept), &stop).unwrap();
        assert_eq!(names(&folder).len(), 1);
    }

    #[test]
    fn a_library_folder_that_is_gone_is_not_made_again() {
        let tmp = tempfile::tempdir().unwrap();
        let library = tmp.path().join("gone");
        Kept::new(library.join("covers"), 1000).keep("https://a.example/1.jpg", b"one");
        assert!(!library.exists());
    }

    /// Answers each connection with the next of `answers`, and says how many it had.
    fn server(answers: Vec<Vec<u8>>) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut stream, _) = listener.accept().unwrap();
                    let mut request = Vec::new();
                    // It can come in pieces; an empty line ends it.
                    while !request.ends_with(b"\r\n\r\n") {
                        let mut piece = [0; 4096];
                        let read = stream.read(&mut piece).unwrap();
                        assert_ne!(read, 0, "the request was cut short");
                        request.extend(&piece[..read]);
                    }
                    let _ = stream.write_all(&answer);
                    String::from_utf8_lossy(&request).into_owned()
                })
                .collect()
        });
        (port, serving)
    }

    fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut answer = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        answer.extend(body);
        answer
    }

    #[test]
    fn answers_are_covers_or_say_whether_to_try_again() {
        let too_large = vec![0; MOST_BYTES as usize + 1];
        for (what, reply, expected) in [
            (
                "a cover",
                answer("200 OK", "", b"a cover"),
                Ok(b"a cover".to_vec()),
            ),
            (
                "not found",
                answer("404 Not Found", "", b""),
                Err(Failure::NoCover),
            ),
            (
                "not allowed",
                answer("403 Forbidden", "", b""),
                Err(Failure::NoCover),
            ),
            (
                "too many requests",
                answer("429 Too Many Requests", "", b""),
                Err(Failure::Unreachable),
            ),
            (
                "a server in trouble",
                answer("503 Service Unavailable", "", b""),
                Err(Failure::Unreachable),
            ),
            (
                "too large",
                answer("200 OK", "", &too_large),
                Err(Failure::NoCover),
            ),
        ] {
            let (port, serving) = server(vec![reply]);
            let got = get(
                &agent(false, DefaultResolver::default()),
                &format!("http://127.0.0.1:{port}/a.jpg"),
            );
            assert_eq!(got, expected, "{what}");
            let request = serving.join().unwrap().remove(0).to_lowercase();
            assert!(
                !request.contains("referer") && !request.contains("rusty"),
                "{request}"
            );
        }
    }

    #[test]
    fn a_cover_that_moves_to_plain_http_is_not_followed() {
        let (port, serving) = server(vec![answer("200 OK", "", b"a cover")]);
        let address = format!("http://127.0.0.1:{port}/a.jpg");
        // The first hop is refused as a later one is: `ureq` checks each before it connects.
        assert_eq!(
            get(&agent(true, DefaultResolver::default()), &address),
            Err(Failure::NoCover)
        );
        assert_eq!(
            get(&agent(false, DefaultResolver::default()), &address),
            Ok(b"a cover".to_vec())
        );
        assert_eq!(serving.join().unwrap().len(), 1);
        let hop = |to: &str| {
            answer(
                "307 Temporary Redirect",
                &format!("Location: {to}\r\n"),
                b"",
            )
        };
        let (port, serving) = server(vec![
            hop("/b.jpg"),
            hop("/c.jpg"),
            answer("200 OK", "", b"c"),
        ]);
        // Cover Art Archive takes two.
        let got = get(
            &agent(false, DefaultResolver::default()),
            &format!("http://127.0.0.1:{port}/a.jpg"),
        );
        assert_eq!(got, Ok(b"c".to_vec()));
        serving.join().unwrap();
    }

    /// Asks a real service for a well-known cover: `cargo test … -- --ignored a_real_cover`.
    #[test]
    #[ignore = "asks coverartarchive.org"]
    fn a_real_cover_arrives_over_https() {
        let fetch = from_the_internet();
        let address =
            "https://coverartarchive.org/release/76df3287-6cda-33eb-8e9a-044b5e15ffdd/front-250";
        let cover = decode(&fetch(address).unwrap(), 640).unwrap().size(0);
        assert!(cover.width.0 > 100, "{cover:?}");
    }
    #[cfg(feature = "ui-tests")]
    mod loading {
        use super::*;
        use gpui_kit::{AppContext as _, Entity, TestAppContext};
        use std::sync::atomic::AtomicUsize;

        fn covers(
            cx: &mut TestAppContext,
            folder: Option<PathBuf>,
        ) -> (Entity<Covers>, Arc<AtomicUsize>) {
            let asked = Arc::new(AtomicUsize::new(0));
            let count = asked.clone();
            let fetch: Fetch = Arc::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(picture(400, 600, [9, 9, 9]))
            });
            (cx.new(|_| Covers::new(folder, true, fetch)), asked)
        }

        fn show(cx: &mut TestAppContext, covers: &Entity<Covers>, which: &[usize], height: u32) {
            let wanted = which
                .iter()
                .map(|&n| Wanted {
                    address: address(n),
                    height,
                })
                .collect();
            covers.update(cx, |covers, cx| covers.want(Viewer::Grid, wanted, cx));
            cx.run_until_parked();
        }

        fn address(n: usize) -> String {
            format!("https://a.example/{n}.png")
        }

        fn ready(cx: &mut TestAppContext, covers: &Entity<Covers>) -> Vec<usize> {
            covers.read_with(cx, |covers, _| {
                (0..20)
                    .filter(|&n| covers.get(&address(n)).is_some())
                    .collect()
            })
        }

        #[gpui_kit::test]
        fn the_covers_in_memory_stay_within_their_limit_but_never_lose_one_on_screen(
            cx: &mut TestAppContext,
        ) {
            let (covers, _) = covers(cx, None);
            // 128 pixels high: 85 wide, 4 bytes each.
            let one = 85 * 128 * 4;
            covers.update(cx, |covers, _| covers.most_in_memory = 3 * one);
            show(cx, &covers, &[0, 1, 2, 3, 4], 128);
            assert_eq!(ready(cx, &covers), [0, 1, 2, 3, 4], "all on screen");
            show(cx, &covers, &[0, 5], 128);
            assert_eq!(ready(cx, &covers).len(), 3);
            assert!(ready(cx, &covers).contains(&0) && ready(cx, &covers).contains(&5));
            show(cx, &covers, &[6], 128);
            assert_eq!(
                ready(cx, &covers),
                [0, 5, 6],
                "those seen longest ago go first"
            );
            covers.read_with(cx, |covers, _| {
                let held: usize = covers.ready.values().map(|cover| bytes(&cover.image)).sum();
                assert_eq!((covers.in_memory, held), (3 * one, 3 * one));
            });
            covers.update(cx, |covers, cx| covers.turn(false, cx));
            assert_eq!(ready(cx, &covers), [0; 0]);
            assert_eq!(covers.read_with(cx, |covers, _| covers.in_memory), 0);
        }

        #[gpui_kit::test]
        fn a_cover_drawn_larger_is_decoded_again_without_being_asked_for_again(
            cx: &mut TestAppContext,
        ) {
            let tmp = tempfile::tempdir().unwrap();
            let (covers, asked) = covers(cx, Some(tmp.path().join("covers")));
            let height = |cx: &mut TestAppContext| {
                let cover = covers.read_with(cx, |covers, _| covers.get(&address(0)));
                cover.unwrap().size(0).height.0
            };
            show(cx, &covers, &[0], 100);
            assert_eq!(height(cx), 128, "in steps");
            show(cx, &covers, &[0], 120);
            assert_eq!(height(cx), 128);
            // The smaller one is shown until then.
            let wanted = vec![Wanted {
                address: address(0),
                height: 1000,
            }];
            covers.update(cx, |covers, cx| covers.want(Viewer::Grid, wanted, cx));
            assert_eq!(height(cx), 128);
            cx.run_until_parked();
            assert_eq!(height(cx), 600, "the whole picture, and no more");
            show(cx, &covers, &[0], 1010);
            show(cx, &covers, &[0], 90);
            assert_eq!(height(cx), 600);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
            // One image is in memory, not two.
            assert_eq!(
                covers.read_with(cx, |covers, _| covers.in_memory),
                400 * 600 * 4
            );
        }

        #[gpui_kit::test]
        fn covers_that_are_off_are_wanted_by_nobody_and_come_back_at_once_when_on(
            cx: &mut TestAppContext,
        ) {
            let (covers, asked) = covers(cx, None);
            let changes = Arc::new(AtomicUsize::new(0));
            let count = changes.clone();
            let _seen = cx.update(|cx| {
                cx.observe(&covers, move |_, _| {
                    count.fetch_add(1, Ordering::SeqCst);
                })
            });
            covers.update(cx, |covers, cx| covers.turn(false, cx));
            show(cx, &covers, &[0, 1], 128);
            assert_eq!(asked.load(Ordering::SeqCst), 0);
            covers.update(cx, |covers, cx| covers.turn(true, cx));
            // Off and on again while the first is still loading.
            let first = vec![Wanted {
                address: address(0),
                height: 128,
            }];
            covers.update(cx, |covers, cx| covers.want(Viewer::Grid, first, cx));
            covers.update(cx, |covers, cx| {
                assert_eq!(covers.under_way(), 1);
                covers.turn(false, cx);
                covers.turn(true, cx);
            });
            changes.store(0, Ordering::SeqCst);
            show(cx, &covers, &[0], 128);
            assert_eq!(ready(cx, &covers), [0], "not left as one that failed");
            assert_eq!(
                changes.load(Ordering::SeqCst),
                1,
                "whoever shows it is told"
            );
        }

        #[gpui_kit::test]
        fn a_kept_cover_that_was_damaged_is_asked_for_again(cx: &mut TestAppContext) {
            let tmp = tempfile::tempdir().unwrap();
            let folder = tmp.path().join("covers");
            let kept = Kept::new(folder.clone(), ON_DISK);
            kept.keep(&address(0), b"not a picture");
            let (covers, asked) = covers(cx, Some(folder));
            show(cx, &covers, &[0], 128);
            assert_eq!(ready(cx, &covers), [0]);
            assert_eq!(asked.load(Ordering::SeqCst), 1);
            assert!(
                kept.read(&address(0)).unwrap().len() > 100,
                "and kept again"
            );
        }
    }
}
