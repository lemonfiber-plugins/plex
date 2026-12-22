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

/// What plex.tv does with a request to the privacy of the account `TOKEN` signs in.
#[derive(Clone, Copy)]
enum Keeping {
    /// It takes what the account is told and reads back what it holds.
    Kept,
    /// It refuses being told anything with this status, and reads back what it holds.
    Refusing(u16),
    /// It takes what the account is told and reads it back as this body.
    ReadingAs(&'static str),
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
