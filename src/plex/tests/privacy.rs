use std::sync::{Arc, Mutex};

use lemonfiber_fixtures::http::Fake;
use lemonfiber_ports::http::{Method, Request, Response, Unreachable};
use lemonfiber_ports::service::{Claim, Ownership as _, Unheld};

use super::{
    exchange_answer, fresh, identity, plex, preferences_of, presenting, Shared, BASE, CODE, TOKEN,
};

const PRIVACY: &str = "https://plex.tv/api/v2/user/privacy";

const FORM: &str = "application/x-www-form-urlencoded";

const NOT_ASKED: &str = "Plex is not claimed by the account whose token it keeps";

const UNREADABLE: &str = "plex.tv answered the account's privacy unreadably";

/// The media type plex.tv answered the account's privacy in, to a request accepting anything.
const XML: &str = "application/xml; charset=utf-8";

/// What plex.tv does with a request to the privacy of the account `TOKEN` signs in.
#[derive(Clone, Copy)]
enum Keeping {
    /// It takes what the account is told and reads back what it holds.
    Kept,
    /// It refuses being told anything with this status, and reads back what it holds.
    Refusing(u16),
    /// It takes what the account is told and reads it back as this body.
    ReadingAs(&'static str),
    /// It takes what the account is told and reads it back as this body, of this media type.
    Typed(&'static str, &'static str),
    /// It takes what the account is told and reads back what it holds in XML, as plex.tv
    /// answered the account's privacy to a request accepting anything.
    KeptInXml,
    /// It answers nothing at all.
    Silent,
}

/// What the account is told to opt out of both with.
const TOLD: &str = "optOutPlayback=1&optOutLibraryStats=1";

/// plex.tv's privacy of one account, as it keeps it: both opt-outs held only once a `PUT`
/// carries the account's token and both form fields, read back by a `GET`, which answers
/// a request without the token as plex.tv does, with neither held.
struct Account {
    keeping: Keeping,
    held: Mutex<bool>,
}

impl Account {
    fn answer(&self, request: &Request) -> Response {
        let signed_in = request
            .headers
            .contains(&("X-Plex-Token".to_owned(), TOKEN.to_owned()));
        let form = request
            .headers
            .contains(&("Content-Type".to_owned(), FORM.to_owned()));
        let told = request.body.as_deref() == Some(TOLD);
        match (request.method, self.keeping) {
            (Method::Put, Keeping::Refusing(status)) => reply(status, "Please sign in."),
            (Method::Put, _) => {
                let taken = signed_in && form && told;
                *self
                    .held
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = taken;
                reply(if taken { 204 } else { 400 }, "")
            }
            (Method::Get, Keeping::ReadingAs(body)) => reply(200, body),
            (Method::Get, Keeping::Typed(form, body)) => typed(form, body),
            (Method::Get, Keeping::KeptInXml) => {
                let held = u8::from(signed_in && held(self));
                typed(
                    XML,
                    &format!(
                        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<privacy optOutPlayback=\"{held}\" optOutLibraryStats=\"{held}\" domain=\"analytics.plex.tv\" baseUrl=\"https://analytics.plex.tv\">\n  <metrics>\n    <metric event=\"client:start\" status=\"identifiable\"/>\n  </metrics>\n</privacy>\n"
                    ),
                )
            }
            _ => {
                let held = signed_in && held(self);
                reply(
                    200,
                    &format!(
                        r#"{{"optOutPlayback":{held},"optOutLibraryStats":{held},"domain":"analytics.plex.tv","baseUrl":"https://analytics.plex.tv","metrics":[]}}"#
                    ),
                )
            }
        }
    }
}

fn reply(status: u16, body: &str) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body: body.to_owned(),
    }
}

/// A `200` answer of `body`, of the media type `form`.
fn typed(form: &str, body: &str) -> Response {
    Response {
        headers: vec![("Content-Type".to_owned(), form.to_owned())],
        ..reply(200, body)
    }
}

/// A claimed Plex, and plex.tv keeping the claiming account's privacy as `keeping` says.
fn claimed_and(keeping: Keeping) -> (Arc<Fake>, Arc<Account>) {
    let account = Arc::new(Account {
        keeping,
        held: Mutex::new(false),
    });
    let kept = Arc::clone(&account);
    let fake = Fake::handing(move |request| {
        let answered = if request.url == PRIVACY && !matches!(kept.keeping, Keeping::Silent) {
            Ok(kept.answer(&request))
        } else if request.url == format!("{BASE}/identity") {
            Ok(reply(
                200,
                r#"{"MediaContainer":{"size":0,"claimed":true,"machineIdentifier":"m"}}"#,
            ))
        } else if request.url == format!("{BASE}/:/prefs") {
            Ok(reply(200, r#"{"MediaContainer":{}}"#))
        } else {
            Err(Unreachable::once(&request.url, "nothing answers here"))
        };
        Box::pin(async move { answered })
    });
    (fake, account)
}

fn held(account: &Account) -> bool {
    *account
        .held
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The opt-out `opt_out` not held, as plex.tv read it back with `200`.
fn read_as(opt_out: &str, answer: &str) -> Unheld {
    Unheld {
        opt_out: opt_out.to_owned(),
        status: Some(200),
        answer: answer.to_owned(),
    }
}

/// What a claimed Plex, configured under `name`, answers `opt_out` with, plex.tv keeping
/// the account's privacy as `keeping` says.
async fn opted_out_where(name: &str, keeping: Keeping) -> Option<Vec<Unheld>> {
    let shared = presenting(name);
    let (fake, _) = claimed_and(keeping);
    plex(&fake, &shared).opt_out().await.ok()
}

fn unheld(status: Option<u16>, answer: &str) -> Vec<Unheld> {
    ["optOutPlayback", "optOutLibraryStats"]
        .into_iter()
        .map(|opt_out| Unheld {
            opt_out: opt_out.to_owned(),
            status,
            answer: answer.to_owned(),
        })
        .collect()
}

#[tokio::test]
async fn the_claiming_account_is_opted_out_of_both_and_reads_both_back_as_held() {
    let shared = presenting("privacy-held");
    let (fake, account) = claimed_and(Keeping::Kept);

    assert_eq!(plex(&fake, &shared).opt_out().await.ok(), Some(Vec::new()));
    assert!(held(&account));
    let told = fake
        .requests()
        .into_iter()
        .find(|asked| asked.method == Method::Put);
    assert_eq!(told.and_then(|asked| asked.body), Some(TOLD.to_owned()));
}

#[tokio::test]
async fn an_opt_out_plex_tv_refuses_is_answered_with_its_status_and_words_and_never_held() {
    let shared = presenting("privacy-refused");
    let (fake, account) = claimed_and(Keeping::Refusing(401));

    assert_eq!(
        plex(&fake, &shared).opt_out().await.ok(),
        Some(unheld(Some(401), "HTTP 401: Please sign in."))
    );
    assert!(!held(&account));
}

#[tokio::test]
async fn an_opt_out_read_back_as_anything_but_true_is_named_as_plex_tv_read_it() {
    let shared = presenting("privacy-read-back");
    let (fake, _) = claimed_and(Keeping::ReadingAs(
        r#"{"optOutPlayback":false,"optOutLibraryStats":"yes"}"#,
    ));

    let answered = plex(&fake, &shared).opt_out().await.ok();

    assert_eq!(
        answered,
        Some(vec![
            Unheld {
                opt_out: "optOutPlayback".to_owned(),
                status: Some(200),
                answer: "plex.tv reads optOutPlayback back as false".to_owned(),
            },
            Unheld {
                opt_out: "optOutLibraryStats".to_owned(),
                status: Some(200),
                answer: "plex.tv reads optOutLibraryStats back as neither true nor false"
                    .to_owned(),
            },
        ])
    );
}

#[tokio::test]
async fn an_answer_holding_neither_opt_out_or_none_at_all_holds_neither() {
    for (body, answer) in [
        (
            r#"{"domain":"analytics.plex.tv"}"#,
            "plex.tv reads {} back as absent",
        ),
        (
            "not json",
            "plex.tv answered the account's privacy unreadably",
        ),
    ] {
        let shared = presenting("privacy-unreadable");
        let (fake, _) = claimed_and(Keeping::ReadingAs(body));

        let answered = plex(&fake, &shared).opt_out().await.ok();

        let expected: Vec<Unheld> = unheld(Some(200), answer)
            .into_iter()
            .map(|one| Unheld {
                answer: one.answer.replace("{}", &one.opt_out),
                ..one
            })
            .collect();
        assert_eq!(answered, Some(expected));
    }
}

#[tokio::test]
async fn plex_tv_answering_nothing_holds_neither() {
    let shared = presenting("privacy-silent");
    let (fake, _) = claimed_and(Keeping::Silent);

    assert_eq!(
        plex(&fake, &shared).opt_out().await.ok(),
        Some(unheld(None, "plex.tv did not answer"))
    );
}

#[tokio::test]
async fn a_plex_nobody_holds_or_somebody_else_does_opts_nobody_out_and_holds_neither() {
    for (claimed, preferences) in [(false, true), (true, false)] {
        let shared = if preferences {
            Shared::claimed("privacy-open")
        } else {
            Shared::holding(
                "privacy-theirs",
                Some(r#"<Preferences MachineIdentifier="m"/>"#),
            )
        };
        let fake = Fake::by_path(vec![("/identity", identity(claimed))]);

        let answered = plex(&fake, &shared).opt_out().await.ok();

        assert!(answered.as_ref().is_some_and(|unheld| unheld.len() == 2
            && unheld
                .iter()
                .all(|one| one.status.is_none() && one.answer.starts_with(NOT_ASKED))));
        assert!(!fake.asked_for("plex.tv"));
    }
}

#[tokio::test]
async fn a_claim_opts_the_account_out_with_the_token_plex_tv_exchanged_and_a_miss_fails_nothing() {
    for keeping in [Keeping::Kept, Keeping::Refusing(500), Keeping::Silent] {
        let shared = Shared::holding("privacy-claim", Some(&fresh()));
        let account = Arc::new(Account {
            keeping,
            held: Mutex::new(false),
        });
        let kept = Arc::clone(&account);
        let fake = Fake::handing(move |request| {
            let answered = if request.url == PRIVACY && !matches!(kept.keeping, Keeping::Silent) {
                Ok(kept.answer(&request))
            } else if request
                .url
                .ends_with(&format!("/api/claim/exchange?token={CODE}"))
            {
                Ok(reply(200, &exchange_answer(TOKEN)))
            } else if request.url == format!("{BASE}/identity") {
                Ok(reply(
                    200,
                    r#"{"MediaContainer":{"size":0,"claimed":false,"machineIdentifier":"m"}}"#,
                ))
            } else {
                Err(Unreachable::once(&request.url, "nothing answers here"))
            };
            Box::pin(async move { answered })
        });

        let claimed = plex(&fake, &shared).claim().await;

        assert!(matches!(claimed, Ok(Claim::Restarting(_))));
        assert!(preferences_of(&shared).contains(&format!(r#"PlexOnlineToken="{TOKEN}""#)));
        assert_eq!(held(&account), matches!(keeping, Keeping::Kept));
    }
}

#[tokio::test]
async fn an_opt_out_plex_tv_reads_back_in_xml_is_held_as_its_privacy_attribute_says() {
    let shared = presenting("privacy-xml-held");
    let (fake, account) = claimed_and(Keeping::KeptInXml);

    assert_eq!(plex(&fake, &shared).opt_out().await.ok(), Some(Vec::new()));
    assert!(held(&account));
}

#[tokio::test]
async fn an_xml_read_back_holds_an_opt_out_only_where_its_attribute_is_one_or_true() {
    let playback = "plex.tv reads optOutPlayback back as";
    let statistics = "plex.tv reads optOutLibraryStats back as";
    for (body, expected) in [
        (
            r#"<privacy optOutPlayback="0" optOutLibraryStats="0" domain="analytics.plex.tv"><metrics><metric event="client:start" status="identifiable"/></metrics></privacy>"#,
            vec![
                read_as("optOutPlayback", &format!("{playback} false")),
                read_as("optOutLibraryStats", &format!("{statistics} false")),
            ],
        ),
        (
            r#"<privacy optOutPlayback="1" optOutLibraryStats="0"/>"#,
            vec![read_as(
                "optOutLibraryStats",
                &format!("{statistics} false"),
            )],
        ),
        (
            r#"<privacy optOutPlayback="true" optOutLibraryStats="TRUE"/>"#,
            vec![read_as(
                "optOutLibraryStats",
                &format!("{statistics} neither true nor false"),
            )],
        ),
        (
            r#"<privacy optOutPlayback="false" optOutLibraryStats="1"/>"#,
            vec![read_as("optOutPlayback", &format!("{playback} false"))],
        ),
        (
            r#"<privacy><metrics><metric optOutPlayback="1" optOutLibraryStats="1"/></metrics></privacy>"#,
            vec![
                read_as("optOutPlayback", &format!("{playback} absent")),
                read_as("optOutLibraryStats", &format!("{statistics} absent")),
            ],
        ),
    ] {
        assert_eq!(
            opted_out_where("privacy-xml-read", Keeping::Typed(XML, body)).await,
            Some(expected),
            "{body}"
        );
    }
}

#[tokio::test]
async fn an_xml_read_back_that_is_not_one_well_formed_privacy_element_holds_neither() {
    for body in [
        r#"<privacy optOutPlayback="1" optOutLibraryStats="1"><metrics></privacy>"#,
        r#"<privacy optOutPlayback="1" optOutLibraryStats="1">"#,
        r#"<account optOutPlayback="1" optOutLibraryStats="1"/>"#,
        r#"<privacy optOutPlayback="1" optOutLibraryStats="1"/><privacy optOutPlayback="1" optOutLibraryStats="1"/>"#,
        r#"held <privacy optOutPlayback="1" optOutLibraryStats="1"/>"#,
        "",
    ] {
        assert_eq!(
            opted_out_where("privacy-xml-malformed", Keeping::Typed(XML, body)).await,
            Some(unheld(Some(200), UNREADABLE)),
            "{body}"
        );
    }
}

#[tokio::test]
async fn a_read_back_whose_media_type_belies_its_body_holds_neither() {
    for (form, body) in [
        (
            "application/json",
            r#"<privacy optOutPlayback="1" optOutLibraryStats="1"/>"#,
        ),
        (XML, r#"{"optOutPlayback":true,"optOutLibraryStats":true}"#),
    ] {
        assert_eq!(
            opted_out_where("privacy-belied", Keeping::Typed(form, body)).await,
            Some(unheld(Some(200), UNREADABLE)),
            "{form}"
        );
    }
}

#[tokio::test]
async fn a_read_back_naming_neither_form_is_read_in_the_one_its_first_byte_opens() {
    for keeping in [
        Keeping::Typed(
            "text/plain",
            " \n<privacy optOutPlayback=\"1\" optOutLibraryStats=\"1\"/>",
        ),
        Keeping::ReadingAs(r#"{"optOutPlayback":true,"optOutLibraryStats":true}"#),
    ] {
        assert_eq!(
            opted_out_where("privacy-sniffed", keeping).await,
            Some(Vec::new())
        );
    }
}
