//! The account that claimed Plex, opted out of the playback data and library statistics
//! plex.tv keeps on it (ARCH-R960). Plex itself has no setting for either: it sends its
//! analytics wherever the account's privacy answer says. plex.tv is asked to opt the
//! account out of both with the token of that account, and an opt-out is held only where
//! plex.tv then reads it back as held.

use lemonfiber_adapter_kit::endpoint::{describe, form_encoded};
use lemonfiber_ports::http::{Method, Response, JSON};
use lemonfiber_ports::service::{Failure, Unheld};
use serde_json::Value;

use super::{Plex, ACCEPT, CONTENT_TYPE};

/// Where plex.tv keeps the account's privacy, and is told it.
const PRIVACY: &str = "/api/v2/user/privacy";

/// Each opt-out, by the name plex.tv gives it.
pub(super) const OPT_OUTS: [&str; 2] = ["optOutPlayback", "optOutLibraryStats"];

/// What plex.tv is told for an opt-out to hold.
const OPTED_OUT: &str = "1";

const FORM: &str = "application/x-www-form-urlencoded";

const UNANSWERED: &str = "plex.tv did not answer";

const UNREADABLE: &str = "plex.tv answered the account's privacy unreadably";

impl Plex {
    /// Each opt-out plex.tv does not read back as held once the account `token` is
    /// asked to opt out of all of them.
    pub(super) async fn opted_out(&self, token: &str) -> Vec<Unheld> {
        let asked: Vec<(&str, &str)> = OPT_OUTS.iter().map(|name| (*name, OPTED_OUT)).collect();
        let told = self
            .asked_of_plex_tv(
                Method::Put,
                PRIVACY,
                token,
                &[(CONTENT_TYPE, FORM)],
                Some(form_encoded(&asked)),
            )
            .await;
        let read = self
            .asked_of_plex_tv(Method::Get, PRIVACY, token, &[(ACCEPT, JSON)], None)
            .await;
        unheld(&told, &read)
    }
}

/// Every opt-out, none of them held, for `why` plex.tv was not asked.
pub(super) fn unasked(why: &str) -> Vec<Unheld> {
    OPT_OUTS
        .iter()
        .map(|name| Unheld {
            opt_out: (*name).to_owned(),
            status: None,
            answer: why.to_owned(),
        })
        .collect()
}

/// Each opt-out `read` does not hold `true`, with what plex.tv answered: what it answered
/// being told, where that was not a success, and otherwise what it read back.
fn unheld(told: &Result<Response, Failure>, read: &Result<Response, Failure>) -> Vec<Unheld> {
    let held = read
        .as_ref()
        .ok()
        .filter(|response| response.is_success())
        .and_then(|response| serde_json::from_str::<Value>(&response.body).ok());
    OPT_OUTS
        .iter()
        .filter(|name| {
            held.as_ref()
                .and_then(|privacy| privacy.get(**name))
                .and_then(Value::as_bool)
                != Some(true)
        })
        .map(|name| {
            let answered = if told.as_ref().is_ok_and(Response::is_success) {
                read
            } else {
                told
            };
            let (status, answer) = said(answered, held.as_ref(), name);
            Unheld {
                opt_out: (*name).to_owned(),
                status,
                answer,
            }
        })
        .collect()
}

/// The status and words of `answered` for the opt-out `name`, which `held` does not hold.
fn said(
    answered: &Result<Response, Failure>,
    held: Option<&Value>,
    name: &str,
) -> (Option<u16>, String) {
    match answered {
        Err(_) => (None, UNANSWERED.to_owned()),
        Ok(response) if !response.is_success() => (Some(response.status), describe(response)),
        Ok(response) => (
            Some(response.status),
            held.map_or_else(
                || UNREADABLE.to_owned(),
                |privacy| read_back(privacy.get(name), name),
            ),
        ),
    }
}

/// What plex.tv read `name` back as, in words that carry nothing of its answer but that.
fn read_back(value: Option<&Value>, name: &str) -> String {
    let read = match value {
        None => "absent",
        Some(Value::Bool(false)) => "false",
        Some(_) => "neither true nor false",
    };
    format!("plex.tv reads {name} back as {read}")
}
