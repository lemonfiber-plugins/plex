//! A library for each media type the stack files that Plex takes, added where its folder
//! exists and no library reads it, and none Plex already holds renamed, re-pointed or
//! removed. Plex watches its folders for changes, and looks over them on a schedule, for
//! every library or for none, so a Plex holding no library yet is set to do both and one
//! holding any is left as it is.
//!
//! A Plex still starting answers its health check, and refuses every library with the same
//! status as a folder it does not take. It names what it is starting at `/identity` until it
//! is done, so it is asked there first, and one still starting counts as not answering yet.
//!
//! Plex makes a library of a folder it does not see as readily as of one it does, so it is
//! asked first which folders it sees beside it.

use std::time::Duration;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use lemonfiber_adapter_kit::endpoint::form_encoded;
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, FiledAt, Furnished, Furnishing};
use serde::Deserialize;

use super::{Plex, Wrapped, IDENTITY, PREFS, SERVICE};

/// Where Plex answers what it sees in a folder, named by its path in base64.
const BROWSE: &str = "/services/browse/";

const SECTIONS: &str = "/library/sections";

const LANGUAGE: &str = "en-US";

/// How long passes between two questions whether Plex has started.
const BETWEEN: Duration = Duration::from_secs(1);

/// How often that is asked before Plex counts as not answering yet: well within the half
/// minute the core waits for an answer.
const ASKS: usize = 20;

const REFUSED_THE_FOLDER: std::ops::Range<u16> = 400..500;

/// The settings a Plex holding no library yet is given: every folder watched, music among
/// them, only the one that changed read, and all of them read every twelve hours.
const LOOKING: [(&str, &str); 5] = [
    ("FSEventLibraryUpdatesEnabled", "1"),
    ("FSEventLibraryPartialScanEnabled", "1"),
    ("watchMusicSections", "1"),
    ("ScheduledLibraryUpdatesEnabled", "1"),
    ("ScheduledLibraryUpdateInterval", "43200"),
];

/// How Plex makes a library of one media type: its title, section type, agent and scanner.
struct Kind {
    media_type: &'static str,
    title: &'static str,
    section: &'static str,
    agent: &'static str,
    scanner: &'static str,
}

const TAKEN: [Kind; 3] = [
    Kind {
        media_type: "movies",
        title: "Movies",
        section: "movie",
        agent: "tv.plex.agents.movie",
        scanner: "Plex Movie",
    },
    Kind {
        media_type: "tv",
        title: "TV",
        section: "show",
        agent: "tv.plex.agents.series",
        scanner: "Plex TV Series",
    },
    Kind {
        media_type: "music",
        title: "Music",
        section: "artist",
        agent: "tv.plex.agents.music",
        scanner: "Plex Music",
    },
];

/// What Plex says it is still starting, absent once it has started.
#[derive(Deserialize)]
struct Starting {
    #[serde(rename = "startState")]
    state: Option<String>,
}

/// The folders Plex sees in one it was asked about.
#[derive(Deserialize, Default)]
struct Seen {
    #[serde(rename = "Path", default)]
    folders: Vec<Location>,
}

#[derive(Deserialize, Default)]
struct Sections {
    #[serde(rename = "Directory", default)]
    directories: Vec<Directory>,
}

#[derive(Deserialize)]
struct Directory {
    #[serde(rename = "Location", default)]
    locations: Vec<Location>,
}

#[derive(Deserialize)]
struct Location {
    path: String,
}

impl Sections {
    fn reads(&self, folder: &str) -> bool {
        self.directories
            .iter()
            .flat_map(|directory| &directory.locations)
            .any(|location| location.path.trim_end_matches('/') == folder.trim_end_matches('/'))
    }
}

impl Plex {
    /// That Plex has started, once it says so, or that it is not answering yet.
    async fn started(&self) -> Result<(), Failure> {
        for _ in 0..ASKS {
            if self.has_started().await? {
                return Ok(());
            }
            tokio::time::sleep(BETWEEN).await;
        }
        Err(Failure::Unavailable {
            service: SERVICE.to_owned(),
        })
    }

    async fn has_started(&self) -> Result<bool, Failure> {
        let response = self
            .endpoint
            .send(&self.request(Method::Get, IDENTITY, None))
            .await?;
        let identity: Wrapped<Starting> = self
            .endpoint
            .decode(&response, "whether Plex has started could not be read")?;
        Ok(identity.container.state.is_none())
    }

    /// Whether Plex, once it has started, sees `folder`: by what it sees in the one above it.
    async fn sees(&self, folder: &str) -> Result<bool, Failure> {
        self.started().await?;
        let folder = folder.trim_end_matches('/');
        let above = folder.rsplit_once('/').map_or("/", |(above, _)| above);
        let named = STANDARD
            .encode(above)
            .replace('+', "%2B")
            .replace('/', "%2F");
        let seen: Seen = self
            .read(
                &format!("{BROWSE}{named}?includeFiles=0"),
                "which folders Plex sees could not be read",
            )
            .await?;
        Ok(seen.folders.iter().any(|one| one.path == folder))
    }

    /// Set Plex to find by itself what lands in its libraries.
    async fn looking(&self) -> Result<(), Failure> {
        self.done(Method::Put, &format!("{PREFS}?{}", form_encoded(&LOOKING)))
            .await
    }

    /// Add a library of `kind` reading `folder`: whether Plex now reads it, Plex refusing
    /// a folder it cannot read answered as not.
    async fn added(&self, kind: &Kind, folder: &str) -> Result<bool, Failure> {
        let asked = form_encoded(&[
            ("name", kind.title),
            ("type", kind.section),
            ("agent", kind.agent),
            ("scanner", kind.scanner),
            ("language", LANGUAGE),
            ("location", folder),
        ]);
        let response = self
            .as_admin(Method::Post, &format!("{SECTIONS}?{asked}"))
            .await?;
        if REFUSED_THE_FOLDER.contains(&response.status) {
            return Ok(false);
        }
        self.endpoint.expect_success(&response).map(|()| true)
    }
}

#[async_trait]
impl Furnishing for Plex {
    async fn furnish(&self, filed: &[FiledAt]) -> Result<Vec<Furnished>, Failure> {
        let mut sections: Sections = self
            .read(SECTIONS, "the libraries Plex holds could not be read")
            .await?;
        let mut furnished = Vec::with_capacity(filed.len());
        for one in filed {
            let held = match TAKEN.iter().find(|kind| kind.media_type == one.media_type) {
                None => false,
                Some(_) if sections.reads(&one.folder) => true,
                Some(_) if !self.sees(&one.folder).await? => false,
                Some(kind) => {
                    if sections.directories.is_empty() {
                        self.looking().await?;
                    }
                    let added = self.added(kind, &one.folder).await?;
                    if added {
                        sections.directories.push(Directory {
                            locations: vec![Location {
                                path: one.folder.clone(),
                            }],
                        });
                    }
                    added
                }
            };
            furnished.push(Furnished {
                media_type: one.media_type.clone(),
                held,
            });
        }
        Ok(furnished)
    }
}
