use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, FiledAt, Furnished, Furnishing as _};

use super::{asked, plex, Shared, TOKEN};

const NONE_HELD: &str = r#"{"MediaContainer":{"size":0}}"#;

const STARTED: &str = r#"{"MediaContainer":{"size":0,"claimed":true}}"#;

const STARTING: &str =
    r#"{"MediaContainer":{"size":0,"claimed":true,"startState":"startingPlugins"}}"#;

/// What Plex answers of the folder above the media folders, asked for in base64.
const BROWSED: &str = "/services/browse/L2RhdGEvbWVkaWE=?includeFiles=0";

const SEEN: &str = r#"{"MediaContainer":{"size":4,"Path":[{"path":"/data/media/movies"},{"path":"/data/media/tv"},{"path":"/data/media/music"},{"path":"/data/media/comics"}]}}"#;

const FILMS_HELD: &str = r#"{"MediaContainer":{"size":1,"Directory":[{"key":"1","type":"movie","title":"Films","Location":[{"id":1,"path":"/data/media/movies/"}]}]}}"#;

fn filed(media_type: &str) -> FiledAt {
    FiledAt {
        media_type: media_type.to_owned(),
        folder: format!("/data/media/{media_type}"),
    }
}

fn held(media_type: &str, held: bool) -> Furnished {
    Furnished {
        media_type: media_type.to_owned(),
        held,
    }
}

/// Each change of its settings Plex was asked for, by the query it was asked with.
fn set(fake: &Fake) -> Vec<String> {
    asked(fake)
        .into_iter()
        .filter(|(method, _, _)| *method == Method::Put)
        .map(|(_, path, token)| {
            assert_eq!(token.as_deref(), Some(TOKEN));
            path
        })
        .collect()
}

/// Each library Plex was asked to add, by the query it was asked with.
fn added(fake: &Fake) -> Vec<String> {
    asked(fake)
        .into_iter()
        .filter(|(method, _, _)| *method == Method::Post)
        .map(|(_, path, token)| {
            assert_eq!(token.as_deref(), Some(TOKEN));
            path
        })
        .collect()
}

#[tokio::test]
async fn a_library_is_added_for_each_media_type_plex_takes_and_none_for_another() {
    let shared = Shared::claimed("furnish-added");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(201, "")),
    ]);
    let plex = plex(&fake, &shared);

    let answer = plex
        .furnish(&[
            filed("movies"),
            filed("tv"),
            filed("music"),
            filed("comics"),
        ])
        .await;

    assert_eq!(
        answer.ok(),
        Some(vec![
            held("movies", true),
            held("tv", true),
            held("music", true),
            held("comics", false),
        ])
    );
    assert_eq!(
        added(&fake),
        [
            "/library/sections?name=Movies&type=movie&agent=tv.plex.agents.movie&scanner=Plex+Movie&language=en-US&location=%2Fdata%2Fmedia%2Fmovies",
            "/library/sections?name=TV&type=show&agent=tv.plex.agents.series&scanner=Plex+TV+Series&language=en-US&location=%2Fdata%2Fmedia%2Ftv",
            "/library/sections?name=Music&type=artist&agent=tv.plex.agents.music&scanner=Plex+Music&language=en-US&location=%2Fdata%2Fmedia%2Fmusic",
        ]
    );
}

#[tokio::test]
async fn a_folder_a_library_already_reads_is_held_and_nothing_is_added_or_changed() {
    let shared = Shared::claimed("furnish-held");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, FILMS_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(201, "")),
    ]);
    let plex = plex(&fake, &shared);

    let answer = plex.furnish(&[filed("movies")]).await;

    assert_eq!(answer.ok(), Some(vec![held("movies", true)]));
    assert!(added(&fake).is_empty());
    assert!(asked(&fake)
        .iter()
        .all(|(method, _, _)| *method == Method::Get));
}

#[tokio::test]
async fn a_folder_plex_refuses_is_answered_not_held() {
    let shared = Shared::claimed("furnish-refused");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(400, "")),
    ]);
    let plex = plex(&fake, &shared);

    let answer = plex.furnish(&[filed("tv")]).await;

    assert_eq!(answer.ok(), Some(vec![held("tv", false)]));
}

#[tokio::test]
async fn a_plex_failing_to_add_a_library_is_a_failure_not_an_answer() {
    let shared = Shared::claimed("furnish-failed");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(500, "")),
    ]);
    let plex = plex(&fake, &shared);

    assert!(plex.furnish(&[filed("tv")]).await.is_err());
}

#[tokio::test]
async fn a_plex_nobody_has_claimed_is_given_nothing() {
    let shared = Shared::holding("furnish-unclaimed", None);
    let fake = Fake::always(Answer::reply(200, NONE_HELD));
    let plex = plex(&fake, &shared);

    assert!(matches!(
        plex.furnish(&[filed("tv")]).await,
        Err(Failure::Unauthorised { .. })
    ));
    assert!(fake.requests().is_empty());
}

#[tokio::test]
async fn a_plex_holding_no_library_is_set_to_look_by_itself_once_before_its_first() {
    let shared = Shared::claimed("furnish-looking");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(201, "")),
    ]);
    let plex = plex(&fake, &shared);

    assert!(plex
        .furnish(&[filed("movies"), filed("music")])
        .await
        .is_ok());

    assert_eq!(
        set(&fake),
        ["/:/prefs?FSEventLibraryUpdatesEnabled=1&FSEventLibraryPartialScanEnabled=1&watchMusicSections=1&ScheduledLibraryUpdatesEnabled=1&ScheduledLibraryUpdateInterval=43200"]
    );
    let methods: Vec<Method> = asked(&fake)
        .into_iter()
        .map(|(method, _, _)| method)
        .collect();
    assert_eq!(
        methods,
        [
            Method::Get,
            Method::Get,
            Method::Get,
            Method::Put,
            Method::Post,
            Method::Get,
            Method::Get,
            Method::Post
        ]
    );
}

#[tokio::test]
async fn a_plex_holding_a_library_is_given_another_and_its_settings_are_left_alone() {
    let shared = Shared::claimed("furnish-left-alone");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, FILMS_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(200, "")),
        (Method::Post, "/library/sections?", Answer::reply(201, "")),
    ]);
    let plex = plex(&fake, &shared);

    let answer = plex.furnish(&[filed("tv")]).await;

    assert_eq!(answer.ok(), Some(vec![held("tv", true)]));
    assert_eq!(added(&fake).len(), 1);
    assert!(set(&fake).is_empty());
}

#[tokio::test]
async fn a_plex_refusing_to_look_by_itself_is_given_no_library() {
    let shared = Shared::claimed("furnish-not-looking");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(200, SEEN)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
        (Method::Put, "/:/prefs?", Answer::reply(500, "")),
        (Method::Post, "/library/sections?", Answer::reply(201, "")),
    ]);
    let plex = plex(&fake, &shared);

    assert!(plex.furnish(&[filed("tv")]).await.is_err());
    assert!(added(&fake).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_plex_still_starting_is_not_answering_yet_and_is_given_nothing() {
    let shared = Shared::claimed("furnish-starting");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTING)),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
    ]);
    let plex = plex(&fake, &shared);

    assert!(matches!(
        plex.furnish(&[filed("tv")]).await,
        Err(Failure::Unavailable { .. })
    ));
    assert!(set(&fake).is_empty());
    assert!(added(&fake).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_plex_that_finishes_starting_meanwhile_is_given_its_library() {
    let shared = Shared::claimed("furnish-started");
    let fake = Fake::by_route_in_turn(vec![
        (
            Method::Get,
            "/identity",
            vec![
                Answer::reply(200, STARTING),
                Answer::reply(200, STARTING),
                Answer::reply(200, STARTED),
            ],
        ),
        (Method::Get, BROWSED, vec![Answer::reply(200, SEEN)]),
        (
            Method::Get,
            "/library/sections",
            vec![Answer::reply(200, NONE_HELD)],
        ),
        (Method::Put, "/:/prefs?", vec![Answer::reply(200, "")]),
        (
            Method::Post,
            "/library/sections?",
            vec![Answer::reply(201, "")],
        ),
    ]);
    let plex = plex(&fake, &shared);

    let answer = plex.furnish(&[filed("tv")]).await;

    assert_eq!(answer.ok(), Some(vec![held("tv", true)]));
    assert_eq!(added(&fake).len(), 1);
}

#[tokio::test]
async fn a_plex_that_does_not_say_whether_it_has_started_is_given_nothing() {
    let shared = Shared::claimed("furnish-unsaid");
    for identity in [
        Answer::reply(503, "{}"),
        Answer::reply(200, "not json"),
        Answer::Silent,
    ] {
        let fake = Fake::by_route(vec![
            (Method::Get, "/identity", identity),
            (
                Method::Get,
                "/library/sections",
                Answer::reply(200, NONE_HELD),
            ),
        ]);
        let plex = plex(&fake, &shared);

        assert!(plex.furnish(&[filed("tv")]).await.is_err());
        assert!(added(&fake).is_empty());
    }
}

#[tokio::test]
async fn a_folder_plex_does_not_see_is_answered_not_held_and_given_no_library() {
    let shared = Shared::claimed("furnish-unseen");
    let others = r#"{"MediaContainer":{"size":2,"Path":[{"path":"/data/media/tv-old"},{"path":"/data/media/movies"}]}}"#;
    let nothing = r#"{"MediaContainer":{"size":0}}"#;
    for seen in [others, nothing] {
        let fake = Fake::by_route(vec![
            (Method::Get, "/identity", Answer::reply(200, STARTED)),
            (Method::Get, BROWSED, Answer::reply(200, seen)),
            (
                Method::Get,
                "/library/sections",
                Answer::reply(200, NONE_HELD),
            ),
        ]);
        let plex = plex(&fake, &shared);

        let answer = plex.furnish(&[filed("tv")]).await;

        assert_eq!(answer.ok(), Some(vec![held("tv", false)]));
        assert!(added(&fake).is_empty());
        assert!(set(&fake).is_empty());
    }
}

#[tokio::test]
async fn a_plex_that_does_not_say_what_it_sees_is_given_no_library() {
    let shared = Shared::claimed("furnish-unsaid-seen");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (Method::Get, BROWSED, Answer::reply(500, "")),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
    ]);
    let plex = plex(&fake, &shared);

    assert!(plex.furnish(&[filed("tv")]).await.is_err());
    assert!(added(&fake).is_empty());
}

#[tokio::test]
async fn a_folder_whose_name_does_not_fit_an_address_in_base64_is_asked_about_all_the_same() {
    let shared = Shared::claimed("furnish-odd");
    let fake = Fake::by_route(vec![
        (Method::Get, "/identity", Answer::reply(200, STARTED)),
        (
            Method::Get,
            "/services/browse/L2RhPz8%2BPz8%2F?",
            Answer::reply(200, NONE_HELD),
        ),
        (
            Method::Get,
            "/library/sections",
            Answer::reply(200, NONE_HELD),
        ),
    ]);
    let plex = plex(&fake, &shared);
    let odd = FiledAt {
        media_type: "tv".to_owned(),
        folder: "/da??>???/tv/".to_owned(),
    };

    assert_eq!(
        plex.furnish(&[odd]).await.ok(),
        Some(vec![held("tv", false)])
    );
}
